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
/// Диски, для которых сейчас идёт фоновое уточняющий скан (после выдачи кэша).
static REFRESHING: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
/// Публичная проверка «по этому диску уже идёт уточняющий фоновый пересчёт».
pub fn refresh_running_pub(disk_id: &str) -> bool {
    refresh_running(disk_id)
}
fn refresh_running(disk_id: &str) -> bool {
    REFRESHING.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|s| s.contains(disk_id)).unwrap_or(false)
}
/// Запустить фоновый перескан тома: кэш уже отдан клиенту мгновенно, этот скан
/// уточнит данные (новые/удалённые файлы) и молча обновит кэш.
fn start_background_refresh(disk: crate::dto::RealDisk) {
    if refresh_running(&disk.id) {
        return; // уточнение уже идёт
    }
    space_targets_remember(&disk);
    REFRESHING.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(std::collections::HashSet::new).insert(disk.id.clone());
    std::thread::spawn(move || {
        let scan = ops::scan_space(&disk);
        space_cache_store(&scan);
        if let Some(s) = REFRESHING.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            s.remove(&disk.id);
        }
    });
}
/// Диски, отправленные на анализ клиенту (ожидание результата, TTL 15 мин).
static CLIENT_SPACE_PENDING: std::sync::Mutex<Option<std::collections::HashMap<String, i64>>> = std::sync::Mutex::new(None);

#[allow(dead_code)]
fn client_space_pending(disk_id: &str) -> bool {
    let now = crate::db::now_ms();
    let mut guard = CLIENT_SPACE_PENDING.lock().unwrap_or_else(|p| p.into_inner());
    let map = guard.get_or_insert_with(std::collections::HashMap::new);
    map.retain(|_, ts| now - *ts < 15 * 60 * 1000);
    map.contains_key(disk_id)
}

/// Отправить анализ сетевого тома клиенту (у него есть доступ к сети от имени пользователя).
/// true — задание поставлено в очередь клиенту (или уже ждёт результата).
#[allow(dead_code)]
pub fn enqueue_client_space(disk: &crate::dto::RealDisk) -> bool {
    if client_space_pending(&disk.id) {
        return true;
    }
    let payload = serde_json::json!({ "disk": disk }).to_string();
    crate::db::enqueue_client_job_payload(&crate::db::open(), "space", &disk.id, "анализ места сетевого тома", &payload);
    if let Some(m) = CLIENT_SPACE_PENDING.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        m.insert(disk.id.clone(), crate::db::now_ms());
    }
    true
}

/// Результат анализа, выполненного на клиенте: сохранить в кэш и снять флаги ожидания.
pub fn client_result_store(scan: ops::SpaceScan) {
    space_cache_store(&scan);
    if let Some(s) = REFRESHING.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        s.remove(&scan.disk_id.clone());
    }
    if let Some(m) = CLIENT_SPACE_PENDING.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        m.remove(&scan.disk_id);
    }
    crate::db::log_event(
        &crate::db::open(),
        "space",
        "info",
        &format!("Анализ сетевого тома {} выполнен клиентом", scan.target),
        None,
    );
}

// ── персистентность кэша анализа: переживает перезапуск приложения/службы ──
fn cache_db_save(scan: &ops::SpaceScan) {
    let Ok(json) = serde_json::to_string(scan) else { return };
    if let Ok(conn) = crate::db::open().execute(
        "INSERT INTO SpaceCache(diskId,scannedAt,json,freeBytes) VALUES(?1,?2,?3,?4) ON CONFLICT(diskId) DO UPDATE SET scannedAt=?2, json=?3, freeBytes=?4",
        rusqlite::params![scan.disk_id, scan.scanned_at, json, scan.free_bytes],
    ) {
        let _ = conn;
    }
}
fn cache_db_load(disk_id: &str) -> Option<ops::SpaceScan> {
    let conn = crate::db::open();
    let raw: String = conn
        .query_row("SELECT json FROM SpaceCache WHERE diskId=?1", rusqlite::params![disk_id], |r| r.get(0))
        .ok()?;
    serde_json::from_str(&raw).ok()
}

/// Публичная точка записи кэша (для фонового авто-анализа).
pub fn cache_store(scan: &ops::SpaceScan) {
    space_cache_store(scan);
}
/// Дёшево получить (scannedAt, freeBytes) последнего сохранённого анализа
/// без парсинга JSON — для триггера «объём изменился на N ГБ».
pub fn cache_meta_get(disk_id: &str) -> Option<(i64, i64)> {
    let conn = crate::db::open();
    conn.query_row(
        "SELECT scannedAt, freeBytes FROM SpaceCache WHERE diskId=?1",
        rusqlite::params![disk_id],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )
    .ok()
}


/// Дешёвый справочник «id/код диска → путь тома» для прогресса и отмены.
/// Раньше КАЖДЫЙ опрос прогресса (раз в 300 мс) делал полный `disks::enumerate()`
/// (Win32 + WMI + SMART) прямо в обработчике: во время обхода тома это занимает
/// секунды, воркеры runtime забивались, запросы копились и забивали пул соединений
/// браузера — прогресс стоял на 0 %, а окно выглядело зависшим до конца обхода.
static SPACE_TARGETS: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> = std::sync::Mutex::new(None);

/// Запомнить том диска (записывается один раз при запуске анализа).
fn space_targets_remember(disk: &crate::dto::RealDisk) {
    SPACE_TARGETS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_or_insert_with(std::collections::HashMap::new)
        .extend([(disk.id.to_lowercase(), disk.target.clone()), (disk.code.to_lowercase(), disk.target.clone())]);
}

fn space_target_cached(disk_key: &str) -> Option<String> {
    SPACE_TARGETS.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|m| m.get(&disk_key.to_lowercase()).cloned())
}

/// Путь тома по id/коду диска: мгновенно из справочника; если анализа этого диска
/// ещё не было — полный `enumerate()`, но в отдельном потоке (не блокирует runtime).
async fn space_target_of(disk_key: &str) -> Option<String> {
    if let Some(t) = space_target_cached(disk_key) {
        return Some(t);
    }
    let key = disk_key.to_string();
    tokio::task::spawn_blocking(move || crate::disks::enumerate().into_iter().find(|d| d.id == key || d.code == key).map(|d| d.target))
        .await
        .ok()
        .flatten()
}

pub(crate) fn cache_get(disk_id: &str) -> Option<ops::SpaceScan> {
    space_cache_get(disk_id)
}
fn space_cache_get(disk_id: &str) -> Option<ops::SpaceScan> {
    {
        let mem = SPACE_CACHE.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|m| m.get(disk_id)).cloned();
        if mem.is_some() {
            return mem;
        }
    }
    // памяти нет (перезапуск программы) — поднимаем из SQLite
    let loaded = cache_db_load(disk_id);
    if let Some(scan) = loaded.as_ref() {
        space_cache_put(scan.clone());
    }
    loaded
}

fn space_cache_put(scan: ops::SpaceScan) {
    cache_db_save(&scan);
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
    // отмена скана сбрасывает и сохранённый кэш (иначе после рестарта вернётся старый)
    let _ = crate::db::open().execute("DELETE FROM SpaceCache WHERE diskId=?1", rusqlite::params![disk_id]);
}

/// После удаления правим кэш анализа на месте: сами объекты и их потомки
/// убираются, их размер вычитается из ВСЕХ предков, свободное место растёт.
/// Полный перескан тома не нужен. `items` — (путь, освобождено байт): для папки
/// точный рекурсивный размер берётся из кэша, для файла — из `items`
/// (файлы в кэше не лежат).
pub(crate) fn cache_apply_deletions(disk_id: &str, items: &[(String, i64)]) {
    space_cache_apply_deletions(disk_id, items)
}
fn space_cache_apply_deletions(disk_id: &str, items: &[(String, i64)]) {
    let mut guard = SPACE_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    let Some(scan) = guard.as_mut().and_then(|m| m.get_mut(disk_id)) else {
        return;
    };
    let norm = |p: &str| p.trim_end_matches(['\\', '/']).to_string();
    let mut targets: Vec<(String, i64, i64)> = items
        .iter()
        .map(|(p, freed)| {
            let n = norm(p);
            match scan.dirs.iter().find(|d| norm(&d.p) == n) {
                Some(d) => (n, d.s, d.f),
                // отдельный файл: размер передал вызывающий (metadata до удаления), файлов — 1
                None => (n, (*freed).max(0), 1),
            }
        })
        .collect();
    // цель внутри другой цели (выделили папку и её потомка) считается один раз — по внешней
    let all: Vec<String> = targets.iter().map(|(t, _, _)| t.clone()).collect();
    targets.retain(|(t, _, _)| !all.iter().any(|p| p != t && t.starts_with(&format!("{p}\\"))));
    scan.dirs.retain(|d| {
        let n = norm(&d.p);
        !targets.iter().any(|(t, _, _)| n == *t || n.starts_with(&format!("{t}\\")))
    });
    for d in scan.dirs.iter_mut() {
        let n = norm(&d.p);
        let mut ds = 0i64;
        let mut df = 0i64;
        for (t, s, f) in &targets {
            // d — предок удалённого объекта: цель лежит ВНУТРИ d.
            // (Раньше условие было перевёрнуто — вычитали из потомков, которых уже
            // убрал retain, поэтому размеры родителей оставались старыми.)
            if t.starts_with(&format!("{n}\\")) {
                ds += s;
                df += f;
            }
        }
        d.s = (d.s - ds).max(0);
        d.f = (d.f - df).max(0);
    }
    let freed_total: i64 = targets.iter().map(|(_, s, _)| s).sum();
    let files_total: i64 = targets.iter().map(|(_, _, f)| f).sum();
    scan.free_bytes += freed_total.max(0);
    scan.files = (scan.files - files_total).max(0);
}

/// Запустить (или вернуть из кэша) анализ структуры тома: папки с размерами.
pub(crate) async fn api_space_scan(State(_st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let disk_id = body.get("diskId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    // enumerate() делает Win32/WMI/SMART-запросы — только в отдельном потоке
    let disks = tokio::task::spawn_blocking(crate::disks::enumerate).await.unwrap_or_default();
    let Some(disk) = disks.iter().find(|d| d.id == disk_id || d.code == disk_id).cloned() else {
        return not_found("Диск не найден");
    };
    let refresh = body.get("refresh").and_then(|v| v.as_bool()).unwrap_or(false);
    if !refresh {
        if let Some(cached) = space_cache_get(&disk.id) {
            // кэш отдаём мгновенно; параллельно уточняем данные фоновым сканом
            let mut v = serde_json::to_value(&cached).unwrap_or(json!({}));
            if let Some(o) = v.as_object_mut() {
                o.insert("fromCache".into(), json!(true));
                if disk.kind == "network" {
                    let _ = crate::netcreds::ensure_connection(&disk.target);
                }
                start_background_refresh(disk.clone());
                let refreshing = refresh_running(&disk.id);
                o.insert("refreshing".into(), json!(refreshing));
            }
            return Json(v).into_response();
        }
    }
    if disk.kind == "network" {
        // вся логика в службе: к сетевому тому подключаемся сохранёнными данными
        let _ = crate::netcreds::ensure_connection(&disk.target);
    }
    // прогресс и отмена больше не будут перечислять диски — том уже известен
    space_targets_remember(&disk);
    // обход тома блокирующий и долгий — в отдельном потоке
    let scan = match tokio::task::spawn_blocking(move || ops::scan_space(&disk)).await {
        Ok(s) => s,
        Err(_) => return bad("Анализ прерван"),
    };
    space_cache_store(&scan);
    Json(serde_json::to_value(&scan).unwrap_or(json!({}))).into_response()
}
/// Типы файлов выбранной папки (рекурсивно) — редактор правил: кнопка «Типы из
/// папки» и оценка «сколько освободится». Полный скан тома не требуется.
pub(crate) async fn api_space_exts_dir(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let Some(path) = body
        .get("path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
    else {
        return bad("Путь не указан");
    };
    match tokio::task::spawn_blocking(move || ops::exts_dir(&path)).await {
        Ok(Ok(stat)) => Json(serde_json::to_value(&stat).unwrap_or(json!({}))).into_response(),
        Ok(Err(e)) => bad(&e),
        Err(_) => bad("Не удалось просканировать папку"),
    }
}
/// Типы файлов тома из кэша анализа (скан не запускается): оценка освобождения
/// в карточке правила. 404, если анализ места ещё не делался.
pub(crate) async fn api_space_exts(Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(disk_id) = q.get("diskId").filter(|s| !s.trim().is_empty()) else {
        return bad("Диск не указан");
    };
    let Some(scan) = space_cache_get(disk_id) else {
        return not_found("Сначала запустите анализ места — появится оценка");
    };
    Json(json!({
        "diskId": scan.disk_id,
        "target": scan.target,
        "totalBytes": scan.total_bytes,
        "freeBytes": scan.free_bytes,
        "scannedAt": scan.scanned_at,
        "exts": scan.ext_stats,
    }))
    .into_response()
}

/// Быстрый обзор одного уровня папок без подсчёта размеров: `read_dir` одного каталога,
/// без рекурсивного обхода тома. Используется окном очистки — дерево появляется
/// мгновенно. Если анализ пространства уже делался, размер из кэша используется
/// ТОЛЬКО для сортировки (самые крупные сверху), в ответе он не нужен для показа.
pub(crate) async fn api_space_browse(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let disk_key = body.get("diskId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let Some(target) = space_target_of(&disk_key).await else {
        return not_found("Диск не найден");
    };
    let requested = body.get("path").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or(&target).to_string();
    // не даём ListDir за пределы тома: путь обязан начинаться с его корня
    let norm = |p: &str| p.trim_end_matches(['\\', '/']).to_lowercase();
    if norm(&requested) != norm(&target) && !norm(&requested).starts_with(&format!("{}\\", norm(&target))) {
        return super::bad("Путь вне диска");
    }
    let key = disk_key.to_lowercase();
    let cached = space_cache_get(&key);
    // живое дерево: пока полный анализ не готов, размеры берём из частичного среза
    let partial = if cached.is_none() { ops::space_partial_get(&target) } else { None };
    let path = requested.clone();
    let entries = tokio::task::spawn_blocking(move || {
        // один проход по кэшу вместо линейного поиска на каждую папку
        let dir_stats: std::collections::HashMap<String, (i64, i64, i64)> = if let Some(s) = cached.as_ref() {
            s.dirs.iter().map(|d| (norm(&d.p), (d.s, d.f, d.m))).collect()
        } else if let Some(p) = partial.as_ref() {
            p.dirs.iter().map(|d| (norm(&d.p), (d.s, d.f, d.m))).collect()
        } else {
            Default::default()
        };
        let mut out: Vec<Value> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&path) {
            for e in rd.flatten() {
                if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) { continue; }
                let p = e.path().to_string_lossy().to_string();
                let st = dir_stats.get(&norm(&p)).copied();
                let size = st.map(|x| x.0);
                let files = st.map(|x| x.1).unwrap_or(0);
                let m = e.metadata().ok().and_then(|md| md.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or_else(|| st.map(|x| x.2).unwrap_or(0));
                out.push(json!({ "n": e.file_name().to_string_lossy().to_string(), "p": p, "s": size, "f": files, "m": m }));
                if out.len() >= 500 { break; }
            }
        }
        // крупные папки сверху (размер есть только если анализ уже делался)
        // папки с известным размером первыми (крупные сверху), остальные — по имени в конце
        out.sort_by(|a, b| {
            let sa = a.get("s").and_then(|v| v.as_i64()).unwrap_or(-1);
            let sb = b.get("s").and_then(|v| v.as_i64()).unwrap_or(-1);
            sb.cmp(&sa).then_with(|| a["n"].as_str().unwrap_or("").cmp(b["n"].as_str().unwrap_or("")))
        });
        out
    })
    .await
    .unwrap_or_default();
    Json(json!({ "path": requested, "entries": entries })).into_response()
}

/// Полный результат — в кэш. Отменённый обход даёт неполное дерево: его не запоминаем
/// и сбрасываем прежний кэш диска, иначе при следующем открытии окно покажет
/// устаревшие частичные данные как будто это результат анализа.
fn space_cache_store(scan: &ops::SpaceScan) {
    if scan.cancelled {
        space_cache_drop(&scan.disk_id);
    } else {
        space_cache_put(scan.clone());
    }
}

/// Живой прогресс анализа тома (опрос ~300 мс, пока POST /space/scan выполняется).
pub(crate) async fn api_space_progress(Query(q): Query<HashMap<String, String>>) -> Response {
    let disk_id = q.get("diskId").cloned().unwrap_or_default();
    let Some(target) = space_target_of(&disk_id).await else {
        return not_found("Диск не найден");
    };
    match ops::space_progress_get(&target) {
        Some(p) => Json(serde_json::to_value(&p).unwrap_or(json!({}))).into_response(),
        None => Json(json!({ "done": true })).into_response(),
    }
}

/// Сохранённый анализ диска (кэш памяти/БД). Фронтенд поллит его после мгновенной
/// выдачи кэша — когда фоновое уточнение завершится, scannedAt изменится.
pub(crate) async fn api_space_result(Query(q): Query<HashMap<String, String>>) -> Response {
    let disk_id = q.get("diskId").cloned().unwrap_or_default();
    let Some(scan) = space_cache_get(&disk_id) else {
        return not_found("Нет сохранённого анализа этого диска");
    };
    let mut v = serde_json::to_value(&scan).unwrap_or(json!({}));
    if let Some(o) = v.as_object_mut() {
        o.insert("refreshing".into(), json!(refresh_running(&disk_id)));
    }
    Json(v).into_response()
}
/// Отменить идущий анализ тома: обход останавливается, вернётся частичный результат.
pub(crate) async fn api_space_cancel(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let disk_id = body.get("diskId").and_then(|v| v.as_str()).unwrap_or_default();
    let Some(target) = space_target_of(&disk_id).await else {
        return not_found("Диск не найден");
    };
    ops::space_cancel(&target);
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
        .map(|d| json!({ "n": d.p.rsplit('\\').next().unwrap_or(&d.p), "d": true, "s": d.s, "f": d.f, "m": d.m, "p": d.p }))
        .collect();
    // файлы папки — ленивый обход одного уровня (в отдельном потоке: папка с сотнями
    // тысяч файлов перечисляется долго, воркер runtime блокировать нельзя)
    let list_path = path.clone();
    let files_json: Vec<serde_json::Value> = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        for e in walkdir::WalkDir::new(&list_path).max_depth(1).into_iter().filter_map(|e| e.ok()) {
            if !e.file_type().is_file() {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            out.push(json!({
                "n": e.file_name().to_string_lossy(),
                "d": false,
                "s": md.len() as i64,
                "f": 1,
                "m": md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0),
            }));
        }
        out
    })
    .await
    .unwrap_or_default();
    let entries: Vec<serde_json::Value> = dirs.into_iter().chain(files_json).collect();
    Json(json!({ "entries": entries })).into_response()
}

pub(crate) fn is_system_path_pub(p: &str) -> bool {
    is_system_path(p)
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
#[allow(dead_code)] // клиентский путь удаления — логика перенесена в службу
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
    let items: Vec<(String, i64)> = {
        let cached = space_cache_get(&disk_id);
        paths
            .iter()
            .map(|p| {
                let size = cached
                    .as_ref()
                    .and_then(|s| s.dirs.iter().find(|d| &d.p == p).map(|d| d.s))
                    .unwrap_or_else(|| std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0));
                (p.clone(), size)
            })
            .collect()
    };
    let freed_cached: i64 = items.iter().map(|(_, s)| s).sum();
    // удаление может идти минутами (десятки ГБ) — в отдельном потоке: обработчик
    // не держит воркер runtime, остальные запросы (прогресс, состояние) не встают
    let del_paths = paths.clone();
    let del_mode = mode.clone();
    let (deleted, freed, failed): (i64, i64, Vec<String>) =
        match tokio::task::spawn_blocking(move || match del_mode.as_str() {
            "permanent" => {
                let (ok, freed, errs) = ops::delete_paths_permanent(&del_paths);
                (ok, freed.max(0), errs)
            }
            _ => {
                if ops::recycle_paths(&del_paths) {
                    (del_paths.len() as i64, freed_cached, Vec::new())
                } else {
                    (0, 0, vec!["Проводник отклонил удаление".to_string()])
                }
            }
        })
        .await
        {
            Ok(v) => v,
            Err(_) => (0, 0, vec!["Операция удаления прервана".to_string()]),
        };
    // освобождённый объём: данные анализа точнее (папка посчитана целиком);
    // metadata().len() у каталога даёт 0 — из-за этого «Удалено 1 (0 Б)».
    // Ничего не удалили — значит и не освободили (иначе при отказе проводника
    // писалось «Удалено 0 (N ГБ)»).
    let freed_bytes = if deleted == 0 {
        0
    } else if freed_cached > 0 && failed.is_empty() {
        // при частичном отказе freed_cached — сумма ВСЕХ выбранных, включая неудалённые:
        // тогда честнее фактический объём (permanent) либо ноль (корзина)
        freed_cached
    } else if mode == "permanent" {
        freed
    } else {
        0
    };
    // Кэш не сбрасываем, а правим на месте — повторное открытие не запускает перескан.
    // При частичных отказах неизвестно, какие пути остались, — сбрасываем кэш диска,
    // чтобы дерево не показывало удалённое и не скрывало оставшееся.
    if deleted > 0 {
        if failed.is_empty() {
            space_cache_apply_deletions(&disk_id, &items);
        } else {
            space_cache_drop(&disk_id);
        }
    }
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
    if moved == 0 {
        // ничего не переместилось — кэш остаётся верным
    } else if same_disk || moved != paths.len() as i64 {
        // часть объектов могла остаться (имя занято в назначении) — точечно не поправить
        space_cache_drop(&disk_id);
    } else {
        // размеры папок возьмёт из кэша сам space_cache_apply_deletions
        let items: Vec<(String, i64)> = paths.iter().map(|p| (p.clone(), 0)).collect();
        space_cache_apply_deletions(&disk_id, &items);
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
                if let Ok(_entries) = zip_dir(&mut archive, path, name) {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// том T:\ — a (600 Б / 6 файлов, внутри b — 400 / 4) и c (400 / 4); корень 1000 / 10 */
    fn scan_fixture(disk_id: &str) -> ops::SpaceScan {
        ops::SpaceScan {
            disk_id: disk_id.to_string(),
            target: "T:\\".to_string(),
            dirs: vec![
                ops::DirStat { p: "T:\\".into(), s: 1000, f: 10, cats: Vec::new(), tag: None, tag_cat: None, m: 0 },
                ops::DirStat { p: "T:\\a".into(), s: 600, f: 6, cats: Vec::new(), tag: None, tag_cat: None, m: 0 },
                ops::DirStat { p: "T:\\a\\b".into(), s: 400, f: 4, cats: Vec::new(), tag: None, tag_cat: None, m: 0 },
                ops::DirStat { p: "T:\\c".into(), s: 400, f: 4, cats: Vec::new(), tag: None, tag_cat: None, m: 0 },
            ],
            files: 10,
            total_bytes: 2000,
            free_bytes: 1000,
            duration_ms: 0,
            scanned_at: 0,
            cancelled: false,
            ext_stats: Vec::new(),
        }
    }

    #[test]
    fn cancelled_scan_is_not_cached() {
        let mut s = scan_fixture("rt-space-cancelled");
        s.cancelled = true;
        space_cache_store(&s);
        assert!(space_cache_get(&s.disk_id).is_none(), "отменённый обход не должен оставаться в кэше");
        s.cancelled = false;
        space_cache_store(&s);
        assert!(space_cache_get(&s.disk_id).is_some(), "полный обход должен попасть в кэш");
        s.cancelled = true;
        space_cache_store(&s);
        assert!(space_cache_get(&s.disk_id).is_none(), "отмена должна сбрасывать прежний кэш диска");
    }

    fn dir_of(scan: &ops::SpaceScan, p: &str) -> (i64, i64) {
        scan.dirs.iter().find(|d| d.p == p).map(|d| (d.s, d.f)).unwrap_or_else(|| panic!("папка {p} должна остаться в кэше"))
    }

    #[test]
    fn space_targets_lookup_by_id_and_code_case_insensitive() {
        let disk = crate::db::testkit::fake_disk("rt-space-id-7", "Q:", "Q:\\", "local");
        space_targets_remember(&disk);
        assert_eq!(space_target_cached("rt-space-id-7").as_deref(), Some("Q:\\"));
        assert_eq!(space_target_cached("RT-SPACE-ID-7").as_deref(), Some("Q:\\"), "поиск по id не зависит от регистра");
        assert_eq!(space_target_cached("q:").as_deref(), Some("Q:\\"), "по коду (букве) том находим без enumerate()");
        assert_eq!(space_target_cached("rt-space-no-such-disk"), None);
    }

    #[tokio::test]
    async fn space_target_of_unknown_disk_is_none() {
        // диска нет ни в справочнике, ни в системе → None (запасной enumerate в отдельном потоке)
        assert_eq!(space_target_of("rt-space-no-such-disk").await, None);
    }

    #[test]
    fn deletions_subtract_from_all_ancestors() {
        let id = "rt-space-cache-ancestors";
        space_cache_put(scan_fixture(id));
        // удалили T:\a целиком (600 Б, 6 файлов)
        space_cache_apply_deletions(id, &[("T:\\a".to_string(), 600)]);
        let scan = space_cache_get(id).expect("кэш диска остаётся — перескан не нужен");
        assert!(scan.dirs.iter().all(|d| d.p != "T:\\a" && d.p != "T:\\a\\b"), "папка и её потомок убраны из дерева");
        assert_eq!(dir_of(&scan, "T:\\"), (400, 4), "размер и число файлов вычтены из предка");
        assert_eq!(dir_of(&scan, "T:\\c"), (400, 4), "соседняя ветка не тронута");
        assert_eq!((scan.free_bytes, scan.files), (1600, 4));
    }

    #[test]
    fn deleting_file_updates_its_parents() {
        let id = "rt-space-cache-file";
        space_cache_put(scan_fixture(id));
        // отдельный файл: размер в кэше не хранится — его передал обработчик (metadata до удаления)
        space_cache_apply_deletions(id, &[("T:\\a\\b\\big.iso".to_string(), 300)]);
        let scan = space_cache_get(id).unwrap();
        assert_eq!(dir_of(&scan, "T:\\a\\b"), (100, 3));
        assert_eq!(dir_of(&scan, "T:\\a"), (300, 5));
        assert_eq!(dir_of(&scan, "T:\\"), (700, 9));
        assert_eq!((scan.free_bytes, scan.files), (1300, 9));
    }

    #[test]
    fn nested_targets_counted_once() {
        let s = scan_fixture("rt-space-nested");
        space_cache_put(s.clone());
        // папка и её потомок в одном запросе: удаляется 600, а не 600 + 400
        space_cache_apply_deletions(&s.disk_id, &[("T:\\a".into(), 0), ("T:\\a\\b".into(), 0)]);
        let scan = space_cache_get(&s.disk_id).unwrap();
        assert_eq!(dir_of(&scan, "T:\\"), (400, 4), "вложенная цель посчитана один раз");
        assert_eq!(scan.free_bytes, 1600);
        assert_eq!(scan.files, 4);
    }

    #[test]
    fn deletions_never_go_below_zero() {
        let id = "rt-space-cache-floor";
        space_cache_put(scan_fixture(id));
        // «неизвестный» объект с завышенным размером не должен увести предка в минус
        space_cache_apply_deletions(id, &[("T:\\c".to_string(), 400), ("T:\\missing".to_string(), 5000)]);
        let scan = space_cache_get(id).unwrap();
        assert_eq!(dir_of(&scan, "T:\\"), (0, 5));
        assert_eq!((scan.free_bytes, scan.files), (6400, 5));
    }

    #[test]
    fn deletions_ignore_disk_without_cache() {
        // кэша этого диска нет (например, сервер перезапускали) — просто ничего не делаем
        space_cache_apply_deletions("rt-space-never-scanned", &[("T:\\a".to_string(), 600)]);
        assert!(space_cache_get("rt-space-never-scanned").is_none());
    }

    #[test]
    fn system_paths_are_protected() {
        for p in [
            "C:\\Windows", "C:\\Windows\\System32\\drivers", "C:\\Program Files\\App", "C:\\Program Files (x86)\\App",
            "C:\\ProgramData\\x", "D:\\$Recycle.Bin\\S-1-5-18", "D:\\System Volume Information", "D:\\Recovery",
            "C:\\Boot", "C:\\EFI\\Microsoft", "C:\\Users\\me\\usr\\bin", "C:\\Users\\me\\etc\\conf",
        ] {
            assert!(is_system_path(p), "{p} — системный путь, удалять нельзя");
        }
        for p in ["C:\\Users\\me\\Documents", "D:\\Games\\booter", "C:\\pagefile.sys", "D:\\MyWindowsStuff"] {
            assert!(!is_system_path(p), "{p} — обычный путь");
        }
    }
}
