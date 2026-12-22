//! DWM Server (этап 1): axum + SQLite, вход по логину/паролю, роли,
//! регистрация агентов, телеметрия, команды, WebSocket-канал, аудит, статика UI.

use axum::{
    extract::{
        ws::{Message, WebSocket},
        Path, Query, State, WebSocketUpgrade,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use dwm_core::{
    audit, ensure_admin, hash_password, new_token, now_ms, sha256_hex, verify_password, AuthUser,
    Role, AGENT_ONLINE_MS, SESSION_TTL_MS,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tower_http::services::{ServeDir, ServeFile};

type St = Arc<AppState>;

pub struct AppState {
    db: Mutex<Connection>,
}

type ApiResult<T> = Result<T, ApiError>;

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self { status, message: message.into() }
    }
    fn bad(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, msg)
    }
    fn unauthorized(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, msg)
    }
    fn forbidden(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, msg)
    }
    fn not_found(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, msg)
    }
    fn internal<E: std::fmt::Display>(e: E) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, format!("внутренняя ошибка: {e}"))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

// ─────────────────────────── авторизация ───────────────────────────

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn auth_user(st: &St, headers: &HeaderMap) -> ApiResult<AuthUser> {
    let token = bearer(headers).ok_or_else(|| ApiError::unauthorized("требуется вход"))?;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT u.id, u.username, u.role FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token = ?1 AND s.expires_at > ?2",
            params![token, now_ms()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(ApiError::internal)?;
    let (id, username, role) = row.ok_or_else(|| ApiError::unauthorized("сессия истекла"))?;
    let role = Role::parse(&role).ok_or_else(|| ApiError::internal("неизвестная роль"))?;
    Ok(AuthUser { id, username, role })
}

fn require(st: &St, headers: &HeaderMap, action: &str) -> ApiResult<AuthUser> {
    let u = auth_user(st, headers)?;
    if !u.role.can(action) {
        return Err(ApiError::forbidden("недостаточно прав"));
    }
    Ok(u)
}

async fn login(State(st): State<St>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let username = body.get("username").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let row: Option<(String, String, String, String, String)> = conn
        .query_row(
            "SELECT id, username, password_hash, salt, role FROM users WHERE username = ?1",
            params![username],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(ApiError::internal)?;
    let (id, username, hash, salt, role) = row.ok_or_else(|| ApiError::unauthorized("неверный логин или пароль"))?;
    if !verify_password(password, &salt, &hash) {
        return Err(ApiError::unauthorized("неверный логин или пароль"));
    }
    let token = new_token();
    let now = now_ms();
    conn.execute(
        "INSERT INTO sessions(token, user_id, created_at, expires_at) VALUES(?1,?2,?3,?4)",
        params![token, id, now, now + SESSION_TTL_MS],
    )
    .map_err(ApiError::internal)?;
    let _ = audit(&conn, Some(&id), &username, "login", "", "");
    let role = Role::parse(&role).unwrap_or(Role::Viewer);
    Ok(Json(json!({
        "token": token,
        "user": { "id": id, "username": username, "role": role }
    })))
}

async fn logout(State(st): State<St>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = auth_user(&st, &headers)?;
    if let Some(token) = bearer(&headers) {
        let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
        conn.execute("DELETE FROM sessions WHERE token = ?1", params![token])
            .map_err(ApiError::internal)?;
        let _ = audit(&conn, Some(&user.id), &user.username, "logout", "", "");
    }
    Ok(Json(json!({ "ok": true })))
}

async fn me(State(st): State<St>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let u = auth_user(&st, &headers)?;
    Ok(Json(json!({ "user": { "id": u.id, "username": u.username, "role": u.role } })))
}

// ─────────────────────────── пользователи ───────────────────────────

async fn list_users(State(st): State<St>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _ = require(&st, &headers, "manage_users_admin")?;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let mut stmt = conn
        .prepare("SELECT id, username, role, created_at FROM users ORDER BY created_at")
        .map_err(ApiError::internal)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "username": r.get::<_, String>(1)?,
                "role": r.get::<_, String>(2)?,
                "createdAt": r.get::<_, i64>(3)?,
            }))
        })
        .map_err(ApiError::internal)?;
    let out: Vec<Value> = rows.flatten().collect();
    Ok(Json(json!({ "users": out })))
}

async fn create_user(State(st): State<St>, headers: HeaderMap, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let actor = require(&st, &headers, "manage_users_admin")?;
    let username = body.get("username").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    let role_s = body.get("role").and_then(Value::as_str).unwrap_or("viewer");
    if username.len() < 2 {
        return Err(ApiError::bad("логин слишком короткий"));
    }
    if password.len() < 6 {
        return Err(ApiError::bad("пароль должен быть не менее 6 символов"));
    }
    let role = Role::parse(role_s).ok_or_else(|| ApiError::bad("неизвестная роль"))?;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let id = uuid::Uuid::new_v4().to_string();
    let salt = new_token()[..16].to_string();
    let hash = hash_password(password, &salt);
    conn.execute(
        "INSERT INTO users(id, username, password_hash, salt, role, created_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![id, username, hash, salt, role.as_str(), now_ms()],
    )
    .map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            ApiError::bad("пользователь с таким логином уже существует")
        } else {
            ApiError::internal(e)
        }
    })?;
    let _ = audit(&conn, Some(&actor.id), &actor.username, "user_create", &username, role.as_str());
    Ok(Json(json!({ "id": id, "username": username, "role": role })))
}

// ─────────────────────────── коды подключения ───────────────────────────

async fn create_enroll_token(State(st): State<St>, headers: HeaderMap, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let actor = require(&st, &headers, "enroll")?;
    if actor.role == Role::Viewer {
        return Err(ApiError::forbidden("недостаточно прав"));
    }
    let group = body.get("group").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let note = body.get("note").and_then(Value::as_str).unwrap_or("").to_string();
    let ttl_hours = body.get("ttlHours").and_then(Value::as_i64).unwrap_or(24).clamp(1, 24 * 90);
    let token = new_token();
    let now = now_ms();
    let expires = now + ttl_hours * 3600 * 1000;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    conn.execute(
        "INSERT INTO enroll_tokens(token, group_name, note, created_at, expires_at, created_by) VALUES(?1,?2,?3,?4,?5,?6)",
        params![token, group, note, now, expires, actor.id],
    )
    .map_err(ApiError::internal)?;
    let _ = audit(&conn, Some(&actor.id), &actor.username, "enroll_token_create", &token[..8], &format!("группа: {group}"));
    Ok(Json(json!({ "token": token, "group": group, "expiresAt": expires })))
}

async fn list_enroll_tokens(State(st): State<St>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _ = require(&st, &headers, "enroll")?;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let mut stmt = conn
        .prepare("SELECT token, group_name, note, created_at, expires_at, used_at, used_by FROM enroll_tokens ORDER BY created_at DESC LIMIT 100")
        .map_err(ApiError::internal)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "token": r.get::<_, String>(0)?,
                "group": r.get::<_, String>(1)?,
                "note": r.get::<_, String>(2)?,
                "createdAt": r.get::<_, i64>(3)?,
                "expiresAt": r.get::<_, i64>(4)?,
                "usedAt": r.get::<_, Option<i64>>(5)?,
                "usedBy": r.get::<_, Option<String>>(6)?,
            }))
        })
        .map_err(ApiError::internal)?;
    let out: Vec<Value> = rows.flatten().collect();
    Ok(Json(json!({ "tokens": out })))
}

// ─────────────────────────── агенты: регистрация/телеметрия ───────────────────────────

fn agent_key_ok(conn: &Connection, agent_id: &str, key: Option<&str>) -> Result<(), String> {
    let row: Option<String> = conn
        .query_row("SELECT secret_hash FROM agents WHERE id = ?1", params![agent_id], |r| r.get::<_, String>(0))
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(hash) = row {
        // v1-совместимость: старый DiskWarden шлёт agentId без ключа
        if !hash.is_empty() {
            if let Some(k) = key {
                if sha256_hex(k.as_bytes()) != hash {
                    return Err("неверный ключ агента".into());
                }
            }
        }
    }
    Ok(())
}

fn take_commands(conn: &Connection, agent_id: &str) -> Result<Vec<Value>, String> {
    let mut stmt = conn
        .prepare("SELECT id, method, path, body FROM commands WHERE agent_id = ?1 AND status = 'queued' ORDER BY id LIMIT 20")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![agent_id], |r| {
            let body_s: String = r.get(3)?;
            let body: Value = serde_json::from_str(&body_s).unwrap_or(Value::Null);
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "method": r.get::<_, String>(1)?,
                "path": r.get::<_, String>(2)?,
                "body": body,
            }))
        })
        .map_err(|e| e.to_string())?;
    let cmds: Vec<Value> = rows.flatten().collect();
    if !cmds.is_empty() {
        let now = now_ms();
        for c in &cmds {
            if let Some(id) = c.get("id").and_then(Value::as_i64) {
                let _ = conn.execute(
                    "UPDATE commands SET status = 'sent', sent_at = ?1 WHERE id = ?2",
                    params![now, id],
                );
            }
        }
    }
    Ok(cmds)
}

fn store_telemetry(conn: &Connection, payload: &Value, key: Option<&str>) -> Result<Value, ApiError> {
    let agent_id = payload
        .get("agentId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad("не указан agentId"))?
        .to_string();
    agent_key_ok(conn, &agent_id, key).map_err(|e| ApiError::unauthorized(e))?;
    let host = payload.get("host").and_then(Value::as_str).unwrap_or("").to_string();
    let version = payload.get("version").and_then(Value::as_str).unwrap_or("").to_string();
    let os = payload.get("os").and_then(Value::as_str).unwrap_or("").to_string();
    let ip = payload
        .get("ip")
        .and_then(Value::as_str)
        .or_else(|| payload.get("remoteIp").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let now = now_ms();
    let telemetry = serde_json::to_string(payload).map_err(ApiError::internal)?;
    let exists: Option<String> = conn
        .query_row("SELECT id FROM agents WHERE id = ?1", params![agent_id], |r| r.get(0))
        .optional()
        .map_err(ApiError::internal)?;
    if exists.is_some() {
        conn.execute(
            "UPDATE agents SET host = CASE WHEN ?2 != '' THEN ?2 ELSE host END,
                version = CASE WHEN ?3 != '' THEN ?3 ELSE version END,
                os = CASE WHEN ?4 != '' THEN ?4 ELSE os END,
                ip = CASE WHEN ?5 != '' THEN ?5 ELSE ip END,
                last_seen = ?6, telemetry = ?7 WHERE id = ?1",
            params![agent_id, host, version, os, ip, now, telemetry],
        )
        .map_err(ApiError::internal)?;
    } else {
        // Совместимый слой v1: агент старого DiskWarden приходит без регистрации
        conn.execute(
            "INSERT INTO agents(id, host, version, os, ip, group_name, secret_hash, approved, created_at, last_seen, telemetry)
             VALUES(?1,?2,?3,?4,?5,'Не назначено','',1,?6,?6,?7)",
            params![agent_id, host, version, os, ip, now, telemetry],
        )
        .map_err(ApiError::internal)?;
    }
    let cmds = take_commands(conn, &agent_id).map_err(ApiError::internal)?;
    Ok(json!({ "ok": true, "commands": cmds }))
}

async fn agent_telemetry(State(st): State<St>, headers: HeaderMap, Json(payload): Json<Value>) -> ApiResult<Json<Value>> {
    let key = headers.get("x-diskwarden-key").and_then(|v| v.to_str().ok());
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let out = store_telemetry(&conn, &payload, key)?;
    Ok(Json(out))
}

fn store_results(conn: &Connection, payload: &Value) -> Result<(), ApiError> {
    let agent_id = payload.get("agentId").and_then(Value::as_str).unwrap_or("");
    let results = payload.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    let now = now_ms();
    for r in results {
        let id = r
            .get("id")
            .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
        let Some(id) = id else { continue };
        let status = r.get("status").and_then(Value::as_i64);
        let body = r.get("body").cloned().unwrap_or(Value::Null);
        let body_s = serde_json::to_string(&body).unwrap_or_default();
        conn.execute(
            "UPDATE commands SET status = 'done', result_status = ?1, result_body = ?2, done_at = ?3
             WHERE id = ?4 AND (?5 = '' OR agent_id = ?5)",
            params![status, body_s, now, id, agent_id],
        )
        .map_err(ApiError::internal)?;
    }
    Ok(())
}

async fn agent_results(State(st): State<St>, Json(payload): Json<Value>) -> ApiResult<Json<Value>> {
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    store_results(&conn, &payload)?;
    Ok(Json(json!({ "ok": true })))
}

async fn agent_register(State(st): State<St>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let code = body.get("code").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let host = body.get("host").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let version = body.get("version").and_then(Value::as_str).unwrap_or("").to_string();
    let os = body.get("os").and_then(Value::as_str).unwrap_or("").to_string();
    let group_override = body.get("group").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if code.is_empty() {
        return Err(ApiError::bad("не указан код подключения"));
    }
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let now = now_ms();
    let row: Option<(String, i64, Option<i64>)> = conn
        .query_row(
            "SELECT group_name, expires_at, used_at FROM enroll_tokens WHERE token = ?1",
            params![code],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(ApiError::internal)?;
    let Some((token_group, expires_at, used_at)) = row else {
        return Err(ApiError::unauthorized("код подключения не найден"));
    };
    if used_at.is_some() {
        return Err(ApiError::unauthorized("код подключения уже использован"));
    }
    if expires_at < now {
        return Err(ApiError::unauthorized("срок действия кода истёк"));
    }
    let group = if token_group.is_empty() { group_override } else { token_group };
    let agent_id = uuid::Uuid::new_v4().to_string();
    let secret = new_token();
    let secret_hash = sha256_hex(secret.as_bytes());
    conn.execute(
        "INSERT INTO agents(id, host, version, os, group_name, secret_hash, approved, created_at, last_seen, telemetry)
         VALUES(?1,?2,?3,?4,?5,?6,1,?7,0,'{}')",
        params![agent_id, host, version, os, group, secret_hash, now],
    )
    .map_err(ApiError::internal)?;
    conn.execute(
        "UPDATE enroll_tokens SET used_at = ?1, used_by = ?2 WHERE token = ?3",
        params![now, agent_id, code],
    )
    .map_err(ApiError::internal)?;
    let _ = audit(&conn, None, "agent", "agent_register", &agent_id, &format!("host={host}"));
    Ok(Json(json!({ "agentId": agent_id, "secret": secret, "group": group })))
}

// ─────────────────────────── агенты: чтение и команды ───────────────────────────

fn disks_from_telemetry(t: &Value) -> Vec<Value> {
    let d = t.get("disks").cloned().unwrap_or(Value::Null);
    if let Some(arr) = d.as_array() {
        return arr.clone();
    }
    if let Some(arr) = d.get("disks").and_then(Value::as_array) {
        return arr.clone();
    }
    if let Some(arr) = t.get("overview").and_then(|o| o.get("disks")).and_then(Value::as_array) {
        return arr.clone();
    }
    Vec::new()
}

fn disk_stats(disks: &[Value]) -> (i64, i64, i64, i64, i64) {
    let mut good = 0i64;
    let mut warn = 0i64;
    let mut crit = 0i64;
    let mut free = 0i64;
    let mut total = 0i64;
    for d in disks {
        let h = d.get("health").and_then(Value::as_str).unwrap_or("unknown");
        match h {
            "good" | "ok" | "healthy" => good += 1,
            "warning" | "warn" | "attention" => warn += 1,
            "critical" | "bad" => crit += 1,
            _ => {}
        }
        free += d.get("freeBytes").and_then(Value::as_i64).unwrap_or(0);
        total += d.get("totalBytes").and_then(Value::as_i64).unwrap_or(0);
    }
    (good, warn, crit, free, total)
}

async fn list_agents(State(st): State<St>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _ = require(&st, &headers, "view")?;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let now = now_ms();
    let mut stmt = conn
        .prepare("SELECT id, host, version, os, ip, group_name, approved, created_at, last_seen, telemetry FROM agents ORDER BY last_seen DESC, host")
        .map_err(ApiError::internal)?;
    let rows = stmt
        .query_map([], |r| {
            let telemetry_s: String = r.get(9)?;
            let telemetry: Value = serde_json::from_str(&telemetry_s).unwrap_or(json!({}));
            let disks = disks_from_telemetry(&telemetry);
            let (good, warn, crit, free, total) = disk_stats(&disks);
            let last_seen: i64 = r.get(8)?;
            let online = last_seen > 0 && now - last_seen < AGENT_ONLINE_MS;
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "host": r.get::<_, String>(1)?,
                "version": r.get::<_, String>(2)?,
                "os": r.get::<_, String>(3)?,
                "ip": r.get::<_, String>(4)?,
                "group": r.get::<_, String>(5)?,
                "approved": r.get::<_, i64>(6)? != 0,
                "createdAt": r.get::<_, i64>(7)?,
                "lastSeen": last_seen,
                "online": online,
                "disksTotal": disks.len(),
                "disksGood": good,
                "disksWarning": warn,
                "disksCritical": crit,
                "freeBytes": free,
                "totalBytes": total,
            }))
        })
        .map_err(ApiError::internal)?;
    let mut agents = Vec::new();
    for row in rows {
        agents.push(row.map_err(ApiError::internal)?);
    }
    Ok(Json(json!({ "agents": agents })))
}

async fn get_agent(State(st): State<St>, headers: HeaderMap, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let _ = require(&st, &headers, "view")?;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let now = now_ms();
    let row: Option<(String, String, String, String, String, String, i64, i64, i64, String)> = conn
        .query_row(
            "SELECT id, host, version, os, ip, group_name, approved, created_at, last_seen, telemetry FROM agents WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
        )
        .optional()
        .map_err(ApiError::internal)?;
    let Some((id, host, version, os, ip, group, approved, created_at, last_seen, telemetry_s)) = row else {
        return Err(ApiError::not_found("агент не найден"));
    };
    let telemetry: Value = serde_json::from_str(&telemetry_s).unwrap_or(json!({}));
    let disks = disks_from_telemetry(&telemetry);
    let (good, warn, crit, free, total) = disk_stats(&disks);
    let mut stmt = conn
        .prepare("SELECT id, method, path, body, status, result_status, result_body, created_at, created_by, sent_at, done_at FROM commands WHERE agent_id = ?1 ORDER BY id DESC LIMIT 50")
        .map_err(ApiError::internal)?;
    let cmds: Vec<Value> = stmt
        .query_map(params![id], |r| {
            let body_s: String = r.get(3)?;
            let res_s: Option<String> = r.get(6)?;
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "method": r.get::<_, String>(1)?,
                "path": r.get::<_, String>(2)?,
                "body": serde_json::from_str::<Value>(&body_s).unwrap_or(Value::Null),
                "status": r.get::<_, String>(4)?,
                "resultStatus": r.get::<_, Option<i64>>(5)?,
                "resultBody": res_s.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
                "createdAt": r.get::<_, i64>(7)?,
                "createdBy": r.get::<_, String>(8)?,
                "sentAt": r.get::<_, Option<i64>>(9)?,
                "doneAt": r.get::<_, Option<i64>>(10)?,
            }))
        })
        .map_err(ApiError::internal)?
        .flatten()
        .collect();
    Ok(Json(json!({
        "agent": {
            "id": id, "host": host, "version": version, "os": os, "ip": ip, "group": group,
            "approved": approved != 0, "createdAt": created_at, "lastSeen": last_seen,
            "online": last_seen > 0 && now - last_seen < AGENT_ONLINE_MS,
            "disksTotal": disks.len(), "disksGood": good, "disksWarning": warn, "disksCritical": crit,
            "freeBytes": free, "totalBytes": total,
        },
        "disks": disks,
        "telemetry": telemetry,
        "commands": cmds,
    })))
}

async fn create_command(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult<Json<Value>> {
    let actor = require(&st, &headers, "command")?;
    if actor.role == Role::Viewer {
        return Err(ApiError::forbidden("наблюдатель не может отправлять команды"));
    }
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let path = body.get("path").and_then(Value::as_str).unwrap_or("").to_string();
    let cmd_body = body.get("body").cloned().unwrap_or(json!({}));
    let allowed = matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "PATCH");
    if !allowed || !path.starts_with("/api/") {
        return Err(ApiError::bad("недопустимая команда: разрешены GET/POST/PUT/DELETE/PATCH и путь /api/..."));
    }
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let exists: Option<String> = conn
        .query_row("SELECT id FROM agents WHERE id = ?1", params![id], |r| r.get(0))
        .optional()
        .map_err(ApiError::internal)?;
    if exists.is_none() {
        return Err(ApiError::not_found("агент не найден"));
    }
    let body_s = serde_json::to_string(&cmd_body).unwrap_or_else(|_| "{}".into());
    conn.execute(
        "INSERT INTO commands(agent_id, method, path, body, status, created_at, created_by) VALUES(?1,?2,?3,?4,'queued',?5,?6)",
        params![id, method, path, body_s, now_ms(), actor.username],
    )
    .map_err(ApiError::internal)?;
    let cid = conn.last_insert_rowid();
    let _ = audit(
        &conn,
        Some(&actor.id),
        &actor.username,
        "command",
        &id,
        &format!("{method} {path}"),
    );
    Ok(Json(json!({ "id": cid, "status": "queued" })))
}

async fn list_commands(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let _ = require(&st, &headers, "view")?;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let mut stmt = conn
        .prepare("SELECT id, method, path, status, result_status, created_at, sent_at, done_at FROM commands WHERE agent_id = ?1 ORDER BY id DESC LIMIT 100")
        .map_err(ApiError::internal)?;
    let out: Vec<Value> = stmt
        .query_map(params![id], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "method": r.get::<_, String>(1)?,
                "path": r.get::<_, String>(2)?,
                "status": r.get::<_, String>(3)?,
                "resultStatus": r.get::<_, Option<i64>>(4)?,
                "createdAt": r.get::<_, i64>(5)?,
                "sentAt": r.get::<_, Option<i64>>(6)?,
                "doneAt": r.get::<_, Option<i64>>(7)?,
            }))
        })
        .map_err(ApiError::internal)?
        .flatten()
        .collect();
    Ok(Json(json!({ "commands": out })))
}

// ─────────────────────────── обзор и аудит ───────────────────────────

async fn overview(State(st): State<St>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _ = require(&st, &headers, "view")?;
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let now = now_ms();
    let mut stmt = conn
        .prepare("SELECT id, host, last_seen, telemetry FROM agents")
        .map_err(ApiError::internal)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?))
        })
        .map_err(ApiError::internal)?;
    let mut total = 0i64;
    let mut online = 0i64;
    let mut good = 0i64;
    let mut warn = 0i64;
    let mut crit = 0i64;
    let mut disks_total = 0i64;
    let mut free = 0i64;
    let mut total_bytes = 0i64;
    let mut attention: Vec<Value> = Vec::new();
    for row in rows {
        let (id, host, last_seen, telemetry_s) = row.map_err(ApiError::internal)?;
        total += 1;
        if last_seen > 0 && now - last_seen < AGENT_ONLINE_MS {
            online += 1;
        }
        let t: Value = serde_json::from_str(&telemetry_s).unwrap_or(json!({}));
        let disks = disks_from_telemetry(&t);
        disks_total += disks.len() as i64;
        let (g, w, c, f, tot) = disk_stats(&disks);
        good += g;
        warn += w;
        crit += c;
        free += f;
        total_bytes += tot;
        for d in &disks {
            let h = d.get("health").and_then(Value::as_str).unwrap_or("unknown");
            if h == "warning" || h == "critical" || h == "warn" || h == "bad" {
                attention.push(json!({
                    "agentId": id,
                    "host": host,
                    "disk": d.get("code").or_else(|| d.get("name")).and_then(Value::as_str).unwrap_or(""),
                    "health": h,
                    "reason": d.get("healthCause").and_then(Value::as_str).unwrap_or(""),
                }));
            }
        }
    }
    let mut estmt = conn
        .prepare("SELECT at, username, action, target, details FROM audit_log ORDER BY id DESC LIMIT 12")
        .map_err(ApiError::internal)?;
    let events: Vec<Value> = estmt
        .query_map([], |r| {
            Ok(json!({
                "at": r.get::<_, i64>(0)?,
                "username": r.get::<_, String>(1)?,
                "action": r.get::<_, String>(2)?,
                "target": r.get::<_, String>(3)?,
                "details": r.get::<_, String>(4)?,
            }))
        })
        .map_err(ApiError::internal)?
        .flatten()
        .collect();
    let pending_cmds: i64 = conn
        .query_row("SELECT COUNT(*) FROM commands WHERE status IN ('queued','sent')", [], |r| r.get(0))
        .unwrap_or(0);
    Ok(Json(json!({
        "now": now,
        "agentsTotal": total,
        "agentsOnline": online,
        "disksTotal": disks_total,
        "disksGood": good,
        "disksWarning": warn,
        "disksCritical": crit,
        "freeBytes": free,
        "totalBytes": total_bytes,
        "pendingCommands": pending_cmds,
        "attention": attention,
        "events": events,
    })))
}

async fn list_audit(State(st): State<St>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let _ = require(&st, &headers, "view")?;
    let limit = q.get("limit").and_then(|s| s.parse::<i64>().ok()).unwrap_or(100).clamp(1, 500);
    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
    let mut stmt = conn
        .prepare("SELECT id, at, COALESCE(user_id,''), username, action, target, details FROM audit_log ORDER BY id DESC LIMIT ?1")
        .map_err(ApiError::internal)?;
    let rows: Vec<Value> = stmt
        .query_map(params![limit], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "at": r.get::<_, i64>(1)?,
                "userId": r.get::<_, String>(2)?,
                "username": r.get::<_, String>(3)?,
                "action": r.get::<_, String>(4)?,
                "target": r.get::<_, String>(5)?,
                "details": r.get::<_, String>(6)?,
            }))
        })
        .map_err(ApiError::internal)?
        .flatten()
        .collect();
    Ok(Json(json!({ "events": rows })))
}

// ─────────────────────────── WebSocket-канал агента ───────────────────────────

async fn agent_ws(
    ws: WebSocketUpgrade,
    State(st): State<St>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let agent_id = q
        .get("agentId")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad("не указан agentId"))?;
    let key = q.get("key").cloned();
    {
        let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
        agent_key_ok(&conn, &agent_id, key.as_deref()).map_err(ApiError::unauthorized)?;
        let exists: Option<String> = conn
            .query_row("SELECT id FROM agents WHERE id = ?1", params![agent_id], |r| r.get(0))
            .optional()
            .map_err(ApiError::internal)?;
        if exists.is_none() {
            let now = now_ms();
            conn.execute(
                "INSERT INTO agents(id, group_name, approved, created_at, last_seen, telemetry) VALUES(?1,'Не назначено',1,?2,?2,'{}')",
                params![agent_id, now],
            )
            .map_err(ApiError::internal)?;
        }
    }
    Ok(ws.on_upgrade(move |socket| ws_loop(socket, st, agent_id)))
}

async fn ws_loop(mut socket: WebSocket, st: St, agent_id: String) {
    let mut ticker = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            msg = socket.recv() => {
                let Some(Ok(msg)) = msg else { break };
                match msg {
                    Message::Text(txt) => {
                        // Замок БД отпускается до await: иначе future ws_loop не Send.
                        let reply: Option<String> = {
                            match serde_json::from_str::<Value>(&txt) {
                                Err(_) => Some(json!({"type":"error","error":"невалидный JSON"}).to_string()),
                                Ok(v) => {
                                    let kind = v.get("type").and_then(Value::as_str).unwrap_or("telemetry");
                                    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
                                    match kind {
                                        "results" => {
                                            let payload = json!({"agentId": agent_id, "results": v.get("results").cloned().unwrap_or(json!([]))});
                                            let _ = store_results(&conn, &payload);
                                            None
                                        }
                                        "ping" => {
                                            let _ = conn.execute("UPDATE agents SET last_seen = ?1 WHERE id = ?2", params![now_ms(), agent_id]);
                                            None
                                        }
                                        _ => {
                                            let mut payload = v.clone();
                                            if payload.get("agentId").is_none() {
                                                if let Value::Object(ref mut m) = payload {
                                                    m.insert("agentId".into(), Value::String(agent_id.clone()));
                                                }
                                            }
                                            let key = v.get("key").and_then(Value::as_str);
                                            match store_telemetry(&conn, &payload, key) {
                                                Ok(out) => {
                                                    let cmds = out.get("commands").cloned().unwrap_or(json!([]));
                                                    Some(json!({"type":"commands","commands":cmds}).to_string())
                                                }
                                                Err(e) => Some(json!({"type":"error","error":e.message}).to_string()),
                                            }
                                        }
                                    }
                                }
                            }
                        };
                        if let Some(r) = reply {
                            let _ = socket.send(Message::Text(r.into())).await;
                        }
                    }
                    Message::Ping(p) => { let _ = socket.send(Message::Pong(p)).await; }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            _ = ticker.tick() => {
                let payload: Option<String> = {
                    let conn = st.db.lock().unwrap_or_else(|p| p.into_inner());
                    let _ = conn.execute("UPDATE agents SET last_seen = ?1 WHERE id = ?2", params![now_ms(), agent_id]);
                    let cmds = take_commands(&conn, &agent_id).unwrap_or_default();
                    if cmds.is_empty() {
                        None
                    } else {
                        Some(json!({"type":"commands","commands":cmds}).to_string())
                    }
                };
                if let Some(payload) = payload {
                    let _ = socket.send(Message::Text(payload.into())).await;
                }
            }
        }
    }
}

// ─────────────────────────── сборка приложения ───────────────────────────

fn api_router() -> Router<St> {
    Router::new()
        .route("/health", get(|| async { Json(json!({"ok": true, "name": "DWM", "stage": 1})) }))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(me))
        .route("/users", get(list_users).post(create_user))
        .route("/enroll-tokens", get(list_enroll_tokens).post(create_enroll_token))
        .route("/overview", get(overview))
        .route("/audit", get(list_audit))
        .route("/agents", get(list_agents))
        .route("/agents/{id}", get(get_agent))
        .route("/agents/{id}/commands", get(list_commands).post(create_command))
        .route("/agent/register", post(agent_register))
        .route("/agent/telemetry", post(agent_telemetry))
        .route("/agent/results", post(agent_results))
        .route("/agent/ws", get(agent_ws))
}

pub fn build_app(st: St, web_dir: &std::path::Path) -> Router {
    let index = web_dir.join("index.html");
    let static_svc = ServeDir::new(web_dir).fallback(ServeFile::new(index));
    Router::new()
        .nest("/api", api_router())
        .fallback_service(static_svc)
        .with_state(st)
}

fn main() {
    let bind = std::env::var("DWM_BIND").unwrap_or_else(|_| "127.0.0.1:9440".into());
    let data_path = std::env::var("DWM_DATA").unwrap_or_else(|_| "dwm-data/dwm.db".into());
    let admin_password = std::env::var("DWM_ADMIN_PASSWORD").unwrap_or_else(|_| "admin".into());
    let web_dir = std::env::var("DWM_WEB").unwrap_or_else(|_| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ui/out")
            .to_string_lossy()
            .into_owned()
    });

    if let Some(parent) = std::path::Path::new(&data_path).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let conn = Connection::open(&data_path).expect("не удалось открыть базу DWM");
    dwm_core::init_schema(&conn).expect("не удалось создать схему DWM");
    let created = ensure_admin(&conn, &admin_password).expect("не удалось создать администратора");
    let st = Arc::new(AppState { db: Mutex::new(conn) });
    let app = build_app(st, std::path::Path::new(&web_dir));

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(&bind).await.expect("не удалось занять адрес");
        let addr: SocketAddr = listener.local_addr().unwrap();
        println!("DWM Server запущен: http://{addr}");
        println!("База: {data_path}");
        println!("Веб-интерфейс: {web_dir}");
        if created {
            println!("Создан администратор: admin / {admin_password} (смените пароль!)");
        }
        axum::serve(listener, app).await.expect("ошибка сервера");
    });
}
