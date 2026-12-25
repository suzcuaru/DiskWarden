// Архивация по правилам (/api/archive-rules*) и поиск/удаление дубликатов.

use crate::db;
use crate::dto::*;
use crate::ops;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::params;
use serde_json::{json, Value};
use std::path::PathBuf;

use super::dto::{archive_dto, find_disk, selected_disks, ARCH_COLS};
use super::{bad, not_found, SharedState};

pub(crate) async fn api_archive_get(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let list: Vec<ArchiveRuleDTO> = conn
        .prepare(&format!("SELECT {ARCH_COLS} FROM ArchiveRule ORDER BY createdAt ASC"))
        .unwrap()
        .query_map([], archive_dto)
        .unwrap()
        .flatten()
        .collect();
    Json(list).into_response()
}

pub(crate) async fn api_archive_post(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let t = |k: &str| body.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let (Some(name), Some(src), Some(dst)) = (t("name"), t("sourcePath"), t("targetPath")) else {
        return bad("Укажите название, источник и приёмник");
    };
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let id = db::new_id();
    // расписание: дни недели (0=Пн..6=Вс) и время «ЧЧ:ММ» (пусто — интервальный режим)
    let arch_days: Vec<i64> = body
        .get("scheduleDays")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_i64()).filter(|d| (0..7).contains(d)).collect())
        .unwrap_or_default();
    let arch_time = body
        .get("scheduleTime")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && crate::engine::parse_hm(s).is_some())
        .map(String::from);
    let trigger = if body.get("triggerType").and_then(|v| v.as_str()) == Some("onconnect") { "onconnect" } else { "schedule" };
    let device_key = body.get("deviceKey").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let original_action = match body.get("originalAction").and_then(|v| v.as_str()) {
        Some("keep") => "keep",
        Some("delete") => "delete",
        _ => "move",
    };
    // режим архивации: plain (папка) или zip (сжатие), структура приёмника, удержание
    let archive_mode = if body.get("archiveMode").and_then(|v| v.as_str()) == Some("zip") { "zip" } else { "plain" };
    let structure = crate::ops::archive::normalize_structure(body.get("structure").and_then(|v| v.as_str()).unwrap_or(""));
    let archive_name = body.get("archiveName").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let zip_level = (body.get("zipLevel").and_then(|v| v.as_f64()).unwrap_or(6.0) as i64).clamp(1, 9);
    let retention_mode = match body.get("retentionMode").and_then(|v| v.as_str()) {
        Some("days") => "days",
        Some("count") => "count",
        _ => "none",
    };
    let retention_value = (body.get("retentionValue").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64).max(0);
    // формат сжатия (движок RustyRar): zip | 7z | tar.gz | tar.zst
    let compress_format = match body.get("compressFormat").and_then(|v| v.as_str()) {
        Some("7z") => "7z",
        Some("tar.gz") => "tar.gz",
        Some("tar.zst") => "tar.zst",
        _ => "zip",
    };
    // условия: тихие часы «HH:MM»–«HH:MM» и мин. свободное место на приёмнике (МБ)
    let hm = |v: Option<&str>| -> String {
        let s = v.unwrap_or("").trim();
        if !s.is_empty() && crate::engine::parse_hm(s).is_some() { s.to_string() } else { String::new() }
    };
    let quiet_start = hm(body.get("quietStart").and_then(|v| v.as_str()));
    let quiet_end = hm(body.get("quietEnd").and_then(|v| v.as_str()));
    let min_free_mb = (body.get("minFreeMb").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64).max(0);
    // версионирование («локальный git попроще»): копии перезаписанных файлов
    let versioning = body.get("versioning").and_then(|v| v.as_bool()).unwrap_or(false);
    let version_keep_mode = match body.get("versionKeepMode").and_then(|v| v.as_str()) {
        Some("days") => "days",
        _ => "count",
    };
    let version_keep_value = (body.get("versionKeepValue").and_then(|v| v.as_f64()).unwrap_or(10.0) as i64).clamp(1, 500);
    // версионирование-режим: наблюдаемая папка и триггер (change | schedule)
    let version_source = body.get("versionSource").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let version_trigger = if body.get("versionTrigger").and_then(|v| v.as_str()) == Some("change") { "change" } else { "schedule" };
    let _ = conn.execute(
        "INSERT INTO ArchiveRule(id,name,sourcePath,targetPath,fileTypes,dateSource,intervalHours,enabled,createdAt,scheduleDays,scheduleTime,triggerType,deviceKey,originalAction,archiveMode,structure,archiveName,zipLevel,retentionMode,retentionValue,compressFormat,quietStart,quietEnd,minFreeMB,versioning,versionKeepMode,versionKeepValue,versionSource,versionTrigger) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)",
        params![
            id, name, src, dst,
            body.get("fileTypes").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("*"),
            if body.get("dateSource").and_then(|v| v.as_str()) == Some("moved") { "moved" } else { "created" },
            (body.get("intervalHours").and_then(|v| v.as_f64()).unwrap_or(24.0) as i64).max(1),
            body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
            db::now_ms(),
            serde_json::to_string(&arch_days).unwrap_or_else(|_| "[]".into()),
            arch_time,
            trigger,
            device_key,
            original_action,
            archive_mode,
            structure,
            archive_name,
            zip_level,
            retention_mode,
            retention_value,
            compress_format,
            quiet_start,
            quiet_end,
            min_free_mb,
            versioning,
            version_keep_mode,
            version_keep_value,
            version_source,
            version_trigger,
        ],
    );
    db::log_event(&conn, "archive", "info", &format!("Создано правило архивации «{name}»: {src} → {dst}"), None);
    Json(json!({ "ok": true, "id": id })).into_response()
}

pub(crate) async fn api_archive_put(State(st): State<SharedState>, Path(id): Path<String>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let exists: bool = conn.query_row("SELECT 1 FROM ArchiveRule WHERE id=?1", [&id], |_| Ok(true)).unwrap_or(false);
    if !exists {
        return not_found("Правило архивации не найдено");
    }
    let mut sets = Vec::new();
    let mut vals: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    macro_rules! add {
        ($col:expr, $v:expr) => {{
            sets.push(format!("{}=?{}", $col, vals.len() + 1));
            vals.push(Box::new($v));
        }};
    }
    if let Some(v) = body.get("name").and_then(|v| v.as_str()) { add!("name", v.trim().to_string()); }
    if let Some(v) = body.get("sourcePath").and_then(|v| v.as_str()) { add!("sourcePath", v.trim().to_string()); }
    if let Some(v) = body.get("targetPath").and_then(|v| v.as_str()) { add!("targetPath", v.trim().to_string()); }
    if let Some(v) = body.get("fileTypes").and_then(|v| v.as_str()) {
        add!("fileTypes", if v.trim().is_empty() { "*".into() } else { v.trim().to_string() });
    }
    if let Some(v) = body.get("dateSource") { add!("dateSource", if v == "moved" { "moved".to_string() } else { "created".to_string() }); }
    if let Some(v) = body.get("intervalHours").and_then(|v| v.as_f64()) { add!("intervalHours", (v as i64).max(1)); }
    if let Some(v) = body.get("enabled").and_then(|v| v.as_bool()) { add!("enabled", v); }
    // расписание: дни недели и время («»/null — по интервалу)
    if let Some(v) = body.get("scheduleDays") {
        let days: Vec<i64> = v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).filter(|d| (0..7).contains(d)).collect()).unwrap_or_default();
        add!("scheduleDays", serde_json::to_string(&days).unwrap_or_else(|_| "[]".into()));
    }
    if let Some(v) = body.get("scheduleTime") {
        let s = v.as_str().unwrap_or("").trim();
        let s = if s.is_empty() || crate::engine::parse_hm(s).is_some() { s.to_string() } else { String::new() };
        add!("scheduleTime", s);
    }
    if let Some(v) = body.get("triggerType") {
        add!("triggerType", if v == "onconnect" { "onconnect".to_string() } else { "schedule".to_string() });
    }
    if let Some(v) = body.get("deviceKey") {
        add!("deviceKey", v.as_str().unwrap_or("").trim().to_string());
    }
    if let Some(v) = body.get("originalAction") {
        add!("originalAction", match v.as_str() {
            Some("keep") => "keep".to_string(),
            Some("delete") => "delete".to_string(),
            _ => "move".to_string(),
        });
    }
    if let Some(v) = body.get("archiveMode") {
        add!("archiveMode", if v.as_str() == Some("zip") { "zip".to_string() } else { "plain".to_string() });
    }
    if let Some(v) = body.get("structure") {
        add!("structure", crate::ops::archive::normalize_structure(v.as_str().unwrap_or("")));
    }
    if let Some(v) = body.get("archiveName") {
        add!("archiveName", v.as_str().unwrap_or("").trim());
    }
    if let Some(v) = body.get("zipLevel").and_then(|v| v.as_f64()) {
        add!("zipLevel", (v as i64).clamp(1, 9));
    }
    if let Some(v) = body.get("retentionMode") {
        add!("retentionMode", match v.as_str() {
            Some("days") => "days".to_string(),
            Some("count") => "count".to_string(),
            _ => "none".to_string(),
        });
    }
    if let Some(v) = body.get("retentionValue").and_then(|v| v.as_f64()) {
        add!("retentionValue", (v as i64).max(0));
    }
    if let Some(v) = body.get("compressFormat") {
        add!("compressFormat", match v.as_str() {
            Some("7z") => "7z",
            Some("tar.gz") => "tar.gz",
            Some("tar.zst") => "tar.zst",
            _ => "zip",
        });
    }
    // условия: тихие часы и мин. свободное место на приёмнике
    if let Some(v) = body.get("quietStart") {
        let s = v.as_str().unwrap_or("").trim();
        add!("quietStart", if s.is_empty() || crate::engine::parse_hm(s).is_some() { s.to_string() } else { String::new() });
    }
    if let Some(v) = body.get("quietEnd") {
        let s = v.as_str().unwrap_or("").trim();
        add!("quietEnd", if s.is_empty() || crate::engine::parse_hm(s).is_some() { s.to_string() } else { String::new() });
    }
    if let Some(v) = body.get("minFreeMb").and_then(|v| v.as_f64()) {
        add!("minFreeMB", (v as i64).max(0));
    }
    // версионирование
    if let Some(v) = body.get("versioning").and_then(|v| v.as_bool()) {
        add!("versioning", v);
    }
    if let Some(v) = body.get("versionKeepMode") {
        add!("versionKeepMode", match v.as_str() {
            Some("days") => "days".to_string(),
            _ => "count".to_string(),
        });
    }
    if let Some(v) = body.get("versionKeepValue").and_then(|v| v.as_f64()) {
        add!("versionKeepValue", (v as i64).clamp(1, 500));
    }
    if let Some(v) = body.get("versionSource") {
        add!("versionSource", v.as_str().unwrap_or("").trim().to_string());
    }
    if let Some(v) = body.get("versionTrigger") {
        add!("versionTrigger", if v.as_str() == Some("change") { "change".to_string() } else { "schedule".to_string() });
    }
    if !sets.is_empty() {
        vals.push(Box::new(id.clone()));
        let sql = format!("UPDATE ArchiveRule SET {} WHERE id=?", sets.join(","));
        let _ = conn.execute(&sql, rusqlite::params_from_iter(vals.iter().map(|b| b.as_ref())));
    }
    Json(json!({ "ok": true, "id": id })).into_response()
}

pub(crate) async fn api_archive_delete(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let name: Option<String> = conn.query_row("SELECT name FROM ArchiveRule WHERE id=?1", [&id], |r| r.get(0)).ok();
    let Some(name) = name else {
        return not_found("Правило архивации не найдено");
    };
    let _ = conn.execute("DELETE FROM ArchiveRule WHERE id=?1", [&id]);
    db::log_event(&conn, "archive", "warning", &format!("Удалено правило архивации «{name}»"), None);
    Json(json!({ "ok": true })).into_response()
}

pub(crate) async fn api_archive_preview(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::archive_preview(&conn, &id) {
        Some((rule_name, src, dst, mode, structure_label, files)) => Json(ArchivePreviewDTO {
            ruleName: rule_name,
            sourcePath: src,
            targetPath: dst,
            archiveMode: mode,
            structureLabel: structure_label,
            files,
        })
        .into_response(),
        None => not_found("Правило архивации не найдено"),
    }
}

pub(crate) async fn api_archive_run(State(st): State<SharedState>, Path(id): Path<String>, body: Option<Json<Value>>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    // Клиент может подменить источник (файлы MTP сначала складываются в staging
    // в пользовательской сессии) и действие с оригиналами для этого запуска.
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let src_override = body.get("sourcePath").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
    let action_override = body.get("originalAction").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
    let exists: bool = conn.query_row("SELECT 1 FROM ArchiveRule WHERE id=?1", [&id], |_| Ok(true)).unwrap_or(false);
    if !exists {
        return not_found("Правило архивации не найдено");
    }
    let (rule_src, rule_dst, is_versioning, vsrc): (String, String, i64, String) = conn
        .query_row(
            "SELECT COALESCE(sourcePath,''), COALESCE(targetPath,''), COALESCE(versioning,0), COALESCE(versionSource,'') FROM ArchiveRule WHERE id=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap_or_default();
    // версионирование как самостоятельный режим: источник — папка наблюдения
    if is_versioning != 0 && !vsrc.trim().is_empty() {
        let net_v = crate::disks::is_network_path(&vsrc);
        if net_v {
            db::enqueue_client_job(&conn, "archive", &id, "вручную из панели");
            let _ = conn.execute("UPDATE ArchiveRule SET runState='queued', runProgress=0 WHERE id=?1", [&id]);
            return Json(json!({ "ok": true, "movedCount": 0, "movedBytes": 0, "durationMs": 0, "files": [], "retentionRemoved": 0, "queued": true })).into_response();
        }
        return match ops::archive::version_pass(&conn, &id) {
            Some((saved, bytes, ms, files, retention)) => Json(json!({
                "ok": true, "movedCount": saved, "movedBytes": bytes, "durationMs": ms,
                "files": files, "retentionRemoved": retention,
            }))
            .into_response(),
            None => not_found("Правило архивации не найдено"),
        };
    }
    let net = src_override.is_none()
        && (crate::disks::is_network_path(&rule_src) || crate::disks::is_network_path(&rule_dst));
    if net {
        db::enqueue_client_job(&conn, "archive", &id, "вручную из панели");
        // живой прогресс: задание ушло клиенту — правило в очереди
        let _ = conn.execute("UPDATE ArchiveRule SET runState='queued', runProgress=0 WHERE id=?1", [&id]);
        return Json(json!({ "ok": true, "movedCount": 0, "movedBytes": 0, "durationMs": 0, "files": [], "retentionRemoved": 0, "queued": true })).into_response();
    }
    match ops::archive_run_with(&conn, &id, src_override, action_override) {
        Some((count, bytes, ms, files, retention)) => Json(json!({
            "ok": true, "movedCount": count, "movedBytes": bytes, "durationMs": ms,
            "files": files, "retentionRemoved": retention,
        }))
        .into_response(),
        None => not_found("Правило архивации не найдено"),
    }
}

/// Статус движка сжатия RustyRar: найден ли CLI и его версия.
pub(crate) async fn api_archive_engine() -> Response {
    let (found, path, version) = tokio::task::spawn_blocking(crate::ops::archive::engine_status)
        .await
        .unwrap_or((false, None, None));
    Json(json!({ "found": found, "path": path, "version": version })).into_response()
}

/// Версии файлов приёмника (версионирование «локальный git попроще»).
/// Считается в вызывающем процессе: для клиента это его сессия с правами на шары.
/// targetPath передаётся в теле — обработчик без состояния (одинаков у клиента и службы).
pub(crate) async fn api_archive_versions(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let t = |k: &str| body.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let (Some(id), Some(dst)) = (t("ruleId"), t("targetPath")) else {
        return bad("Укажите правило и приёмник");
    };
    let files = tokio::task::spawn_blocking(move || ops::archive::versions_list(&dst, &id))
        .await
        .unwrap_or_default();
    Json(json!({ "files": files })).into_response()
}

/// Откат файла к выбранной версии.
pub(crate) async fn api_archive_versions_restore(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let t = |k: &str| body.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let (Some(id), Some(dst), Some(rel), Some(version)) = (t("ruleId"), t("targetPath"), t("path"), t("version")) else {
        return bad("Укажите правило, приёмник, путь и версию");
    };
    let res = tokio::task::spawn_blocking(move || ops::archive::versions_restore(&dst, &id, &rel, &version))
        .await
        .unwrap_or_else(|e| Err(format!("{e}")));
    match res {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => bad(&e),
    }
}

/// Быстрая проверка папки-источника из диалога: сколько файлов/байт под фильтр
/// типов попадает сейчас (считается в вызывающем процессе — для клиента это его сессия
/// с правами на сетевые шары).
pub(crate) async fn api_archive_source_preview(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let path = body.get("path").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let Some(path) = path else {
        return bad("Укажите путь");
    };
    let file_types = body.get("fileTypes").and_then(|v| v.as_str()).unwrap_or("*").to_string();
    let path = path.to_string();
    let res = tokio::task::spawn_blocking(move || crate::ops::archive::source_preview(&path, &file_types))
        .await
        .unwrap_or((0, 0, Vec::new(), false));
    Json(json!({ "files": res.0, "bytes": res.1, "samples": res.2, "truncated": res.3 })).into_response()
}
// ───────────────────────── /api/duplicates ─────────────────────────

// ───────────────────────── Игнор дубликатов ─────────────────────────

/// Пути, помеченные «не удалять и не показывать при следующем скане».
pub(crate) async fn api_dup_ignored(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let paths: Vec<String> = conn
        .prepare("SELECT path FROM IgnoredFile ORDER BY createdAt DESC")
        .and_then(|mut s| s.query_map([], |r| r.get(0)).map(|rows| rows.flatten().collect()))
        .unwrap_or_default();
    Json(json!({ "paths": paths })).into_response()
}

/// Пометить файлы как игнорируемые.
pub(crate) async fn api_dup_ignore(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let body = body.map(|b| b.0).unwrap_or_default();
    let paths: Vec<String> = body
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if paths.is_empty() {
        return bad("Укажите файлы");
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    for p in &paths {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO IgnoredFile(path,createdAt) VALUES(?1,?2)",
            params![p, db::now_ms()],
        );
    }
    Json(json!({ "ok": true, "count": paths.len() })).into_response()
}

/// Снять пометку «игнорировать».
pub(crate) async fn api_dup_unignore(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let body = body.map(|b| b.0).unwrap_or_default();
    let paths: Vec<String> = body
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if paths.is_empty() {
        return bad("Укажите файлы");
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    for p in &paths {
        let _ = conn.execute("DELETE FROM IgnoredFile WHERE path=?1", params![p]);
    }
    Json(json!({ "ok": true })).into_response()
}

pub(crate) async fn api_dup_scan(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let sel = match selected_disks(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let d = sel[0].clone();
    let min_mb = body.get("minSizeMb").and_then(|v| v.as_f64()).unwrap_or(10.0).max(1.0) as i64;
    let root = body
        .get("path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&d.target));

    // папка из запроса имеет смысл только для одного диска; иначе — корни всех выбранных
    let roots: Vec<PathBuf> = if body.get("path").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty()) {
        vec![root]
    } else {
        sel.iter().map(|d| PathBuf::from(&d.target)).collect()
    };
    let root = roots[0].clone();
    let _ = root;

    let t0 = std::time::Instant::now();
    let (scanned, groups) = ops::scan_duplicates_many(&roots, min_mb);
    // игнорируемые файлы не показываем и не считаем как «впустую»
    let ignored: std::collections::HashSet<String> = {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        conn.prepare("SELECT path FROM IgnoredFile")
            .and_then(|mut s| s.query_map([], |r| r.get(0)).map(|rows| rows.flatten().collect()))
            .unwrap_or_default()
    };
    let groups_json: Vec<Value> = groups
        .iter()
        .filter_map(|g| {
            let files: Vec<Value> = g
                .files
                .iter()
                .filter(|(p, _, _)| !ignored.contains(p))
                .map(|(p, s, m)| json!({ "path": p, "size": s, "modifiedAt": m }))
                .collect();
            if files.len() < 2 {
                return None;
            }
            let wasted = (files.len() as i64 - 1) * g.files[0].1;
            Some(json!({
                "id": g.id,
                "hash": g.hash,
                "fileName": g.file_name,
                "files": files,
                "wastedBytes": wasted,
            }))
        })
        .collect();
    let total_wasted: i64 = groups_json.iter().filter_map(|g| g.get("wastedBytes").and_then(|v| v.as_i64())).sum();

    Json(json!({
        "diskIds": sel.iter().map(|d| d.id.clone()).collect::<Vec<_>>(),
        "diskId": d.id,
        "diskKind": if sel.iter().any(|x| x.kind == "network") { "network".to_string() } else { d.kind.clone() },
        "durationMs": t0.elapsed().as_millis() as i64,
        "latencyMs": if d.kind == "network" { d.latency_ms } else { 0.0 },
        "groups": groups_json,
        "totalWasted": total_wasted,
        "scannedFiles": scanned,
        "note": if sel.iter().any(|x| x.kind == "network") { Some("Сканирование сетевого ресурса: сравнение хешей выполняется по SMB/NFS, скорость зависит от канала") } else { None },
    }))
    .into_response()
}

pub(crate) async fn api_dup_delete(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let disk_id = body.get("diskId").and_then(|v| v.as_str());

    let paths: Vec<String> = body
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if paths.is_empty() {
        return bad("Укажите диск и файлы");
    }
    let job = body.get("jobId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let disks = crate::disks::enumerate();
    let d = disk_id.and_then(|id| find_disk(&disks, id)).cloned();
    let total_files = paths.len() as i64;
    // удаление тысяч файлов — блокирующее: выносим в spawn_blocking, без DB-лока на время работы;
    // живой прогресс — в общий канал /api/cleanup/progress по jobId
    let paths_job = paths.clone();
    let job_key = job.clone();
    let freed = tokio::task::spawn_blocking(move || {
        let mut freed = 0i64;
        let mut done = 0i64;
        for p in &paths_job {
            let pb = PathBuf::from(p);
            if let Ok(md) = std::fs::metadata(&pb) {
                if std::fs::remove_file(&pb).is_ok() {
                    freed += md.len() as i64;
                }
            }
            done += 1;
            if !job_key.is_empty() {
                ops::cleanup_progress_set(&job_key, done, total_files, done, freed, "Дубликаты");
            }
        }
        freed
    })
    .await
    .unwrap_or(0);
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    db::log_event(
        &conn,
        "duplicates",
        "success",
        &format!("Удалены дубликаты ({}): {} файлов, освобождено {}", d.as_ref().map(|d| d.target.clone()).unwrap_or_else(|| "несколько дисков".into()), paths.len(), ops::gb_label(freed)),
        Some(&format!(r#"{{"disk":"{}","freedBytes":{}}}"#, d.as_ref().map(|d| d.code.clone()).unwrap_or_default(), freed)),
    );
    Json(json!({ "freedBytes": freed, "deleted": paths.len() })).into_response()
}
