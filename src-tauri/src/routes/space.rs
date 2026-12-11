// Анализ места на диске (/api/space/*): скан тома, живой прогресс, отмена,
// ленивый список папок, удаление в корзину или навсегда.

use crate::db;
use crate::ops;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;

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
    // защита: только абсолютные пути и никогда — корень тома
    for p in &paths {
        let pb = std::path::Path::new(p);
        if !pb.is_absolute() || p.chars().count() <= 3 {
            return bad("Недопустимый путь для удаления");
        }
    }
    // освобождённый объём — из кэша анализа (он уже посчитал каждую папку)
    let freed_cached: i64 = space_cache_get(&disk_id)
        .map(|s| {
            let mut sum = 0i64;
            for p in &paths {
                if let Some(d) = s.dirs.iter().find(|d| &d.p == p) {
                    sum += d.s;
                }
            }
            sum
        })
        .unwrap_or(0);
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
    // размеры устарели — кэш сбрасываем
    space_cache_drop(&disk_id);
    let freed_bytes = if mode == "permanent" { freed } else { freed_cached };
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
