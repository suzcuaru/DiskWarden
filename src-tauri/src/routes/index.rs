// Индексация дисков (/api/index*) и поиск по индексу.
// DEPRECATED-часть (GET /api/index, PUT /api/index/{diskId}, POST .../scan,
// GET /api/index/search) — legacy по именам файлов, спека §8: UI больше не
// ходит, оставить компилироваться, снос в следующей версии.
// Новая часть (Ф1 контент-индексации) — /api/index/sources, /job, /stop,
// /status, /full-search, /ocr-pack по docs/SPEC-OCR-INDEX.md §8/8.1.

use crate::db;
use crate::dto::*;
use crate::ops;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;

use super::dto::{find_disk, index_dto_for};
use super::{bad, err, not_found, SharedState};

/// DEPRECATED (legacy, спека §8): список индексации по именам файлов.
/// UI больше не ходит; удалить в следующей версии.
pub(crate) async fn api_index_get(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let list: Vec<IndexDTO> = disks.iter().map(|d| index_dto_for(&conn, d)).collect();
    Json(list).into_response()
}

/// DEPRECATED (legacy, спека §8): тумблер индексации диска по именам.
pub(crate) async fn api_index_put(State(st): State<SharedState>, Path(disk_id): Path<String>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let Some(d) = find_disk(&disks, &disk_id).cloned() else {
        return not_found("Диск не найден");
    };
    // записи индексации создаются автоматически при первом включении
    let exists: bool = conn.query_row("SELECT 1 FROM DiskIndex WHERE diskId=?1", [&d.id], |_| Ok(true)).unwrap_or(false);
    if !exists {
        let _ = conn.execute(
            "INSERT INTO DiskIndex(id,diskId,enabled,watchChanges) VALUES(?1,?2,?3,?4)",
            params![db::new_id(), d.id,
                body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
                body.get("watchChanges").and_then(|v| v.as_bool()).unwrap_or(d.kind == "local")],
        );
        db::log_event(&conn, "index", "info", &format!("Индексация {}: {}", d.name, if body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true) { "включена" } else { "отключена" }), None);
    } else {
        if let Some(v) = body.get("enabled").and_then(|v| v.as_bool()) {
            let _ = conn.execute("UPDATE DiskIndex SET enabled=?1 WHERE diskId=?2", params![v, d.id]);
            db::log_event(&conn, "index", "info", &format!("Индексация {}: {}", d.name, if v { "включена" } else { "отключена" }), None);
        }
        if let Some(v) = body.get("watchChanges").and_then(|v| v.as_bool()) {
            let _ = conn.execute("UPDATE DiskIndex SET watchChanges=?1 WHERE diskId=?2", params![v, d.id]);
            db::log_event(&conn, "index", "info", &format!("Наблюдение за изменениями {}: {}", d.name, if v { "включено" } else { "отключено" }), None);
        }
    }
    Json(index_dto_for(&conn, &d)).into_response()
}

/// DEPRECATED (legacy, спека §8): синхронный скан имён на диске (без прогресса).
pub(crate) async fn api_index_scan(State(st): State<SharedState>, Path(disk_id): Path<String>) -> Response {
    // долго: выполняем вне блокировки БД до записи результатов
    let disks = crate::disks::enumerate();
    let Some(d) = find_disk(&disks, &disk_id).cloned() else {
        return not_found("Диск не найден");
    };
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        let exists: bool = conn.query_row("SELECT 1 FROM DiskIndex WHERE diskId=?1", [&d.id], |_| Ok(true)).unwrap_or(false);
        if !exists {
            return bad("Индексация для диска отключена/не создана");
        }
        let status: String = conn.query_row("SELECT status FROM DiskIndex WHERE diskId=?1", [&d.id], |r| r.get(0)).unwrap_or_default();
        if status == "scanning" {
            return err("Сканирование уже выполняется", StatusCode::CONFLICT);
        }
        let _ = conn.execute("UPDATE DiskIndex SET status='scanning' WHERE diskId=?1", [&d.id]);
    }

    let prev: i64 = st
        .db
        .0
        .lock()
        .unwrap()
        .query_row("SELECT filesCount FROM DiskIndex WHERE diskId=?1", [&d.id], |r| r.get(0))
        .unwrap_or(0);

    // обход диска выполняется без блокировки общей БД
    let out = ops::index_scan(&d);

    let db_mb = ((out.files_count as f64) / 15240.0 * 10.0).round() / 10.0;
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        let _ = conn.execute(
            "UPDATE DiskIndex SET status='idle', lastScanAt=?1, scanDurationSec=?2, filesCount=?3, totalBytes=?4, dbSizeMb=?5 WHERE diskId=?6",
            params![db::now_ms(), out.duration_sec, out.files_count, out.total_bytes, db_mb, d.id],
        );
        let dur_txt = if out.duration_sec < 60.0 {
            format!("{:.1} с", out.duration_sec)
        } else {
            format!("{:.1} мин", out.duration_sec / 60.0)
        };
        db::log_event(
            &conn,
            "index",
            "success",
            &format!("Индексация {} завершена — {} файлов за {dur_txt}", d.name, out.files_count),
            Some(&format!(r#"{{"disk":"{}","files":{},"duration":{}}}"#, d.code, out.files_count, out.duration_sec)),
        );
    }
    let delta = out.files_count - prev;
    Json(json!({
        "ok": true,
        "filesCount": out.files_count,
        "totalBytes": out.total_bytes,
        "dbSizeMb": db_mb,
        "lastScanAt": db::now_ms(),
        "scanDurationSec": out.duration_sec,
        "delta": delta,
        "indexedRecords": out.files_count,
    }))
    .into_response()
}

/// Открыть проводник с выделенным файлом (клик по файлу в результатах поиска).
/// Несуществующий файл (индекс мог устареть) — открываем саму папку.
#[cfg(windows)]
fn explorer_reveal(target: &str) -> bool {
    use std::os::windows::process::CommandExt;
    // raw_arg обязателен: обычный .arg() обернул бы /select,"…" в кавычки целиком,
    // и explorer перестал бы понимать аргумент
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", target))
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .is_ok()
}

#[cfg(not(windows))]
fn explorer_reveal(target: &str) -> bool {
    std::process::Command::new("xdg-open").arg(target).spawn().is_ok()
}

pub(crate) async fn api_index_reveal(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let path = body.get("path").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    if path.is_empty() {
        return bad("Укажите путь к файлу");
    }
    let p = std::path::Path::new(&path);
    if !p.is_absolute() {
        return bad("Путь должен быть абсолютным");
    }
    if p.is_file() {
        if !explorer_reveal(&path) {
            return bad("Не удалось открыть проводник");
        }
    } else if p.parent().is_some_and(|d| d.is_dir()) {
        // файла больше нет (индекс устарел) — открываем папку, где он был
        let dir = p.parent().unwrap().display().to_string();
        if !explorer_reveal(&dir) {
            return bad("Не удалось открыть проводник");
        }
    } else {
        return not_found("Файл не найден (индекс мог устареть — пересканируйте диск)");
    }
    Json(json!({ "ok": true })).into_response()
}
/// DEPRECATED (legacy, спека §8): поиск по именам файлов (LIKE-префильтр).
pub(crate) async fn api_index_search(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let query = q.get("q").cloned().unwrap_or_default().trim().to_string();
    let disk_id = q.get("diskId").cloned().unwrap_or_default();
    let limit: usize = q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(50).clamp(10, 100);

    if query.len() < 2 {
        return Json(IndexSearchDTO { query, total: 0, truncated: false, results: vec![] }).into_response();
    }

    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let ql = query.to_lowercase();

    struct Row {
        rank: i32,
        dto: IndexedFileDTO,
    }
    let mut scored: Vec<Row> = Vec::new();
    {
        // префильтрация в SQL: реальный индекс — миллионы строк, без LIKE
        // выборка не покрывала бы весь том (раньше корпус был генерированный)
        let like = format!("%{ql}%");
        let mut stmt = conn
            .prepare("SELECT f.id, f.diskId, f.path, f.name, f.ext, f.sizeBytes, f.modifiedAt FROM IndexedFile f WHERE (?1='' OR f.diskId=?1) AND (f.name LIKE ?2 OR f.path LIKE ?2 OR f.ext = ?3) LIMIT 20000")
            .unwrap();
        let rows = stmt
            .query_map(params![disk_id, like, ql], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .unwrap();
        for (id, did, path, name, ext, size, mtime) in rows.flatten() {
            let nl = name.to_lowercase();
            let rank = if nl == ql {
                0
            } else if nl.starts_with(&ql) {
                1
            } else if nl.contains(&ql) {
                2
            } else if path.to_lowercase().contains(&ql) {
                3
            } else if ext.to_lowercase() == ql {
                4
            } else {
                continue;
            };
            let (dname, dcode) = disks
                .iter()
                .find(|d| d.id == did)
                .map(|d| (d.name.clone(), d.code.clone()))
                .unwrap_or_default();
            scored.push(Row {
                rank,
                dto: IndexedFileDTO {
                    id,
                    diskId: did,
                    diskName: dname,
                    diskCode: dcode,
                    name,
                    path,
                    ext,
                    sizeBytes: size,
                    modifiedAt: mtime,
                },
            });
        }
    }
    scored.sort_by(|a, b| a.rank.cmp(&b.rank).then(b.dto.sizeBytes.cmp(&a.dto.sizeBytes)).then(b.dto.modifiedAt.cmp(&a.dto.modifiedAt)));
    let total = scored.len() as i64;
    let results: Vec<IndexedFileDTO> = scored.into_iter().take(limit).map(|s| s.dto).collect();
    let truncated = total > results.len() as i64;
    Json(IndexSearchDTO { query, total, truncated, results }).into_response()
}

// ───────────────────────── Ф1: контент-индексация (спека §8/8.1) ─────────────────────────

/// GET /api/index/sources — список источников + счётчики (контракт 8.1).
pub(crate) async fn api_idx_sources_get(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    Json(ops::idx_sources_list(&conn)).into_response()
}

/// POST /api/index/sources {kind, path} → {ok, id}. Букву сетевого диска в UNC
/// конвертирует клиент (§10); здесь — нормализация пути и запрет дубликата.
pub(crate) async fn api_idx_sources_post(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let kind = body.get("kind").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let path = body.get("path").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::idx_source_create(&conn, &kind, &path) {
        Ok(id) => Json(json!({ "ok": true, "id": id })).into_response(),
        Err(e) => bad(&e),
    }
}

/// PATCH /api/index/sources/{id} {enabled?, auto?} — тумблеры; enabled=false
/// приостанавливает участие источника в сканах. Ответ — обновлённый DTO.
pub(crate) async fn api_idx_sources_patch(
    State(st): State<SharedState>,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let enabled = body.get("enabled").and_then(|v| v.as_bool());
    let auto = body.get("auto").and_then(|v| v.as_bool());
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::idx_source_patch(&conn, &id, enabled, auto) {
        Some(dto) => Json(dto).into_response(),
        None => not_found("Источник не найден"),
    }
}

/// DELETE /api/index/sources/{id} → {ok}: источник + его IdxFile + IdxFts.
pub(crate) async fn api_idx_sources_delete(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    if ops::idx_source_delete(&conn, &id) {
        Json(json!({ "ok": true })).into_response()
    } else {
        not_found("Источник не найден")
    }
}

/// POST /api/index/sources/{id}/rescan → {ok, jobId}: полный перескан как job
/// (единоразово один активный job на ядро).
pub(crate) async fn api_idx_rescan(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    if ops::idx_active_job().is_some() {
        return err("Сканирование уже выполняется", StatusCode::CONFLICT);
    }
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        let (enabled, status): (i64, String) = match conn
            .query_row("SELECT enabled, status FROM IdxSource WHERE id=?1", [&id], |r| Ok((r.get(0)?, r.get(1)?)))
        {
            Ok(v) => v,
            Err(_) => return not_found("Источник не найден"),
        };
        if enabled == 0 {
            return bad("Источник отключён — включите его перед сканом");
        }
        if status == "scanning" {
            return err("Источник уже сканируется", StatusCode::CONFLICT);
        }
        let _ = conn.execute("UPDATE IdxSource SET status='scanning', error=NULL WHERE id=?1", [&id]);
    }
    match ops::idx_scan_start(id.clone()) {
        Ok(job_id) => Json(json!({ "ok": true, "jobId": job_id })).into_response(),
        Err(e) => {
            let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
            let _ = conn.execute("UPDATE IdxSource SET status='idle' WHERE id=?1", [&id]);
            err(&e, StatusCode::CONFLICT)
        }
    }
}

/// GET /api/index/job?id= — прогресс job'а (образец: /api/cleanup/progress?id=).
pub(crate) async fn api_idx_job(Query(q): Query<HashMap<String, String>>) -> Response {
    let id = q.get("id").cloned().unwrap_or_default();
    match ops::idx_job_get(&id) {
        Some(j) => Json(j).into_response(),
        None => Json(json!({ "done": true })).into_response(),
    }
}

/// POST /api/index/stop → {ok}: флаг в активном job, воркер проверяет между файлами.
pub(crate) async fn api_idx_stop() -> Response {
    if let Some(id) = ops::idx_active_job() {
        ops::idx_job_stop(&id);
    }
    Json(json!({ "ok": true })).into_response()
}

/// GET /api/index/status → {scanning, totals:{files,pending,done,failed,ocrPending}}.
pub(crate) async fn api_idx_status(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let scanning: i64 = conn
        .query_row("SELECT COUNT(*) FROM IdxSource WHERE status='scanning'", [], |r| r.get(0))
        .unwrap_or(0);
    let (files, pending, done, failed, ocr_pending): (i64, i64, i64, i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), \
             COALESCE(SUM(state='pending'),0), COALESCE(SUM(state='text_done'),0), \
             COALESCE(SUM(state='failed'),0), COALESCE(SUM(state IN ('ocr_skipped','ocr_pending')),0) \
             FROM IdxFile",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap_or_default();
    Json(json!({
        "scanning": scanning > 0,
        "totals": {
            "files": files,
            "pending": pending,
            "done": done,
            "failed": failed,
            "ocrPending": ocr_pending,
        }
    }))
    .into_response()
}

/// GET /api/index/full-search?q&limit&offset&sourceId? — FTS5 + доранжирование,
/// сниппеты с маркерами <mark></mark> (контракт 8.1).
pub(crate) async fn api_idx_full_search(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let query = q.get("q").cloned().unwrap_or_default();
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(50);
    let offset = q.get("offset").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    let source_id = q.get("sourceId").cloned().unwrap_or_default();
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    Json(ops::idx_search(&conn, &query, limit, offset, &source_id)).into_response()
}

/// GET /api/index/file-content?id= — проиндексированный текст документа для
/// правой панели просмотра результатов поиска (обрезан до PREVIEW_MAX_CHARS).
pub(crate) async fn api_idx_file_content(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let id = q.get("id").cloned().unwrap_or_default();
    if id.trim().is_empty() {
        return bad("Не указан файл");
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::idx_file_content(&conn, &id) {
        Some(dto) => Json(dto).into_response(),
        None => not_found("Файл не найден в индексе"),
    }
}

/// GET /api/index/ocr-pack — статус пака + sidecar (Ф2, контракт 8.1 + расширение).
pub(crate) async fn api_idx_ocr_pack(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    Json(ops::ocr_pack::status_dto(&conn)).into_response()
}

/// POST /api/index/ocr-pack/install {zipPath, enabled?} → {ok, version}:
/// распаковка GGUF + llama-server.exe в %ProgramData%\DiskWarden\ocr-pack\,
/// проверка имён/магий/SHA-256 (PACK.json), сброс ocr_skipped → переизвлечение.
/// Без zipPath, но с {enabled} — только переключение тумблера OCR.
pub(crate) async fn api_idx_ocr_pack_install(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let zip_path = body.get("zipPath").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let enabled = body.get("enabled").and_then(|v| v.as_bool());
    if zip_path.trim().is_empty() && enabled.is_none() {
        return bad("Укажите zipPath (или enabled для переключения тумблера OCR)");
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::ocr_pack::pack_install(&conn, &zip_path, enabled) {
        Ok(version) => Json(json!({ "ok": true, "version": version })).into_response(),
        Err(e) => bad(&e),
    }
}

/// POST /api/index/ocr-pack/remove → {ok}: остановка sidecar + удаление файлов пака,
/// ocr_pending → ocr_skipped.
pub(crate) async fn api_idx_ocr_pack_remove(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::ocr_pack::pack_remove(&conn) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => bad(&e),
    }
}

/// POST /api/index/ocr-pack/device {device: "cpu"|"gpu"}: выбрать устройство
/// инференса OCR; sidecar перезапускается на следующей OCR-задаче.
/// Ответ — свежий статус пака (device/deviceUsed/gpuSupported).
pub(crate) async fn api_idx_ocr_pack_device(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let dev = body.get("device").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if dev != "cpu" && dev != "gpu" {
        return bad("device должен быть \"cpu\" или \"gpu\"");
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    ops::ocr_pack::set_device(&conn, &dev);
    Json(ops::ocr_pack::status_dto(&conn)).into_response()
}

/// POST /api/index/ocr-pack/load {mode: "max"|"medium"|"background"}: режим
/// нагрузки модели (потоки CPU, приоритет процесса, порог простоя sidecar).
/// Ответ — свежий статус пака (loadMode).
pub(crate) async fn api_idx_ocr_pack_load(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let mode = body.get("mode").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if mode != "max" && mode != "medium" && mode != "background" {
        return bad("mode должен быть \"max\", \"medium\" или \"background\"");
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    ops::ocr_pack::set_load_mode(&conn, &mode);
    Json(ops::ocr_pack::status_dto(&conn)).into_response()
}
