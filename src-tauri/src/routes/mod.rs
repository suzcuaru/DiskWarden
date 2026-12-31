// Все HTTP-роуты — контракт 1:1 с прежним Next.js API (src/app/api/**),
// но данные реальные: диски перечисляются с системы, операции выполняются.
//
// Разбивка по доменам: dto (мапперы БД/дисков в DTO), auth (доступ, вход),
// disks (состояние и карточки дисков), cleanup (мусор и правила очистки),
// archive (архивация и дубликаты), index (индексация), space (анализ места),
// logs (журнал), mon (внешний API v1 + мониторы DWM), system (настройки,
// локали, окно, утилиты). Все маршруты перечислены в router() ниже.

mod archive;
mod auth;
mod cleanup;
mod disks;
pub(crate) mod dto;
mod index;
mod logs;
mod mon;
mod maint;
mod notifications;
mod pack;
pub mod space;
mod space_queue;
mod system;

use archive::{api_archive_delete, api_archive_engine, api_archive_get, api_archive_post, api_archive_preview, api_archive_put, api_archive_run, api_archive_source_preview, api_archive_versions, api_archive_versions_restore, api_dup_delete, api_dup_ignore, api_dup_ignored, api_dup_scan, api_dup_unignore};
use pack::{api_pack_component, api_pack_install_upload, api_pack_install, api_pack_install_status, api_pack_status};
use auth::{api_access, api_access_apikey, api_admin_reset, api_auth_login, api_auth_logout, is_authenticated};
use cleanup::{api_cleanup_progress, api_cleanup_quick, api_cleanup_run, api_cleanup_scan, api_junk_categories, api_rule_delete, api_rule_put, api_rule_run, api_rules_get, api_rules_post};
use disks::{api_disk_activity, api_disk_analytics, api_disk_details, api_disk_remembered_delete, api_disk_temps, api_state};
use dto::settings_dto;
pub use dto::settings_dto as settings_dto_pub;

pub(crate) use dto::db_size_bytes;
use index::{api_index_get, api_index_put, api_index_reveal, api_index_scan, api_index_search};
use index::{
    api_idx_file_content, api_idx_full_search, api_idx_job, api_idx_ocr_pack, api_idx_ocr_pack_device, api_idx_ocr_pack_install, api_idx_ocr_pack_load, api_idx_ocr_pack_remove,
    api_idx_rescan, api_idx_sources_delete, api_idx_sources_get, api_idx_sources_patch, api_idx_sources_post,
    api_idx_status, api_idx_stop,
};
use logs::{api_logs_daily, api_logs_delete, api_logs_export, api_logs_get};
use maint::{api_maintenance_backup, api_maintenance_backup_delete, api_maintenance_backup_restore, api_maintenance_compact, api_maintenance_get, api_maintenance_summarize};
use mon::{api_monitor_approve, api_monitor_delete, api_monitors, api_v1_disk, api_v1_disks, api_v1_logs, api_v1_overview, api_v1_pair, api_v1_ping};
use space::{api_space_browse, api_space_cancel, api_space_compress, api_space_exts, api_space_exts_dir, api_space_list, api_space_move, api_space_open, api_space_progress, api_space_result, api_space_scan};
use space_queue::{api_space_delete, api_space_delete_cancel, api_space_delete_state};
use system::{api_app_exit, api_service_restart, api_service_status, api_app_open, api_app_window, api_locales, api_locale_dict, api_net_linked, api_net_linked_set, api_open_url, api_pick_folder, api_pick_file, api_root, api_settings_get, api_settings_put, api_settings_export, api_tray_hide, api_update_check, api_update_install, api_update_status, api_net_creds_get, api_net_creds_set, api_net_creds_del};

use crate::db::Db;
use axum::extract::{ConnectInfo, State};
use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Дескриптор GUI-приложения. В сборке без интерфейса — заглушка `()`:
/// сервер работает, все оконные API отвечают «приложение недоступно».
#[cfg(feature = "gui")]
pub type GuiApp = tauri::AppHandle;
#[cfg(not(feature = "gui"))]
pub type GuiApp = ();

pub struct AppState {
    pub db: Db,
    pub ui_dir: PathBuf,
    pub started_at: i64,
    /// дескриптор приложения (окна, выход); None — headless/тесты
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub app: Option<GuiApp>,
    /// сеансы полного доступа из сети
    pub sessions: crate::webaccess::Sessions,
    /// защита входа от подбора (блокировка на 5 часов, в памяти)
    pub login: crate::webaccess::LoginGuard,
    /// заявки мониторов на сопряжение (ожидание подтверждения пользователем)
    pub pending: crate::monauth::PendingPairs,
    /// использованные nonce подписанных запросов (анти-replay)
    pub nonces: crate::monauth::NonceCache,
    /// фактический порт веб-сервера
    pub port: std::sync::Arc<std::sync::atomic::AtomicU16>,
}

/// Версия приложения — из файла VERSION в корне репозитория (см. build.rs).
pub const VERSION: &str = env!("DW_VERSION");

/// Уровень доступа запроса: полный или только просмотр (сеть без пароля).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Full,
    #[allow(dead_code)] // зарезервировано: «только просмотр» из сети
    ReadOnly,
}
fn with_cors(mut resp: Response) -> Response {
    let h = resp.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, header::HeaderValue::from_static("*"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        header::HeaderValue::from_static("Content-Type, X-DiskWarden-Key, Authorization, X-DW-Monitor-Id, X-DW-Timestamp, X-DW-Nonce, X-DW-Signature"),
    );
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, header::HeaderValue::from_static("GET, POST, OPTIONS"));
    resp
}

/// Проверка доступа ко всем запросам:
///  - /api/v1/* — только с верным ключом и включённым режимом API;
///  - с этого компьютера — полный доступ;
///  - из сети после входа по паролю — полный доступ;
///  - из сети без пароля — только чтение.
pub async fn gate(
    State(st): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<crate::tls::PeerAddr>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();

    if path == "/api/v1" || path.starts_with("/api/v1/") {
        if method == axum::http::Method::OPTIONS {
            return with_cors(StatusCode::NO_CONTENT.into_response());
        }
        // публичные: опрос сервера монитором и запрос на сопряжение
        if path == "/api/v1/ping" || path == "/api/v1/pair" {
            return with_cors(next.run(req).await);
        }
        // подписанный запрос монитора: буферизуем тело для проверки подписи
        if req.headers().contains_key("x-dw-monitor-id") {
            let (parts, body) = req.into_parts();
            let bytes = match axum::body::to_bytes(body, 64 * 1024 * 1024).await {
                Ok(b) => b,
                Err(_) => {
                    return with_cors((StatusCode::BAD_REQUEST, Json(json!({ "error": "не удалось прочитать тело запроса" }))).into_response());
                }
            };
            let path_q = parts
                .uri
                .path_and_query()
                .map(|pq| pq.as_str().to_string())
                .unwrap_or_else(|| parts.uri.path().to_string());
            let outcome = {
                let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
                crate::monauth::verify_request(&conn, &st.nonces, parts.method.as_str(), &path_q, &parts.headers, &bytes)
            };
            match outcome {
                crate::monauth::MonAuth::Ok(_) => {
                    let req = axum::extract::Request::from_parts(parts, axum::body::Body::from(bytes));
                    return with_cors(next.run(req).await);
                }
                crate::monauth::MonAuth::Bad(msg) => {
                    return with_cors((StatusCode::FORBIDDEN, Json(json!({ "error": msg }))).into_response());
                }
            }
        }
        let s = settings_dto(&st, true);
        let key = req.headers().get("x-diskwarden-key").and_then(|v| v.to_str().ok()).unwrap_or("").trim();
        // приватный API для DWM активен только при включённом переключателе,
        // сгенерированном ключе и ЗАДАННОМ адресе сервера DWM (п.3.1 задачи)
        if !s.apiEnabled || s.apiKey.is_empty() || s.dwm_server.trim().is_empty() || key != s.apiKey {
            return with_cors(
                (StatusCode::FORBIDDEN, Json(json!({ "error": "нужен действующий ключ API (заголовок X-DiskWarden-Key)" }))).into_response(),
            );
        }
        return with_cors(next.run(req).await);
    }

    let is_loop = peer.ip().is_loopback();
    let s = settings_dto(&st, true);
    // белый список IP закрывает веб-интерфейс из сети (localhost не ограничивает —
    // иначе пользователь запирает собственный браузер; см. docs/WEB-ACCESS.md)
    if !is_loop && !crate::webaccess::ip_allowed(peer.ip(), &s.web_whitelist) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "адрес не входит в белый список веб-доступа" }))).into_response();
    }
    // MCP-сервер: только localhost и только при явном включении (п.3.3)
    if path == "/api/mcp" && (!is_loop || !s.mcp_enabled) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "MCP-сервер выключен или недоступен с этого адреса" })),
        )
            .into_response();
    }
    // веб-интерфейс целиком выключен (п.4: headless «только DWM») — статику и прочий
    // API не отдаём; /api/v1/* уже обработан выше. Исключение — /api/settings с
    // localhost (полный доступ): аварийный выход, иначе выключение запирает само
    // себя — в headless у администратора не остаётся способа включить веб обратно.
    if !s.web_enabled {
        if is_loop && (path == "/api/settings" || path == "/api/settings/export") {
            req.extensions_mut().insert(Access::Full);
            return next.run(req).await;
        }
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "веб-интерфейс отключён — доступ только для DWM" })),
        )
            .into_response();
    }
    // MCP-сервер остаётся доступен с localhost без входа в веб-панель
    if path == "/api/mcp" && is_loop && s.mcp_enabled {
        req.extensions_mut().insert(Access::Full);
        return next.run(req).await;
    }
    let is_login = path == "/api/auth/login" && method == axum::http::Method::POST;
    let is_logout = path == "/api/auth/logout" && method == axum::http::Method::POST;
    let authed = is_authenticated(&st, req.headers());
    if !authed && !is_login && !is_logout {
        if path.starts_with("/api/") {
            return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "требуется авторизация" }))).into_response();
        }
        // До входа не отдаём ни интерфейс, ни статику — только страницу входа.
        return crate::web_login::page();
    }
    // интерфейс открыт и опрашивает API — служба работает в полном темпе,
    // а не в щадящем режиме «приложение закрыто»
    if authed && path.starts_with("/api/") {
        crate::presence::touch();
    }
    req.extensions_mut().insert(Access::Full);
    let mut resp = next.run(req).await;
    resp.headers_mut().insert("x-diskwarden-access", header::HeaderValue::from_static("full"));
    resp
}
pub type SharedState = Arc<AppState>;

pub(crate) fn err(msg: &str, status: StatusCode) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

pub(crate) fn bad(msg: &str) -> Response {
    err(msg, StatusCode::BAD_REQUEST)
}

pub(crate) fn not_found(msg: &str) -> Response {
    err(msg, StatusCode::NOT_FOUND)
}
// ───────────────────────── маршрутизатор + статика ─────────────────────────

/// Только API-маршруты, без gate и статики. Такую часть использует служба:
/// доступ ограничен дескриптором безопасности пайпа, ConnectInfo не нужен.
pub fn api_router(state: SharedState) -> Router {
    Router::new()
        .nest("/api", api_routes())
        .with_state(state)
}

/// Сетевой роутер: API + статика UI + проверка доступа (loopback/пароль/ключ).
pub fn router(state: SharedState) -> Router {
    Router::new()
        .nest("/api", api_routes())
        .fallback(serve_ui)
        .layer(axum::middleware::from_fn_with_state(state.clone(), gate))
        .with_state(state)
}

/// Статика UI: папка на диске (переопределение без пересборки, у службы — ui-src
/// из установщика) либо вшитые в бинарь ресурсы (портативная — один exe без ui/).
/// Неизвестный путь → index.html (SPA-fallback).
async fn serve_ui(State(state): State<SharedState>, uri: Uri) -> Response {
    let rel = uri.path().trim_start_matches('/');
    let ui = Path::new(&state.ui_dir);
    let has_disk = !state.ui_dir.as_os_str().is_empty();
    if !rel.is_empty() && !rel.contains("..") {
        let candidate = ui.join(rel);
        // debug: папка важнее (правки фронта без пересборки); release: вшитый UI главнее
        if cfg!(debug_assertions) && has_disk && candidate.starts_with(ui) && candidate.is_file() {
            if let Ok(data) = std::fs::read(&candidate) {
                return static_response(rel, data, crate::ui_assets::mime_by_ext(rel));
            }
        }
        if let Some((data, mime)) = crate::ui_assets::get(rel) {
            return static_response(rel, data, mime);
        }
        if has_disk && candidate.starts_with(ui) && candidate.is_file() {
            if let Ok(data) = std::fs::read(&candidate) {
                return static_response(rel, data, crate::ui_assets::mime_by_ext(rel));
            }
        }
    }
    // SPA-fallback: index.html вшитый (release) либо с диска
    if let Some((data, mime)) = crate::ui_assets::get("index.html") {
        return static_response("index.html", data, mime);
    }
    if has_disk {
        let index = ui.join("index.html");
        if let Ok(data) = std::fs::read(&index) {
            return static_response("index.html", data, "text/html; charset=utf-8");
        }
    }
    not_found("Интерфейс не найден")
}

/// Ответ со статикой и теми же заголовками кэша, что в client_shell.
fn static_response(rel: &str, data: Vec<u8>, mime: &'static str) -> Response {
    let immutable = rel.contains("_next") && !rel.ends_with(".html");
    let mut b = Response::builder().header(header::CONTENT_TYPE, mime);
    if immutable {
        b = b.header("Cache-Control", "public, max-age=31536000, immutable");
    } else if rel.ends_with(".html") || rel.is_empty() {
        b = b.header("Cache-Control", "no-cache");
    }
    b.body(axum::body::Body::from(data)).unwrap()
}

/// Выполнить один API-запрос напрямую (служба: пайп IPC → сюда, без TCP).
/// Возвращает (статус, тело). Клиентский доступ считается полным: пайп
/// доступен только интерактивным пользователям и SYSTEM.
pub async fn dispatch_api(state: &SharedState, method: &str, path_with_query: &str, body: Vec<u8>) -> (u16, Vec<u8>) {
    use tower::ServiceExt;
    let app = api_router(state.clone());
    let uri: axum::http::Uri = match format!("http://localhost{path_with_query}").parse() {
        Ok(u) => u,
        Err(_) => return (400, serde_json::json!({ "error": "неверный путь" }).to_string().into_bytes()),
    };
    let method: axum::http::Method = match method.parse() {
        Ok(m) => m,
        Err(_) => return (400, serde_json::json!({ "error": "неверный метод" }).to_string().into_bytes()),
    };
    let req = axum::extract::Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap();
    // локальный клиент — полный доступ (эквивалент loopback в gate)
    let mut req = req;
    req.extensions_mut().insert(Access::Full);
    req.extensions_mut().insert(axum::extract::ConnectInfo(crate::tls::PeerAddr(std::net::SocketAddr::from(([127, 0, 0, 1], 0)))));
    match app.oneshot(req).await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap_or_default();
            (status, bytes.to_vec())
        }
        Err(_) => (500, serde_json::json!({ "error": "внутренняя ошибка службы" }).to_string().into_bytes()),
    }
}

/// Запрос веб-службы к backend по пайпу IPC.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebRequestDto {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body_b64: String,
    #[serde(default)]
    pub peer_ip: String,
    #[serde(default)]
    pub peer_port: u16,
}

/// Ответ backend веб-службе по пайпу IPC.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebResponseDto {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body_b64: String,
}

/// Выполнить один веб-запрос (веб-служба → пайп IPC → сюда).
/// В отличие от dispatch_api проходит полный router со шлюзом gate:
/// проверка webEnabled, белый список IP, авторизация, статика и страница входа.
/// Возвращает (статус, заголовки ответа, тело).
pub async fn dispatch_web(
    state: &SharedState,
    method: &str,
    path_with_query: &str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    peer: std::net::SocketAddr,
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    use tower::ServiceExt;
    let app = router(state.clone());
    let uri: axum::http::Uri = match format!("http://localhost{path_with_query}").parse() {
        Ok(u) => u,
        Err(_) => return (400, Vec::new(), serde_json::json!({ "error": "неверный путь" }).to_string().into_bytes()),
    };
    let method: axum::http::Method = match method.parse() {
        Ok(m) => m,
        Err(_) => return (400, Vec::new(), serde_json::json!({ "error": "неверный метод" }).to_string().into_bytes()),
    };
    let mut builder = axum::extract::Request::builder().method(method).uri(uri);
    if let Some(hs) = builder.headers_mut() {
        for (k, v) in headers {
            if let (Ok(name), Ok(val)) = (
                axum::http::HeaderName::try_from(k.as_str()),
                axum::http::HeaderValue::from_str(&v),
            ) {
                hs.append(name, val);
            }
        }
    }
    let mut req = match builder.body(axum::body::Body::from(body)) {
        Ok(r) => r,
        Err(_) => return (400, Vec::new(), serde_json::json!({ "error": "неверный запрос" }).to_string().into_bytes()),
    };
    req.extensions_mut().insert(axum::extract::ConnectInfo(crate::tls::PeerAddr(peer)));
    match app.oneshot(req).await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let hdrs = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.as_str().to_string(), s.to_string())))
                .collect::<Vec<_>>();
            let bytes = axum::body::to_bytes(resp.into_body(), 256 * 1024 * 1024).await.unwrap_or_default();
            (status, hdrs, bytes.to_vec())
        }
        Err(_) => (500, Vec::new(), serde_json::json!({ "error": "внутренняя ошибка службы" }).to_string().into_bytes()),
    }
}

fn api_routes() -> Router<SharedState> {
    let api = Router::new()
        .route("/", get(api_root))
        .route("/state", get(api_state))
        .route("/disks/remembered", delete(api_disk_remembered_delete))
        .route("/disks/{id}", get(api_disk_details))
        .route("/disks/{id}/activity", get(api_disk_activity))
        .route("/disks/{id}/temps", get(api_disk_temps))
        .route("/disks/{id}/analytics", get(api_disk_analytics))
        .route("/settings", get(api_settings_get).put(api_settings_put))
        .route("/settings/export", get(api_settings_export))
        .route("/service/status", get(api_service_status))
        .route("/service/restart", post(api_service_restart))
        .route("/junk/categories", get(api_junk_categories))
        .route("/cleanup/scan", post(api_cleanup_scan))
        .route("/cleanup/run", post(api_cleanup_run))
        .route("/cleanup/quick", post(api_cleanup_quick))
        .route("/cleanup/progress", get(api_cleanup_progress))
        .route("/rules", get(api_rules_get).post(api_rules_post))
        .route("/rules/{id}", put(api_rule_put).delete(api_rule_delete))
        .route("/rules/{id}/run", post(api_rule_run))
        .route("/archive-rules", get(api_archive_get).post(api_archive_post))
        .route("/archive-rules/{id}", put(api_archive_put).delete(api_archive_delete))
        .route("/archive-rules/{id}/preview", get(api_archive_preview))
        .route("/archive-rules/{id}/run", post(api_archive_run))
        .route("/archive/engine", get(api_archive_engine))
        .route("/archive/source-preview", post(api_archive_source_preview))
        .route("/archive/versions", post(api_archive_versions))
        .route("/archive/versions/restore", post(api_archive_versions_restore))
        .route("/pack/install", post(api_pack_install))
        .route("/pack/install-upload", post(api_pack_install_upload).layer(axum::extract::DefaultBodyLimit::max(2_000_000_000)))
        .route("/pack/install-status", get(api_pack_install_status))
        .route("/pack/status", get(api_pack_status))
        .route("/pack/component", post(api_pack_component))
        .route("/duplicates/scan", post(api_dup_scan))
        .route("/duplicates/delete", post(api_dup_delete))
        .route("/duplicates/ignored", get(api_dup_ignored))
        .route("/duplicates/ignore", post(api_dup_ignore))
        .route("/duplicates/unignore", post(api_dup_unignore))
        .route("/index", get(api_index_get)) // DEPRECATED (legacy)
        .route("/index/search", get(api_index_search)) // DEPRECATED (legacy)
        .route("/index/reveal", post(api_index_reveal))
        // Ф1 контент-индексации (спека §8, контракт 8.1)
        .route("/index/sources", get(api_idx_sources_get).post(api_idx_sources_post))
        .route("/index/sources/{id}", patch(api_idx_sources_patch).delete(api_idx_sources_delete))
        .route("/index/sources/{id}/rescan", post(api_idx_rescan))
        .route("/index/job", get(api_idx_job))
        .route("/index/stop", post(api_idx_stop))
        .route("/index/status", get(api_idx_status))
        .route("/index/full-search", get(api_idx_full_search))
        .route("/index/file-content", get(api_idx_file_content))
        .route("/index/ocr-pack", get(api_idx_ocr_pack))
        .route("/index/ocr-pack/device", post(api_idx_ocr_pack_device))
        .route("/index/ocr-pack/load", post(api_idx_ocr_pack_load))
        .route("/index/ocr-pack/install", post(api_idx_ocr_pack_install))
        .route("/index/ocr-pack/remove", post(api_idx_ocr_pack_remove))
        .route("/pick-folder", post(api_pick_folder))
        .route("/pick-file", post(api_pick_file))
        .route("/net/linked", get(api_net_linked).post(api_net_linked_set))
                .route("/net/creds", get(api_net_creds_get).post(api_net_creds_set).delete(api_net_creds_del))
        .route("/open-url", post(api_open_url))
        .route("/update/check", get(api_update_check))
        .route("/update/install", post(api_update_install))
        .route("/update/status", get(api_update_status))
        .route("/space/browse", post(api_space_browse))
        .route("/space/scan", post(api_space_scan))
        .route("/space/progress", get(api_space_progress))
        .route("/space/result", get(api_space_result))
        .route("/space/delete-state", get(api_space_delete_state))
        .route("/space/delete-cancel", post(api_space_delete_cancel))
        .route("/space/cancel", post(api_space_cancel))
        .route("/space/list", get(api_space_list))
        .route("/space/exts", get(api_space_exts))
        .route("/space/exts-dir", post(api_space_exts_dir))
        .route("/space/delete", post(api_space_delete))
        .route("/space/open", post(api_space_open))
        .route("/space/move", post(api_space_move))
        .route("/space/compress", post(api_space_compress))
        .route("/maintenance", get(api_maintenance_get))
        .route("/maintenance/backup", post(api_maintenance_backup))
        .route("/maintenance/backup/delete", post(api_maintenance_backup_delete))
        .route("/maintenance/backup/restore", post(api_maintenance_backup_restore))
        .route("/maintenance/compact", post(api_maintenance_compact))
        .route("/maintenance/summarize", post(api_maintenance_summarize))
        .route("/index/{disk_id}", put(api_index_put))
        .route("/index/{disk_id}/scan", post(api_index_scan))
        .route("/notifications/poll", get(notifications::api_notifications_poll))
        .route("/logs", get(api_logs_get).delete(api_logs_delete))
        .route("/logs/daily", get(api_logs_daily))
        .route("/logs/export", get(api_logs_export))
        .route("/admin/reset", post(api_admin_reset))
        .route("/app/open", post(api_app_open))
        .route("/app/exit", post(api_app_exit))
        .route("/app/window", post(api_app_window))
        .route("/tray/hide", post(api_tray_hide))
        .route("/access", get(api_access))
        .route("/access/apikey", post(api_access_apikey))
        .route("/auth/login", post(api_auth_login))
        .route("/auth/logout", post(api_auth_logout))
        .route("/mcp", post(crate::mcp::api_mcp))
        .route("/locales", get(api_locales))
        .route("/locales/{code}", get(api_locale_dict))
        .route("/v1/overview", get(api_v1_overview))
        .route("/v1/ping", get(api_v1_ping))
        .route("/v1/pair", post(api_v1_pair))
        .route("/monitors", get(api_monitors))
        .route("/monitors/{id}/approve", post(api_monitor_approve))
        .route("/monitors/{id}", delete(api_monitor_delete))
        .route("/v1/disks", get(api_v1_disks))
        .route("/v1/disks/{id}", get(api_v1_disk))
        .route("/v1/logs", get(api_v1_logs));
    api
}

/// Запуск сервера, возвращает фактический порт.
/// DW_PORT/DW_HTTP_PORT в окружении фиксирует порт (для тестов).
pub async fn serve(state: SharedState) -> std::io::Result<u16> {
    let s = settings_dto(&state, true);
    // настроенный порт; при доступе из сети слушаем все интерфейсы
    let host = if s.lanAccess { "0.0.0.0" } else { "127.0.0.1" };
    let want = std::env::var("DW_PORT")
        .or_else(|_| std::env::var("DW_HTTP_PORT"))
        .ok()
        .map(|p| p.parse::<u16>().ok().filter(|p| *p > 0).unwrap_or(0))
        .unwrap_or(s.webPort as u16);
    let listener = match tokio::net::TcpListener::bind((host, want)).await {
        Ok(l) => l,
        // порт занят — берём любой свободный
        Err(_) => tokio::net::TcpListener::bind((host, 0)).await?,
    };
    let port = listener.local_addr()?.port();
    state.port.store(port, std::sync::atomic::Ordering::SeqCst);
    let acceptor = crate::tls::acceptor().map_err(|e| {
        eprintln!("DiskWarden: не удалось подготовить HTTPS-сертификат: {e}");
        std::io::Error::new(std::io::ErrorKind::Other, e)
    })?;
    let tls_listener = crate::tls::TlsListener::new(listener, acceptor);
    let app = router(state);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(tls_listener, app.into_make_service_with_connect_info::<crate::tls::PeerAddr>()).await;
    });
    // доверие собственному сертификату на этом ПК (в фоне, чтобы не тормозить старт)
    std::thread::spawn(|| {
        let _ = crate::tls::install_trust();
    });
    tokio::spawn(async move {
        let _ = handle.await;
    });
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monauth::{NonceCache, PendingPairs};
    use crate::webaccess::Sessions;
    use rusqlite::Connection;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU16;
    use std::sync::{Arc, Mutex};

    fn test_state() -> SharedState {
        Arc::new(AppState {
            db: Db(Mutex::new(Connection::open_in_memory().unwrap())),
            ui_dir: PathBuf::from("."),
            started_at: crate::db::now_ms(),
            app: None,
            sessions: Sessions::default(),
            login: Default::default(),
            pending: PendingPairs::default(),
            nonces: NonceCache::default(),
            port: Arc::new(AtomicU16::new(0)),
        })
    }

    #[test]
    fn version_is_current() {
        // VERSION — единственный источник версии; константа берётся из него через build.rs.
        let file = std::fs::read_to_string("../VERSION").expect("файл VERSION в корне репозитория");
        assert_eq!(VERSION, file.trim());
    }

    #[tokio::test]
    async fn api_root_returns_hello_world() {
        let st = test_state();
        let (status, body) = dispatch_api(&st, "GET", "/api", Vec::new()).await;
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["message"], "Hello, world!");
    }

    #[tokio::test]
    async fn api_root_wrong_method_returns_405() {
        let st = test_state();
        let (status, _) = dispatch_api(&st, "POST", "/api", Vec::new()).await;
        assert_eq!(status, 405);
    }

    #[tokio::test]
    async fn api_unknown_path_returns_404() {
        let st = test_state();
        let (status, _) = dispatch_api(&st, "GET", "/api/__no_such_route__", Vec::new()).await;
        assert_eq!(status, 404);
    }
}
