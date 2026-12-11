// Индексация дисков (/api/index*) и поиск по индексу.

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

pub(crate) async fn api_index_get(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let list: Vec<IndexDTO> = disks.iter().map(|d| index_dto_for(&conn, d)).collect();
    Json(list).into_response()
}

pub(crate) async fn api_index_put(State(st): State<SharedState>, Path(disk_id): Path<String>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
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
