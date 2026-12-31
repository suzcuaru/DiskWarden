// Доступ и вход: уровень доступа запроса, сеансы по паролю, ключ API,
// полный сброс данных.

use crate::db;
use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{json, Value};

use super::dto::settings_dto;
use super::{Access, err, SharedState};

fn session_token(headers: &HeaderMap) -> Option<String> {
    if let Some(v) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        return v.strip_prefix("Bearer ").map(|t| t.trim().to_string());
    }
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookies
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == crate::webaccess::SESSION_COOKIE)
        .map(|(_, v)| v.to_string())
}

pub(crate) fn is_authenticated(st: &SharedState, headers: &HeaderMap) -> bool {
    session_token(headers).is_some_and(|t| st.sessions.is_valid(&t))
}

/// Что доступно из сети без пароля: только чтение.
#[allow(dead_code)] // резерв: режим «только просмотр» из сети
pub(crate) fn is_public_read(method: &axum::http::Method, path: &str) -> bool {
    if method != axum::http::Method::GET {
        return false;
    }
    const EXACT: [&str; 16] = [
        "/api/state", "/api/settings", "/api/rules", "/api/archive-rules", "/api/index", "/api/logs",
        "/api/locales", "/api/access", "/api/index/search", "/api/junk/categories", "/api/update/status",
        // контент-индексация Ф1: чтение доступно и в режиме «только просмотр»
        "/api/index/sources", "/api/index/status", "/api/index/job", "/api/index/full-search", "/api/index/ocr-pack",
    ];
    let slashes = path.matches('/').count();
    EXACT.contains(&path)
        || (path.starts_with("/api/disks/") && slashes == 3 && !path.ends_with('/'))
        || (path.starts_with("/api/locales/") && slashes == 3 && !path.ends_with('/'))
}
pub(crate) async fn api_access(
    State(st): State<SharedState>,
    Extension(access): Extension<Access>,
    ConnectInfo(peer): ConnectInfo<crate::tls::PeerAddr>,
) -> Response {
    let s = settings_dto(&st, access == Access::Full);
    Json(json!({
        "access": if access == Access::Full { "full" } else { "readonly" },
        "local": peer.ip().is_loopback(),
        "lanUrls": s.lanUrls,
        "port": s.webPortActual,
        "lanAccess": s.lanAccess,
    }))
    .into_response()
}

/// Создать новый ключ API (старый перестаёт действовать).
pub(crate) async fn api_access_apikey(State(st): State<SharedState>, Extension(access): Extension<Access>) -> Response {
    if access != Access::Full {
        return err("только просмотр", StatusCode::FORBIDDEN);
    }
    let key = crate::webaccess::new_api_key();
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        db::set_setting(&conn, "apiKey", &key);
    }
    Json(json!({ "apiKey": key })).into_response()
}
/// Вход по логину и паролю: сеанс сохраняется в cookie.
/// После MAX_LOGIN_ATTEMPTS неудач IP блокируется на LOGIN_BLOCK_SECS (в памяти,
/// сбрасывается перезапуском приложения/службы).
pub(crate) async fn api_auth_login(
    State(st): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<crate::tls::PeerAddr>,
    body: Option<Json<Value>>,
) -> Response {
    let ip = peer.ip().to_string();
    if let crate::webaccess::LoginAttempt::Blocked(secs) = st.login.check(&ip) {
        return (StatusCode::TOO_MANY_REQUESTS, Json(json!({
            "error": "Слишком много попыток входа. Вход заблокирован",
            "retryAfterSec": secs,
        }))).into_response();
    }
    let Json(body) = body.unwrap_or(Json(json!({})));
    let login = body.get("login").and_then(|v| v.as_str()).unwrap_or("").trim();
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    let (stored_login, stored_hash) = {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        (
            db::get_setting(&conn, "webLogin")
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| crate::webaccess::DEFAULT_WEB_LOGIN.to_string()),
            db::get_setting(&conn, "webPasswordHash").unwrap_or_default(),
        )
    };
    if stored_hash.is_empty() {
        return err("Пароль не задан — задайте логин и пароль в настройках", StatusCode::FORBIDDEN);
    }
#[allow(deprecated)]
    let login_ok = ring::constant_time::verify_slices_are_equal(login.as_bytes(), stored_login.as_bytes()).is_ok();
    let pass_ok = crate::webaccess::verify_password(&stored_hash, password);
    if !(login_ok && pass_ok) {
        let (left, blocked) = st.login.fail(&ip);
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        if let Some(secs) = blocked {
            return (StatusCode::TOO_MANY_REQUESTS, Json(json!({
                "error": "Слишком много попыток входа. Вход заблокирован на 5 часов",
                "retryAfterSec": secs,
            }))).into_response();
        }
        return (StatusCode::UNAUTHORIZED, Json(json!({
            "error": "Неверный логин или пароль",
            "attemptsLeft": left,
        }))).into_response();
    }
    st.login.success(&ip);
    let token = crate::webaccess::random_hex(32);
    st.sessions.insert(token.clone());
    let cookie = format!(
        "{}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=2592000",
        crate::webaccess::SESSION_COOKIE
    );
    let mut resp = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = header::HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, v);
    }
    resp
}
/// Завершить сеанс.
pub(crate) async fn api_auth_logout(State(st): State<SharedState>, headers: HeaderMap) -> Response {
    if let Some(t) = session_token(&headers) {
        st.sessions.remove(&t);
    }
    let mut resp = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = header::HeaderValue::from_str(&format!(
        "{}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0",
        crate::webaccess::SESSION_COOKIE
    )) {
        resp.headers_mut().insert(header::SET_COOKIE, v);
    }
    resp
}
pub(crate) async fn api_admin_reset(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    for t in ["DiskHistory", "DiskIndex", "IndexedFile", "CleanupRule", "ArchiveRule", "EventLog", "AppSetting"] {
        let _ = conn.execute(&format!("DELETE FROM {t}"), []);
    }
    db::set_setting(&conn, "engineStartedAt", &db::now_ms().to_string());
    db::log_event(&conn, "system", "info", "Данные приложения сброшены — диски определяются заново с системы", None);
    Json(json!({ "ok": true })).into_response()
}
