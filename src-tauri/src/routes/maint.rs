// Обслуживание базы (/api/maintenance/*): резервные копии, восстановление,
// размер базы, сжатие и суммаризация истории.

use crate::maintenance;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::{bad, SharedState};

/// Состояние обслуживания: размер базы, папка копий, список копий.
pub(crate) async fn api_maintenance_get(State(st): State<SharedState>) -> Response {
    let last = {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        crate::db::get_setting(&conn, "_lastBackupAt")
            .and_then(|v| v.parse::<i64>().ok())
            .or_else(|| maintenance::list_backups().first().map(|b| b.at))
    };
    let backups = maintenance::list_backups();
    Json(json!({
        "dbSizeBytes": crate::db_size_bytes(),
        "backupDir": maintenance::backup_dir().map(|d| d.display().to_string()),
        "lastBackupAt": maintenance::last_backup_at().or(last),
        "backups": backups,
    }))
    .into_response()
}

/// Создать копию сейчас.
pub(crate) async fn api_maintenance_backup(State(st): State<SharedState>) -> Response {
    let (conn, res) = {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        let keep = crate::db::get_settings(&conn).backup_keep.clamp(1, 60) as usize;
        let res = maintenance::create_backup(&conn, keep);
        (conn, res)
    };
    match res {
        Ok(b) => {
            crate::db::set_setting(&conn, "_lastBackupAt", &crate::db::now_ms().to_string());
            crate::db::log_event(&conn, "system", "success", &format!("Резервная копия создана: {}", b.name), None);
            Json(json!({ "ok": true, "backup": b })).into_response()
        }
        Err(e) => bad(&e),
    }
}

/// Удалить копию.
pub(crate) async fn api_maintenance_backup_delete(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    if !maintenance::valid_backup_name(&name) {
        return bad("Недопустимое имя копии");
    }
    let Some(path) = maintenance::backup_dir().map(|d| d.join(&name)) else {
        return bad("Папка копий недоступна");
    };
    match std::fs::remove_file(path) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(_) => bad("Не удалось удалить копию"),
    }
}

/// Восстановить базу из копии. После восстановления рекомендуется перезапуск.
pub(crate) async fn api_maintenance_backup_restore(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    if !maintenance::valid_backup_name(&name) {
        return bad("Недопустимое имя копии");
    }
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match maintenance::restore_backup(&mut conn, &name) {
        Ok(()) => {
            crate::db::log_event(&conn, "system", "warning", &format!("База восстановлена из копии {name} — рекомендуется перезапустить приложение"), None);
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => bad(&format!("Не удалось восстановить: {e}")),
    }
}

/// Сжать базу вручную: суммаризация + сброс WAL + VACUUM.
pub(crate) async fn api_maintenance_compact(State(st): State<SharedState>) -> Response {
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match maintenance::compact(&mut conn, crate::db::now_ms()) {
        Ok((before, after, h, l)) => {
            crate::db::set_setting(&conn, "_lastAutoCompact", &crate::db::now_ms().to_string());
            crate::db::log_event(
                &conn,
                "system",
                "success",
                &format!("База сжата: {} → {} (свёрнуто замеров: {h}, событий: {l})", crate::ops::gb_label(before), crate::ops::gb_label(after)),
                None,
            );
            Json(json!({ "ok": true, "before": before, "after": after, "foldedHistory": h, "foldedLogs": l, "dbSizeBytes": crate::db_size_bytes() })).into_response()
        }
        Err(e) => bad(&format!("Не удалось сжать базу: {e}")),
    }
}

/// Только суммаризация (без VACUUM): старые замеры → дневные строки.
pub(crate) async fn api_maintenance_summarize(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let (h, l) = maintenance::summarize(&conn, crate::db::now_ms());
    Json(json!({ "ok": true, "foldedHistory": h, "foldedLogs": l, "dbSizeBytes": crate::db_size_bytes() })).into_response()
}
