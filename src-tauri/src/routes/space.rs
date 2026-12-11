// Анализ места на диске (/api/space/*): скан тома, живой прогресс, отмена,
// ленивый список папок, удаление в корзину или навсегда.

use crate::db;
use crate::ops;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;

use super::{bad, not_found, SharedState};
// ───────────────────────── /api/space — анализ пространства диска ─────────────────────────

/// Кэш последних анализов по дискам (живёт до пересканирования или удаления файлов).
static SPACE_CACHE: std::sync::Mutex<Option<std::collections::HashMap<String, ops::SpaceScan>>> = std::sync::Mutex::new(None);

fn space_cache_get(disk_id: &str) -> Option<ops::SpaceScan> {
    SPACE_CACHE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|m| m.get(disk_id))
        .cloned()
}

fn space_cache_put(scan: ops::SpaceScan) {
    SPACE_CACHE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_or_insert_with(std::collections::HashMap::new)
        .insert(scan.disk_id.clone(), scan);
}

fn space_cache_drop(disk_id: &str) {
    if let Some(m) = SPACE_CACHE.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        m.remove(disk_id);
    }
}

/// После удаления правим кэш анализа на месте: сами объекты и их потомки
/// убираются, размеры вычитаются из предков, свободное место растёт.
/// Полный перескан тома не нужен.
fn space_cache_apply_deletions(disk_id: &str, paths: &[String], freed: i64) {
    let mut guard = SPACE_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    let Some(scan) = guard.as_mut().and_then(|m| m.get_mut(disk_id)) else {
        return;
    };
    let norm = |p: &str| p.trim_end_matches(['\\', '/']).to_string();
    let targets: Vec<(String, i64, i64)> = paths
        .iter()
        .filter_map(|p| {
            let n = norm(p);
            // размер берём из кэша (папка) — файлы в кэше не лежат, для них объект уже удалён
            let hit = scan.dirs.iter().find(|d| norm(&d.p) == n);
            Some((n, hit.map(|d| d.s).unwrap_or(0), hit.map(|d| d.f).unwrap_or(0)))
        })
        .collect();
    scan.dirs.retain(|d| {
        let n = norm(&d.p);
        !targets.iter().any(|(t, _, _)| n == *t || n.starts_with(&format!("{t}\\")))
    });
    for d in scan.dirs.iter_mut() {
        let n = norm(&d.p);
        let mut ds = 0i64;
        let mut df = 0i64;
        for (t, s, f) in &targets {
            if n.starts_with(&format!("{t}\\")) {
                ds += s;
                df += f;
            }
        }
        d.s = (d.s - ds).max(0);
        d.f = (d.f - df).max(0);
    }
    scan.free_bytes += freed.max(0);
    let df: i64 = targets.iter().map(|(_, _, f)| f).sum();
    scan.files = (scan.files - df).max(0);
}

/// Запустить (или вернуть из кэша) анализ структуры тома: папки с размерами.
pub(crate) async fn api_space_scan(State(_st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let disks = crate::disks::enumerate();
    let disk_id = body.get("diskId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let Some(disk) = disks.iter().find(|d| d.id == disk_id || d.code == disk_id).cloned() else {
        return not_found("Диск не найден");
    };
    let refresh = body.get("refresh").and_then(|v| v.as_bool()).unwrap_or(false);
    if !refresh {
        if let Some(cached) = space_cache_get(&disk.id) {
            return Json(serde_json::to_value(&cached).unwrap_or(json!({}))).into_response();
        }
    }
    // обход тома блокирующий и долгий — в отдельном потоке
    let scan = match tokio::task::spawn_blocking(move || ops::scan_space(&disk)).await {
        Ok(s) => s,
        Err(_) => return bad("Анализ прерван"),
    };
    space_cache_put(scan.clone());
    Json(serde_json::to_value(&scan).unwrap_or(json!({}))).into_response()
}

/// Живой прогресс анализа тома (опрос ~300 мс, пока POST /space/scan выполняется).
pub(crate) async fn api_space_progress(Query(q): Query<HashMap<String, String>>) -> Response {
    let disk_id = q.get("diskId").cloned().unwrap_or_default();
    let disks = crate::disks::enumerate();
    let Some(disk) = disks.iter().find(|d| d.id == disk_id || d.code == disk_id) else {
        return not_found("Диск не найден");
    };
    match ops::space_progress_get(&disk.target) {
        Some(p) => Json(serde_json::to_value(&p).unwrap_or(json!({}))).into_response(),
        None => Json(json!({ "done": true })).into_response(),
    }
}

/// Отменить идущий анализ тома: обход останавливается, вернётся частичный результат.
pub(crate) async fn api_space_cancel(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let disk_id = body.get("diskId").and_then(|v| v.as_str()).unwrap_or_default();
    let disks = crate::disks::enumerate();
    let Some(disk) = disks.iter().find(|d| d.id == disk_id || d.code == disk_id) else {
        return not_found("Диск не найден");
    };
    ops::space_cancel(&disk.target);
    Json(json!({ "ok": true })).into_response()
}

/// Дети папки: подпапки из кэша анализа + файлы (лениво, одним уровнем).
pub(crate) async fn api_space_list(Query(q): Query<HashMap<String, String>>) -> Response {
    let disk_id = q.get("diskId").cloned().unwrap_or_default();
    let path = q.get("path").cloned().unwrap_or_default();
    let Some(scan) = space_cache_get(&disk_id) else {
        return not_found("Сначала запустите анализ диска");
    };
    let dirs: Vec<serde_json::Value> = ops::space_children(&scan, &path)
        .iter()
        .map(|d| json!({ "n": d.p.rsplit('\\').next().unwrap_or(&d.p), "d": true, "s": d.s, "f": d.f, "p": d.p }))
        .collect();
    // файлы папки — ленивый обход одного уровня
    let mut files_json: Vec<serde_json::Value> = Vec::new();
    for e in walkdir::WalkDir::new(&path).max_depth(1).into_iter().filter_map(|e| e.ok()) {
        if !e.file_type().is_file() {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        files_json.push(json!({
            "n": e.file_name().to_string_lossy(),
            "d": false,
            "s": md.len() as i64,
            "f": 1,
            "m": md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0),
        }));
    }
    let entries: Vec<serde_json::Value> = dirs.into_iter().chain(files_json).collect();
    Json(json!({ "entries": entries })).into_response()
}

/// Системные каталоги можно показывать в дереве, но никогда не удалять —
/// ни через «в корзину», ни навсегда. Проверка и в UI, и здесь.
fn is_system_path(p: &str) -> bool {
    const PROTECTED: &[&str] = &[
        "windows", "program files", "program files (x86)", "programdata",
        "system volume information", "$recycle.bin", "recovery", "boot", "efi",
        "usr", "etc", "sys", "var",
    ];
    p.to_lowercase()
        .split(|c| c == '\\' || c == '/')
        .any(|part| PROTECTED.contains(&part))
}

/// Удалить выбранные папки/файлы: в корзину (восстановимо) или навсегда.
pub(crate) async fn api_space_delete(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let disk_id = body.get("diskId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let mode = body.get("mode").and_then(|v| v.as_str()).unwrap_or("recycle").to_string();
    let paths: Vec<String> = body
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if paths.is_empty() {
        return bad("Ничего не выбрано");
    }
    // защита: только абсолютные пути, не корень тома и не системные каталоги
    for p in &paths {
        let pb = std::path::Path::new(p);
        if !pb.is_absolute() || p.chars().count() <= 3 || is_system_path(p) {
            return bad("Недопустимый путь для удаления — системные папки удалять нельзя");
        }
    }
    // освобождённый объём — из кэша анализа (он уже посчитал каждую папку);
    // для отдельных файлов кэш не хранит размер — берём с диска до удаления
    let freed_cached: i64 = {
        let cached = space_cache_get(&disk_id);
        paths
            .iter()
            .map(|p| {
                cached
                    .as_ref()
                    .and_then(|s| s.dirs.iter().find(|d| &d.p == p).map(|d| d.s))
                    .unwrap_or_else(|| std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0))
            })
            .sum()
    };
    let (deleted, freed, failed): (i64, i64, Vec<String>) = match mode.as_str() {
        "permanent" => {
            let (ok, freed, errs) = ops::delete_paths_permanent(&paths);
            (ok, freed.max(0), errs)
        }
        _ => {
            let ok = ops::recycle_paths(&paths);
            if ok {
                (paths.len() as i64, freed_cached, Vec::new())
            } else {
                (0, 0, vec!["Проводник отклонил удаление".to_string()])
            }
        }
    };
    // освобождённый объём: данные анализа точнее (папка посчитана целиком);
    // metadata().len() у каталога даёт 0 — из-за этого «Удалено 1 (0 Б)»
    let freed_bytes = if freed_cached > 0 { freed_cached } else if mode == "permanent" { freed } else { 0 };
    // кэш не сбрасываем, а правим на месте — повторное открытие не запускает перескан
    space_cache_apply_deletions(&disk_id, &paths, freed_bytes);
    let sev = if failed.is_empty() { "success" } else { "warning" };
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        db::log_event(
            &conn,
            "cleanup",
            sev,
            &format!(
                "Анализ места: удалено {} ({}) — {}",
                deleted,
                ops::gb_label(freed_bytes),
                if mode == "permanent" { "навсегда" } else { "в корзину" }
            ),
            None,
        );
    }
    Json(json!({ "ok": failed.is_empty(), "deleted": deleted, "freedBytes": freed_bytes, "failed": failed })).into_response()
}

// ───────────────────────── действия из контекстного меню дерева ─────────────────────────

/// Открыть путь в проводнике: папку — саму, файл — с выделением.
#[cfg(windows)]
fn explorer_open(target: &str, is_dir: bool) -> bool {
    use std::os::windows::process::CommandExt;
    let ok = if is_dir {
        std::process::Command::new("explorer.exe").raw_arg(format!("\"{target}\"")).creation_flags(0x0800_0000).spawn().is_ok()
    } else {
        std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{target}\"")).creation_flags(0x0800_0000).spawn().is_ok()
    };
    ok
}

#[cfg(not(windows))]
fn explorer_open(target: &str, _is_dir: bool) -> bool {
    std::process::Command::new("xdg-open").arg(target).spawn().is_ok()
}

/// Открыть объект в проводнике (ПКМ → «Открыть в проводнике»).
pub(crate) async fn api_space_open(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let path = body.get("path").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    let p = std::path::Path::new(&path);
    if path.is_empty() || !p.is_absolute() {
        return bad("Путь должен быть абсолютным");
    }
    let is_dir = p.is_dir();
    if !is_dir && !p.exists() {
        return not_found("Объект не найден — возможно, он уже удалён");
    }
    if !explorer_open(&path, is_dir) {
        return bad("Не удалось открыть проводник");
    }
    Json(json!({ "ok": true })).into_response()
}

/// Рекурсивное копирование (запасной путь перемещения между томами).
fn copy_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    if src.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_recursive(&e.path(), &dst.join(e.file_name()))?;
        }
    } else {
        std::fs::copy(src, dst)?;
    }
    Ok(())
}

/// Переместить объекты в другую папку (ПКМ → «Переместить»). Внутри тома —
/// мгновенный rename, между томами — копирование с удалением источника.
pub(crate) async fn api_space_move(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let disk_id = body.get("diskId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let dest = body.get("dest").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    let paths: Vec<String> = body
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if paths.is_empty() {
        return bad("Ничего не выбрано");
    }
    let dp = std::path::PathBuf::from(&dest);
    if !dp.is_absolute() || !dp.is_dir() {
        return bad("Папка назначения не существует");
    }
    if paths.iter().any(|p| dp.starts_with(p) || p == &dest) {
        return bad("Нельзя переместить папку саму в себя");
    }
    let freed_cached: i64 = {
        let cached = space_cache_get(&disk_id);
        paths.iter().map(|p| cached.as_ref().and_then(|s| s.dirs.iter().find(|d| &d.p == p)).map(|d| d.s).unwrap_or(0)).sum()
    };
    let src_paths = paths.clone();
    let moved: i64 = tokio::task::spawn_blocking(move || {
        let mut ok = 0i64;
        for p in src_paths {
            let src = std::path::PathBuf::from(&p);
            let name = match src.file_name() {
                Some(n) => n.to_os_string(),
                None => continue,
            };
            let dst = dp.join(&name);
            if dst.exists() {
                continue; // не перезаписываем молча
            }
            let done = if std::fs::rename(&src, &dst).is_ok() {
                true
            } else if copy_recursive(&src, &dst).is_ok() {
                let rm = if src.is_dir() { std::fs::remove_dir_all(&src) } else { std::fs::remove_file(&src) };
                rm.is_ok()
            } else {
                false
            };
            if done {
                ok += 1;
            }
        }
        ok
    })
    .await
    .unwrap_or(0);
    // источник исчез — правим кэш; если назначение на том же диске, размеры в нём устарели
    let same_disk = dest.trim_start_matches(['\\', '/']).get(..1).is_some_and(|c| disk_id.get(..1).is_some_and(|d| c.eq_ignore_ascii_case(d)));
    if same_disk {
        space_cache_drop(&disk_id);
    } else {
        space_cache_apply_deletions(&disk_id, &paths, freed_cached);
    }
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        if moved > 0 {
            db::log_event(&conn, "cleanup", "success", &format!("Анализ места: перемещено объектов — {moved} → {dest}"), None);
        }
    }
    Json(json!({ "ok": moved > 0, "moved": moved, "dest": dest, "freedBytes": if same_disk { 0 } else { freed_cached } })).into_response()
}

/// Сжать объекты в ZIP рядом с ними (ПКМ → «Сжать в ZIP»).
pub(crate) async fn api_space_compress(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let paths: Vec<String> = body
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if paths.is_empty() {
        return bad("Ничего не выбрано");
    }
    let total = paths.len();
    let outs: Vec<String> = tokio::task::spawn_blocking(move || {
        let mut done = Vec::new();
        for p in paths {
            let src = std::path::PathBuf::from(&p);
            let Some(name) = src.file_name().and_then(|n| n.to_str()) else { continue };
            let zip_path = src.with_file_name(format!("{name}.zip"));
            if zip_path.exists() {
                continue;
            }
            // Создание ZIP-архива напрямую на Rust (без PowerShell)
            let mut zip_file = match std::fs::File::create(&zip_path) {
                Ok(f) => f,
                Err(_) => { continue; }
            };
            {
                let mut archive = zip::ZipWriter::new(&mut zip_file);
                let path = std::path::Path::new(&p);
                if let Ok(entries) = zip_dir(&mut archive, path, name) {
                    let _ = archive.finish();
                }
                // archive dropped here - zip_file borrow released
            }
            // После finish данные записаны в файл - теперь можно проверять
            if zip_file.metadata().map(|m| m.len() > 0).unwrap_or(false) {
                let _ = zip_file.sync_all();
                done.push(zip_path.display().to_string());
            }
        }
        done
    })
    .await
    .unwrap_or_default();
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        if !outs.is_empty() {
            db::log_event(&conn, "cleanup", "success", &format!("Анализ места: архивов создано — {}", outs.len()), None);
        }
    }
    Json(json!({ "ok": !outs.is_empty(), "archives": outs, "failed": total.saturating_sub(outs.len()) })).into_response()
}

/// Рекурсивно архивирует папку в ZIP using the `zip` crate.
fn zip_dir(writer: &mut zip::ZipWriter<&mut std::fs::File>, base: &std::path::Path, prefix: &str) -> std::io::Result<()> {
    // Добавляем содержимое папки
    for entry in std::fs::read_dir(base)? {
        let entry = entry?;
        let path = entry.path();
        let display_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let zip_path = format!("{}/{}", prefix, display_name);
        if path.is_dir() {
            // Создаем запись директории в ZIP (заканчиваемся слешем)
            writer.start_file(&zip_path, zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated))?;
            writer.write_all(b"")?;
            // Рекурсивно обрабатываем подпапки
            zip_dir(writer, &path, &zip_path)?;
        } else {
            // Добавляем файл
            if let Ok(data) = std::fs::read(&path) {
                writer.start_file(&zip_path, zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated))?;
                writer.write_all(&data)?;
            }
        }
    }
    Ok(())
}
