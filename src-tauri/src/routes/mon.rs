// Внешний API v1 (для мониторов DWM и тонких клиентов) и управление
// сопряжёнными мониторами.

use crate::db;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;

use super::dto::{api_disk_brief, settings_dto};
use super::{err, not_found, Access, SharedState, VERSION};

pub(crate) async fn api_v1_overview(State(st): State<SharedState>) -> Response {
    let items: Vec<Value> = crate::disks::enumerate().iter().map(api_disk_brief).collect();
    let s = settings_dto(&st, true);
    let (active_rules, indexed): (i64, i64) = {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        let a = conn.query_row("SELECT COUNT(*) FROM CleanupRule WHERE enabled=1", [], |r| r.get(0)).unwrap_or(0);
        let b = conn.query_row("SELECT COUNT(*) FROM IndexedFile", [], |r| r.get(0)).unwrap_or(0);
        (a, b)
    };
    let now = db::now_ms();
    Json(json!({
        "app": "DiskWarden",
        "version": VERSION,
        "host": std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default(),
        "os": crate::os_support::friendly_name(),
        "arch": std::env::consts::ARCH,
        "time": now,
        "uptimeSec": st.started_at.max(0).saturating_div(1000).max(0).min(now / 1000).abs(),
        "rulesPaused": s.rulesPaused,
        "activeRules": active_rules,
        "indexedFiles": indexed,
        "disks": items,
    }))
    .into_response()
}

pub(crate) async fn api_v1_disks() -> Response {
    let items: Vec<Value> = crate::disks::enumerate().iter().map(api_disk_brief).collect();
    Json(json!({ "disks": items })).into_response()
}

/// Один диск: сведения, SMART-атрибуты и история занятости.
pub(crate) async fn api_v1_disk(State(_st): State<SharedState>, Path(id): Path<String>) -> Response {
    let disks = crate::disks::enumerate();
    let Some(d) = disks.iter().find(|d| d.id == id || d.code == id) else {
        return not_found("Диск не найден");
    };
    let smart = crate::smart::smart_for(&d.code);
    let brief = api_disk_brief(d);
    let mut v = brief.clone();
    if let Some(obj) = v.as_object_mut() {
        obj.insert("smart".into(), json!(smart.attrs));
    }
    Json(v).into_response()
}
// ── мониторы (DWM): ping, сопряжение, управление ──

/// Публичный опрос: монитор находит DW в сети и проверяет отпечаток ключа сервера.
pub(crate) async fn api_v1_ping(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let s = db::get_settings(&conn);
    if !s.apiEnabled {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (pub_hex, _) = crate::monauth::host_keypair(&conn);
    Json(json!({
        "app": "DiskWarden",
        "version": VERSION,
        "host": std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default(),
        "publicKey": pub_hex,
        "fingerprint": crate::monauth::fingerprint(&pub_hex),
        "apiEnabled": true,
    }))
    .into_response()
}

/// Запрос на сопряжение: монитор присылает своё имя и открытый ключ.
/// Подтверждение — отдельно пользователем (Настройки → Мониторы).
pub(crate) async fn api_v1_pair(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let pub_hex = body.get("publicKey").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() || name.len() > 64 {
        return err("укажите имя монитора (до 64 символов)", StatusCode::BAD_REQUEST);
    }
    if crate::monauth::from_hex(&pub_hex).map(|k| k.len()) != Some(32) {
        return err("publicKey должен быть 32 байта в hex", StatusCode::BAD_REQUEST);
    }
    // уже сопряжён — сразу положительный ответ
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let s = db::get_settings(&conn);
    if !s.apiEnabled {
        drop(conn);
        return StatusCode::NOT_FOUND.into_response();
    }
    let (host_pub, _) = crate::monauth::host_keypair(&conn);
    if crate::monauth::monitor_by_pub(&conn, &pub_hex).is_some() {
        return Json(json!({ "ok": true, "paired": true, "host": std::env::var("COMPUTERNAME").unwrap_or_default(),
            "publicKey": host_pub, "fingerprint": crate::monauth::fingerprint(&host_pub) })).into_response();
    }
    let id = st.pending.add(&name, &pub_hex);
    let fp = crate::monauth::fingerprint(&pub_hex);
    drop(conn);
    db::log_event(&st.db.0.lock().unwrap_or_else(|p| p.into_inner()), "system", "info",
        &format!("Запрос на сопряжение монитора «{name}» ({fp}) — требуется подтверждение в настройках"), None);
    #[cfg(feature = "gui")]
    if let Some(app) = &st.app {
        use tauri::Emitter;
        let _ = app.emit("dw-pair-request", json!({ "id": id, "name": name, "fingerprint": fp }));
    }
    Json(json!({ "ok": true, "paired": false, "requestId": id, "host": std::env::var("COMPUTERNAME").unwrap_or_default(),
        "publicKey": host_pub, "fingerprint": crate::monauth::fingerprint(&host_pub) })).into_response()
}

/// Список сопряжённых мониторов и ожидающих заявок.
pub(crate) async fn api_monitors(State(st): State<SharedState>, Extension(access): Extension<Access>) -> Response {
    if access != Access::Full {
        return err("только просмотр", StatusCode::FORBIDDEN);
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let (host_pub, _) = crate::monauth::host_keypair(&conn);
    let monitors: Vec<Value> = crate::monauth::list_monitors(&conn)
        .iter()
        .map(|m| json!({ "id": m.id, "name": m.name, "fingerprint": crate::monauth::fingerprint(&m.pub_key),
            "createdAt": m.created_at, "lastSeenAt": m.last_seen_at }))
        .collect();
    let pending: Vec<Value> = st
        .pending
        .list()
        .iter()
        .map(|(id, name, key, t)| json!({ "id": id, "name": name, "fingerprint": crate::monauth::fingerprint(key), "createdAt": t }))
        .collect();
    Json(json!({ "monitors": monitors, "pending": pending,
        "host": std::env::var("COMPUTERNAME").unwrap_or_default(),
        "publicKey": host_pub, "fingerprint": crate::monauth::fingerprint(&host_pub) })).into_response()
}

/// Подтвердить заявку на сопряжение.
pub(crate) async fn api_monitor_approve(State(st): State<SharedState>, Extension(access): Extension<Access>, Path(id): Path<String>) -> Response {
    if access != Access::Full {
        return err("только просмотр", StatusCode::FORBIDDEN);
    }
    let Some((name, pub_key)) = st.pending.take(&id) else {
        return not_found("Заявка не найдена или истекла");
    };
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let fp = crate::monauth::fingerprint(&pub_key);
    let _ = conn.execute(
        "INSERT OR REPLACE INTO MonitorKey(id,name,pubKey,approved,createdAt) VALUES(?1,?2,?3,1,?4)",
        rusqlite::params![db::new_id(), name, pub_key, db::now_ms()],
    );
    db::log_event(&conn, "system", "info", &format!("Монитор «{name}» ({fp}) сопряжён — доступ разрешён"), None);
    Json(json!({ "ok": true })).into_response()
}

/// Отозвать доступ монитора.
pub(crate) async fn api_monitor_delete(State(st): State<SharedState>, Extension(access): Extension<Access>, Path(id): Path<String>) -> Response {
    if access != Access::Full {
        return err("только просмотр", StatusCode::FORBIDDEN);
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let _ = conn.execute("DELETE FROM MonitorKey WHERE id=?1", [id]);
    Json(json!({ "ok": true })).into_response()
}

/// Последние события журнала: /api/v1/logs?limit=100
pub(crate) async fn api_v1_logs(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {    let limit: i64 = q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(100).clamp(1, 1000);
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let raw: Vec<(String, String, String, String, Option<String>, i64)> = conn
        .prepare("SELECT id,category,severity,message,details,createdAt FROM EventLog ORDER BY createdAt DESC LIMIT ?1")
        .and_then(|mut stmt| {
            let it = stmt.query_map(params![limit], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })?;
            it.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
        .unwrap_or_default();
    let rows: Vec<Value> = raw
        .into_iter()
        .map(|(id, category, severity, message, details, created_at)| {
            json!({ "id": id, "category": category, "severity": severity, "message": message, "details": details, "createdAt": created_at })
        })
        .collect();
    Json(json!({ "logs": rows })).into_response()
}
