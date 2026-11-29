// Все HTTP-роуты — контракт 1:1 с прежним Next.js API (src/app/api/**),
// но данные реальные: диски перечисляются с системы, операции выполняются.
use crate::db::{self, Db};
use crate::dto::*;
use crate::ops;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::Extension;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(feature = "gui")]
use tauri::Manager;
use tower_http::services::{ServeDir, ServeFile};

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
    pub app: Option<GuiApp>,
    /// сеансы полного доступа из сети
    pub sessions: crate::webaccess::Sessions,
    /// заявки мониторов на сопряжение (ожидание подтверждения пользователем)
    pub pending: crate::monauth::PendingPairs,
    /// использованные nonce подписанных запросов (анти-replay)
    pub nonces: crate::monauth::NonceCache,
    /// фактический порт веб-сервера
    pub port: std::sync::Arc<std::sync::atomic::AtomicU16>,
}

pub const VERSION: &str = "2.6.0";

/// Уровень доступа запроса: полный или только просмотр (сеть без пароля).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Full,
    ReadOnly,
}

/// Настройки с динамическими полями; без полного доступа ключ API не отдаётся.
fn settings_dto(st: &SharedState, full: bool) -> SettingsDTO {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let mut s = db::get_settings(&conn);
    drop(conn);
    let port = st.port.load(std::sync::atomic::Ordering::SeqCst);
    s.webPortActual = port as i64;
    s.lanUrls = if s.lanAccess { crate::webaccess::lan_urls(port) } else { vec![] };
    if !full {
        s.apiKey.clear();
    }
    s
}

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

fn is_authenticated(st: &SharedState, headers: &HeaderMap) -> bool {
    session_token(headers).is_some_and(|t| st.sessions.is_valid(&t))
}

/// Что доступно из сети без пароля: только чтение.
fn is_public_read(method: &axum::http::Method, path: &str) -> bool {
    if method != axum::http::Method::GET {
        return false;
    }
    const EXACT: [&str; 10] = [
        "/api/state", "/api/settings", "/api/rules", "/api/archive-rules", "/api/index", "/api/logs",
        "/api/locales", "/api/access", "/api/index/search", "/api/junk/categories",
    ];
    let slashes = path.matches('/').count();
    EXACT.contains(&path)
        || (path.starts_with("/api/disks/") && slashes == 3 && !path.ends_with('/'))
        || (path.starts_with("/api/locales/") && slashes == 3 && !path.ends_with('/'))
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
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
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
        if !s.apiEnabled || s.apiKey.is_empty() || key != s.apiKey {
            return with_cors(
                (StatusCode::FORBIDDEN, Json(json!({ "error": "нужен действующий ключ API (заголовок X-DiskWarden-Key)" }))).into_response(),
            );
        }
        return with_cors(next.run(req).await);
    }

    let full = peer.ip().is_loopback() || is_authenticated(&st, req.headers());
    req.extensions_mut().insert(if full { Access::Full } else { Access::ReadOnly });
    if !full && path.starts_with("/api/") && path != "/api/auth/login" && !is_public_read(&method, &path) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "только просмотр: введите пароль для полного доступа" }))).into_response();
    }
    let mut resp = next.run(req).await;
    resp.headers_mut()
        .insert("x-diskwarden-access", header::HeaderValue::from_static(if full { "full" } else { "readonly" }));
    resp
}

pub type SharedState = Arc<AppState>;

fn err(msg: &str, status: StatusCode) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

fn bad(msg: &str) -> Response {
    err(msg, StatusCode::BAD_REQUEST)
}

fn not_found(msg: &str) -> Response {
    err(msg, StatusCode::NOT_FOUND)
}

// ── вспомогательное ──

fn disk_dto(conn: &rusqlite::Connection, d: &RealDisk, sparkline: Vec<HistoryPoint>) -> DiskDTO {
    let used = d.total_bytes - d.free_bytes;
    let net = d.kind == "network";
    DiskDTO {
        id: d.id.clone(),
        code: d.code.clone(),
        name: d.name.clone(),
        target: d.target.clone(),
        kind: d.kind.clone(),
        protocol: d.protocol.clone(),
        driveType: d.drive_type.clone(),
        model: d.model.clone(),
        serialNumber: d.serial.clone(),
        fileSystem: d.file_system.clone(),
        totalBytes: d.total_bytes,
        usedBytes: used.max(0),
        freeBytes: d.free_bytes.max(0),
        usagePercent: if d.total_bytes > 0 { used as f64 * 100.0 / d.total_bytes as f64 } else { 0.0 },
        smartSupported: d.smart_supported,
        health: d.health.clone(),
        isSystem: d.is_system,
        temperatureC: d.temperature_c,
        latencyMs: if net { d.latency_ms } else { 0.0 },
        scanSlow: net,
        sparkline,
        driveLife: d.drive_life.clone(),
    }
}

/// Буква тома из target ("C:\"): "C"
fn letter_of(target: &str) -> Option<String> {
    let c = target.chars().next()?;
    if target.len() >= 2 && c.is_ascii_alphabetic() {
        Some(format!("{}:", c.to_ascii_uppercase()))
    } else {
        None
    }
}

fn sparkline_for(conn: &rusqlite::Connection, disk_id: &str) -> Vec<HistoryPoint> {
    let now = db::now_ms();
    let rows: Vec<HistoryPoint> = conn
        .prepare("SELECT recordedAt, usedBytes, tempC, lifeP, powerOnH, realloc, pending, uncorrect, tbw FROM DiskHistory WHERE diskId=?1 AND recordedAt>=?2 ORDER BY recordedAt ASC LIMIT 200")
        .unwrap()
        .query_map(params![disk_id, now - 24 * 3_600_000], hist_row)
        .unwrap()
        .flatten()
        .collect();
    let step = (rows.len() as f64 / 30.0).floor().max(1.0) as usize;
    rows.iter().step_by(step).cloned().collect()
}

/// HistoryPoint из строки DiskHistory (колонки по порядку SELECT).
fn hist_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryPoint> {
    Ok(HistoryPoint {
        t: r.get(0)?,
        used: r.get(1)?,
        tempC: r.get(2)?,
        lifeP: r.get(3)?,
        powerOnH: r.get(4)?,
        realloc: r.get(5)?,
        pending: r.get(6)?,
        uncorrect: r.get(7)?,
        tbw: r.get(8)?,
    })
}

fn find_disk<'a>(disks: &'a [RealDisk], id: &str) -> Option<&'a RealDisk> {
    disks.iter().find(|d| d.id == id || d.code == id)
}

/// Диски, выбранные в запросе: diskIds (несколько) или diskId (один).
fn selected_disks(body: &Value) -> Result<Vec<RealDisk>, Response> {
    let all = crate::disks::enumerate();
    let ids: Vec<String> = body
        .get("diskIds")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .or_else(|| body.get("diskId").and_then(|v| v.as_str()).map(|s| vec![s.to_string()]))
        .unwrap_or_default();
    if ids.is_empty() {
        return Err(bad("Укажите диск"));
    }
    let picked: Vec<RealDisk> = ids.iter().filter_map(|i| all.iter().find(|d| &d.id == i || &d.code == i)).cloned().collect();
    if picked.is_empty() {
        Err(not_found("Диск не найден"))
    } else {
        Ok(picked)
    }
}

/// Для какой пары «категория — диск» выполнять работу: локальные категории —
/// на КАЖДОМ выбранном локальном диске (корзина живёт на каждом томе, а
/// системные каталоги Windows и профиль фильтруются по букве тома в ops),
/// сетевые — на каждом выбранном сетевом.
fn junk_targets(cat: &str, sel: &[RealDisk]) -> Vec<RealDisk> {
    if ops::category(cat).is_some_and(|c| c.network_only) {
        sel.iter().filter(|d| d.kind == "network").cloned().collect()
    } else {
        sel.iter().filter(|d| d.kind == "local").cloned().collect()
    }
}

/// Подпись пути категории из фактически просканированных корней: для корзины —
/// «$Recycle.Bin (C:, D:)», для остальных — реальные пути через « · ».
fn junk_path_label(path_label: &str, paths: &[String]) -> String {
    if paths.len() > 1 && paths.iter().all(|p| p.ends_with("$Recycle.Bin")) {
        // «C:\$Recycle.Bin» → «C:» (буква тома уже с двоеточием)
        let letters: Vec<String> = paths
            .iter()
            .map(|p| p.split('\\').next().unwrap_or_default().to_uppercase())
            .collect();
        format!("$Recycle.Bin ({})", letters.join(", "))
    } else if !paths.is_empty() {
        paths.join(" · ")
    } else {
        // нечего было сканировать — показываем статичную подпись пути из справочника
        path_label.to_string()
    }
}

// ───────────────────────── /api/state ─────────────────────────

/// Размер файлов базы данных (data.db + журнал WAL).
fn db_size_bytes() -> i64 {
    let dir = match db::data_dir() {
        Some(d) => d,
        None => return 0,
    };
    let mut total = 0i64;
    for name in ["data.db", "data.db-wal", "data.db-shm"] {
        if let Ok(md) = std::fs::metadata(dir.join(name)) {
            total += md.len() as i64;
        }
    }
    total
}

async fn api_state(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();

    // фактический порт сервера (db хранит только желаемый)
    let mut settings = db::get_settings(&conn);
    settings.webPortActual = st.port.load(std::sync::atomic::Ordering::SeqCst) as i64;
    let now = db::now_ms();

    let dtos: Vec<DiskDTO> = disks.iter().map(|d| disk_dto(&conn, d, sparkline_for(&conn, &d.id))).collect();

    let active_rules: i64 = conn
        .query_row("SELECT COUNT(*) FROM CleanupRule WHERE enabled=1", [], |r| r.get(0))
        .unwrap_or(0);
    let today_start = {
        let lt = chrono::Local::now();
        lt.date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|dt| dt.and_local_timezone(chrono::Local).unwrap().timestamp_millis())
            .unwrap_or(now - 86_400_000)
    };
    let logs_today: i64 = conn
        .query_row("SELECT COUNT(*) FROM EventLog WHERE createdAt>=?1", params![today_start], |r| r.get(0))
        .unwrap_or(0);

    // ближайший запуск по расписанию (с учётом дней недели и времени)
    let mut next_run_at: Option<i64> = None;
    let rules: Vec<(Option<i64>, Option<i64>, Option<String>, Option<String>)> = conn
        .prepare("SELECT intervalHours, lastRunAt, scheduleDays, scheduleTime FROM CleanupRule WHERE enabled=1 AND triggerType='schedule'")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .flatten()
        .collect();
    for (interval, last, days_json, time_s) in rules {
        let days: Vec<i64> = serde_json::from_str(&days_json.unwrap_or_default()).unwrap_or_default();
        let t = match crate::engine::parse_hm(&time_s.unwrap_or_default()) {
            Some((h, m)) => crate::engine::next_occurrence(now, h, m, &days),
            None => interval
                .map(|h| last.unwrap_or(0) + h * 3_600_000)
                .map(|t| crate::engine::advance_to_allowed_day(t.max(now), &days)),
        };
        if let Some(t) = t {
            next_run_at = Some(match next_run_at {
                None => t,
                Some(cur) => cur.min(t),
            });
        }
    }

    let indexed_files: i64 = conn
        .query_row("SELECT COALESCE(SUM(filesCount),0) FROM DiskIndex WHERE enabled=1", [], |r| r.get(0))
        .unwrap_or(0);
    let engine_started_at: i64 = db::get_setting(&conn, "engineStartedAt")
        .and_then(|v| v.parse().ok())
        .unwrap_or(st.started_at);

    let state = StateDTO {
        version: VERSION.to_string(),
        disks: dtos,
        settings,
        stats: EngineStats {
            disks: disks.len() as i64,
            localDisks: disks.iter().filter(|d| d.kind == "local").count() as i64,
            networkDisks: disks.iter().filter(|d| d.kind == "network").count() as i64,
            totalBytes: disks.iter().map(|d| d.total_bytes).sum(),
            freeBytes: disks.iter().map(|d| d.free_bytes).sum(),
            activeRules: active_rules,
            logsToday: logs_today,
            engineStartedAt: engine_started_at,
            nextRunAt: next_run_at,
            indexedFiles: indexed_files,
            dbSizeBytes: db_size_bytes(),
        },
    };
    Json(state).into_response()
}

// ───────────────────────── /api/disks/:id ─────────────────────────

async fn api_disk_details(State(st): State<SharedState>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let Some(d) = find_disk(&disks, &id) else {
        return not_found("Диск не найден");
    };
    let range = q.get("range").map(|s| s.as_str()).unwrap_or("day");
    let range_ms: i64 = match range {
        "week" => 7 * 24 * 3_600_000,
        "month" => 30 * 24 * 3_600_000,
        _ => 24 * 3_600_000,
    };
    let max_points: usize = if range == "day" { 288 } else { 400 };
    let now = db::now_ms();
    let hist: Vec<HistoryPoint> = conn
        .prepare("SELECT recordedAt, usedBytes, tempC, lifeP, powerOnH, realloc, pending, uncorrect, tbw FROM DiskHistory WHERE diskId=?1 AND recordedAt>=?2 ORDER BY recordedAt ASC")
        .unwrap()
        .query_map(params![d.id, now - range_ms], hist_row)
        .unwrap()
        .flatten()
        .collect();
    let mut history: Vec<HistoryPoint> = Vec::new();
    if hist.len() > max_points {
        let step = (hist.len() + max_points - 1) / max_points;
        let mut i = 0;
        while i < hist.len() {
            history.push(hist[i].clone());
            i += step;
        }
        if let Some(last) = hist.last() {
            if history.last().map(|p| p.t) != Some(last.t) {
                history.push(last.clone());
            }
        }
    } else {
        history = hist;
    }

    let details = DiskDetailsDTO {
        disk: disk_dto(&conn, d, sparkline_for(&conn, &d.id)),
        smart: letter_of(&d.target)
            .map(|l| crate::smart::smart_for(&l).attrs)
            .unwrap_or_default(),
        history,
    };
    Json(details).into_response()
}

// ───────────────────────── /api/settings ─────────────────────────

async fn api_settings_get(State(st): State<SharedState>, Extension(access): Extension<Access>) -> Response {
    Json(settings_dto(&st, access == Access::Full)).into_response()
}

async fn api_settings_put(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let b = |k: &str| body.get(k).and_then(|v| v.as_bool());
    let n = |k: &str| body.get(k).and_then(|v| v.as_f64());
    // задача планировщика — только по явному действию пользователя
    let mut autostart_to: Option<bool> = None;
    if let Some(v) = b("autostart") {
        if db::get_settings(&conn).autostart != v {
            autostart_to = Some(v);
        }
        db::set_setting(&conn, "autostart", &v.to_string());
    }
    if let Some(v) = b("startMinimized") { db::set_setting(&conn, "startMinimized", &v.to_string()); }
    if let Some(v) = b("confirmCleanup") { db::set_setting(&conn, "confirmCleanup", &v.to_string()); }
    if let Some(v) = b("rulesPaused") { db::set_setting(&conn, "rulesPaused", &v.to_string()); }
    if let Some(v) = b("watchNetworkChanges") { db::set_setting(&conn, "watchNetworkChanges", &v.to_string()); }
    if let Some(v) = b("notifyProblems") { db::set_setting(&conn, "notifyProblems", &v.to_string()); }
    if let Some(v) = b("notifyFreeSpace") { db::set_setting(&conn, "notifyFreeSpace", &v.to_string()); }
    if let Some(v) = n("logRetentionDays") { db::set_setting(&conn, "logRetentionDays", &v.round().clamp(1.0, 365.0).to_string()); }
    if let Some(v) = n("historyIntervalMin") { db::set_setting(&conn, "historyIntervalMin", &v.round().clamp(2.0, 60.0).to_string()); }
    // периоды опроса метрик: сохраняем и сразу применяем к фоновым потокам
    if let Some(v) = n("pollActivitySec") {
        let v = v.round().clamp(5.0, 120.0) as u64;
        db::set_setting(&conn, "pollActivitySec", &v.to_string());
        crate::activity::set_interval(v);
    }
    if let Some(v) = n("pollTempSec") {
        let v = v.round().clamp(5.0, 600.0) as u64;
        db::set_setting(&conn, "pollTempSec", &v.to_string());
        crate::set_poll_ttl(v);
    }
    if let Some(v) = n("pollStateSec") { db::set_setting(&conn, "pollStateSec", &v.round().clamp(5.0, 120.0).to_string()); }
    if let Some(v) = b("detectRemovable") {
        db::set_setting(&conn, "detectRemovable", &v.to_string());
        crate::disks::set_detect_removable(v);
    }
    if let Some(v) = body.get("theme").and_then(|v| v.as_str()) { db::set_setting(&conn, "theme", v); }
    if let Some(v) = n("textSizeDelta") { db::set_setting(&conn, "textSizeDelta", &v.round().clamp(-5.0, 5.0).to_string()); }
    for k in ["trayItemOpen", "trayItemQuick", "trayItemPause", "trayItemLogs", "trayItemSettings", "trayItemExit"] {
        if let Some(v) = b(k) { db::set_setting(&conn, k, &v.to_string()); }
    }
    if let Some(v) = body.get("trayHoverInfo").and_then(|v| v.as_str()) { db::set_setting(&conn, "trayHoverInfo", v); }
    if let Some(v) = body.get("language").and_then(|v| v.as_str()) {
        db::set_setting(&conn, "language", if v.is_empty() { "system" } else { v });
    }
    if let Some(v) = b("lanAccess") { db::set_setting(&conn, "lanAccess", &v.to_string()); }
    if let Some(v) = n("webPort") { db::set_setting(&conn, "webPort", &v.round().clamp(1024.0, 65535.0).to_string()); }
    if let Some(v) = b("apiEnabled") { db::set_setting(&conn, "apiEnabled", &v.to_string()); }
    if let Some(v) = body.get("webPassword").and_then(|v| v.as_str()) {
        // смена пароля завершает все открытые сеансы
        st.sessions.clear();
        if v.is_empty() {
            db::set_setting(&conn, "webPasswordHash", "");
        } else if v.chars().count() < 4 {
            drop(conn);
            return bad("Пароль должен быть не короче 4 символов");
        } else {
            db::set_setting(&conn, "webPasswordHash", &crate::webaccess::hash_password(v));
        }
    }
    // автозапуск меняется только явным действием пользователя
    if let Some(want) = autostart_to {
        drop(conn);
        crate::autostart_apply(want);
        conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    }
    let lan = db::get_settings(&conn).lanAccess;
    drop(conn);
    // доступ из сети открывает порт в брандмауэре
    if let Ok(exe) = std::env::current_exe() {
        let port = st.port.load(std::sync::atomic::Ordering::SeqCst);
        let _ = crate::webaccess::set_firewall_rule(&exe, port, lan);
    }
    Json(settings_dto(&st, true)).into_response()
}

// ───────────────────────── доступ, вход, локализация, API ─────────────────────────

async fn api_access(
    State(st): State<SharedState>,
    Extension(access): Extension<Access>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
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
async fn api_access_apikey(State(st): State<SharedState>, Extension(access): Extension<Access>) -> Response {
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

/// Вход по паролю: сеанс сохраняется в cookie.
async fn api_auth_login(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    let stored = {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        db::get_setting(&conn, "webPasswordHash").unwrap_or_default()
    };
    if stored.is_empty() {
        return err("Пароль не задан — задайте его в настройках", StatusCode::FORBIDDEN);
    }
    if !crate::webaccess::verify_password(&stored, password) {
        // пауза против подбора
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        return err("Неверный пароль", StatusCode::UNAUTHORIZED);
    }
    let token = crate::webaccess::random_hex(32);
    st.sessions.insert(token.clone());
    let cookie = format!("{}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000", crate::webaccess::SESSION_COOKIE);
    let mut resp = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = header::HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, v);
    }
    resp
}

/// Завершить сеанс полного доступа.
async fn api_auth_logout(State(st): State<SharedState>, headers: HeaderMap) -> Response {
    if let Some(t) = session_token(&headers) {
        st.sessions.remove(&t);
    }
    let mut resp = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = header::HeaderValue::from_str(&format!("{}=; Path=/; Max-Age=0", crate::webaccess::SESSION_COOKIE)) {
        resp.headers_mut().insert(header::SET_COOKIE, v);
    }
    resp
}

/// Настройка языка и список доступных языков (встроенные + файлы из папки locales).
async fn api_locales(State(st): State<SharedState>) -> Response {
    let s = settings_dto(&st, true);
    let locales: Vec<Value> = crate::webaccess::list_locales()
        .into_iter()
        .map(|(code, name, built_in)| json!({ "code": code, "name": name, "builtIn": built_in }))
        .collect();
    Json(json!({ "language": s.language, "locales": locales })).into_response()
}

/// Словарь пользовательского языка — содержимое файла.
async fn api_locale_dict(Path(code): Path<String>) -> Response {
    match crate::webaccess::read_locale(&code) {
        Some(txt) => (
            [(header::CONTENT_TYPE, header::HeaderValue::from_static("application/json; charset=utf-8"))],
            txt,
        )
            .into_response(),
        None => not_found("Язык не найден"),
    }
}

// ───────────────────────── /api/v1 — API для внешних программ ─────────────────────────

/// Сведения о диске для API (буквы, объём, SMART).
fn api_disk_brief(d: &RealDisk) -> Value {
    let total = d.total_bytes;
    let used = total.saturating_sub(d.free_bytes);
    let life = d.drive_life.as_ref();
    json!({
        "id": d.id, "letter": d.code, "name": d.name, "kind": d.kind, "driveType": d.drive_type,
        "target": d.target, "model": d.model, "serialNumber": d.serial, "fileSystem": d.file_system,
        "isSystem": d.is_system,
        "totalBytes": total, "usedBytes": used, "freeBytes": d.free_bytes,
        "usagePercent": if total > 0 { used as f64 * 100.0 / total as f64 } else { 0.0 },
        "temperatureC": d.temperature_c,
        "health": d.health,
        "smartSupported": d.smart_supported,
        "lifeLeftPercent": life.and_then(|l| l.lifeLeftPercent),
        "powerOnHours": life.and_then(|l| l.powerOnHours),
        "powerCycles": life.and_then(|l| l.powerCycles),
        "unsafeShutdowns": life.and_then(|l| l.unsafeShutdowns),
        "tbwBytes": life.and_then(|l| l.tbwBytes),
    })
}

async fn api_v1_overview(State(st): State<SharedState>) -> Response {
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
        "os": std::env::consts::OS,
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

async fn api_v1_disks() -> Response {
    let items: Vec<Value> = crate::disks::enumerate().iter().map(api_disk_brief).collect();
    Json(json!({ "disks": items })).into_response()
}

/// Один диск: сведения, SMART-атрибуты и история занятости.
async fn api_v1_disk(State(_st): State<SharedState>, Path(id): Path<String>) -> Response {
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
async fn api_v1_ping(State(st): State<SharedState>) -> Response {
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
async fn api_v1_pair(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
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
async fn api_monitors(State(st): State<SharedState>, Extension(access): Extension<Access>) -> Response {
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
async fn api_monitor_approve(State(st): State<SharedState>, Extension(access): Extension<Access>, Path(id): Path<String>) -> Response {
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
async fn api_monitor_delete(State(st): State<SharedState>, Extension(access): Extension<Access>, Path(id): Path<String>) -> Response {
    if access != Access::Full {
        return err("только просмотр", StatusCode::FORBIDDEN);
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let _ = conn.execute("DELETE FROM MonitorKey WHERE id=?1", [id]);
    Json(json!({ "ok": true })).into_response()
}

/// Последние события журнала: /api/v1/logs?limit=100
async fn api_v1_logs(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {    let limit: i64 = q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(100).clamp(1, 1000);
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

// ───────────────────────── /api/cleanup/* ─────────────────────────

/// Справочник категорий мусора (для конструктора правил).
async fn api_junk_categories() -> Response {
    let list: Vec<serde_json::Value> = crate::ops::CATEGORIES
        .iter()
        .map(|c| json!({ "id": c.id, "label": c.label, "networkOnly": c.network_only, "path": c.path_label }))
        .collect();
    Json(list).into_response()
}

async fn api_cleanup_scan(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    // scope «system» — только системные категории (том Windows/профиль, загрузки);
    // scope «disks» — умный поиск мусора НА выбранных дисках (крупное/старое/известное)
    let scope = body.get("scope").and_then(|v| v.as_str()).unwrap_or("system").to_string();
    let sel = match selected_disks(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };

    if scope == "disks" {
        let t0 = std::time::Instant::now();
        let mut junk: Vec<serde_json::Value> = Vec::new();
        let mut net_results: Vec<JunkCategoryResult> = Vec::new();
        for d in sel.iter().filter(|d| d.kind == "local") {
            let d2 = d.clone();
            if let Ok(j) = tokio::task::spawn_blocking(move || ops::scan_disk_junk(&d2)).await {
                junk.push(serde_json::to_value(&j).unwrap_or(json!({})));
            }
        }
        // сетевые диски: их категории мусора считаются как раньше
        for c in ops::CATEGORIES.iter().filter(|c| c.network_only) {
            let targets: Vec<RealDisk> = sel.iter().filter(|d| d.kind == "network").cloned().collect();
            let scan = ops::scan_category(c.id, &targets);
            net_results.push(JunkCategoryResult {
                categoryId: c.id.to_string(),
                label: c.label.to_string(),
                path: junk_path_label(c.path_label, &scan.paths),
                filesFound: scan.files_found,
                bytes: scan.bytes,
                samples: scan.samples.clone(),
                available: scan.available,
                note: if scan.available { Some("Сетевой ресурс: удаление выполняется по SMB/NFS".into()) } else { scan.note.clone() },
            });
        }
        return Json(json!({
            "scope": "disks",
            "junk": junk,
            "categories": net_results,
            "diskIds": sel.iter().map(|d| d.id.clone()).collect::<Vec<_>>(),
            "durationMs": t0.elapsed().as_millis() as i64,
        }))
        .into_response();
    }

    // системный мусор: все локальные тома (корзина собирается со всех, остальные
    // категории сами фильтруются по букве тома в ops)
    let sel = crate::disks::enumerate().into_iter().filter(|d| d.kind == "local").collect::<Vec<_>>();
    let _conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());

    let t0 = std::time::Instant::now();
    let mut results: Vec<JunkCategoryResult> = Vec::new();
    for c in ops::CATEGORIES {
        let targets = junk_targets(c.id, &sel);
        if targets.is_empty() {
            continue; // категория не относится к выбранным дискам
        }
        let scan = ops::scan_category(c.id, &targets);
        let path_label = junk_path_label(c.path_label, &scan.paths);
        results.push(JunkCategoryResult {
            categoryId: c.id.to_string(),
            label: c.label.to_string(),
            path: path_label.clone(),
            filesFound: scan.files_found,
            bytes: scan.bytes,
            samples: if scan.samples.is_empty() { c.label_samples_placeholder(&path_label) } else { scan.samples },
            available: scan.available,
            note: {
                let mut note = if scan.available { None } else { scan.note.clone() };
                if targets.iter().any(|d| d.kind == "network") && note.is_none() {
                    note = Some("Сетевой ресурс: удаление выполняется по SMB/NFS".into());
                }
                note
            },
        });
    }

    Json(json!({
        "scope": "system",
        "diskIds": sel.iter().map(|d| d.id.clone()).collect::<Vec<_>>(),
        "diskId": sel.first().map(|d| d.id.clone()),
        "diskKind": sel.first().map(|d| d.kind.clone()),
        "scannedAt": db::now_ms(),
        "durationMs": t0.elapsed().as_millis() as i64,
        "latencyMs": sel.iter().find(|d| d.kind == "network").map(|d| d.latency_ms).unwrap_or(0.0),
        "categories": results,
    }))
    .into_response()
}

impl ops::CategoryDef {
    pub fn label_samples_placeholder(&self, path_label: &str) -> Vec<String> {
        // реальные образцы недоступны (пусто/нет доступа) — не выдумываем пути
        let _ = path_label;
        Vec::new()
    }
}

async fn api_cleanup_run(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let categories: Vec<String> = body
        .get("categories")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if categories.is_empty() {
        return bad("Укажите категории");
    }
    let sel = match selected_disks(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };

    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let mut freed_total = 0i64;
    let mut files_total = 0i64;
    let mut failed_total = 0i64;
    let mut freed_by_cat = Vec::new();
    for id in &categories {
        let targets = junk_targets(id, &sel);
        let (files, bytes, failed) = ops::clean_category(id, &targets);
        if bytes > 0 || failed > 0 {
            let extra = if failed > 0 { format!(", не удалось удалить {failed} (заняты или нет доступа)") } else { String::new() };
            let sev = if bytes > 0 { "success" } else { "warning" };
            db::log_event(
                &conn,
                "cleanup",
                sev,
                &format!(
                    "{}: удалено {files} файлов, освобождено {}{} — {}",
                    ops::category(id).map(|c| c.label).unwrap_or(id.as_str()),
                    ops::gb_label(bytes),
                    extra,
                    targets.iter().map(|d| d.target.clone()).collect::<Vec<_>>().join(", ")
                ),
                None,
            );
        }
        let label = ops::category(id).map(|c| c.label).unwrap_or(id.as_str()).to_string();
        freed_total += bytes;
        files_total += files;
        failed_total += failed;
        freed_by_cat.push(json!({ "id": id, "label": label, "bytes": bytes, "files": files, "filesFailed": failed }));
    }
    let scope = sel.iter().map(|d| d.target.clone()).collect::<Vec<_>>().join(", ");
    let failed_suffix = if failed_total > 0 { format!(", не удалось удалить {failed_total} (заняты или нет доступа)") } else { String::new() };
    let (sev_total, summary) = if freed_total == 0 && files_total == 0 {
        ("info", format!("Очистка {scope}: нечего очищать — уже чисто"))
    } else {
        ("success", format!("Очистка {scope} завершена: всего освобождено {} ({files_total} файлов{})", ops::gb_label(freed_total), failed_suffix))
    };
    db::log_event(
        &conn,
        "cleanup",
        sev_total,
        &summary,
        Some(&format!(r#"{{"disks":{:?},"categories":{:?},"freedBytes":{}}}"#, sel.iter().map(|d| d.code.clone()).collect::<Vec<_>>(), categories, freed_total)),
    );
    Json(json!({
        "freedBytes": freed_total,
        "filesTotal": files_total,
        "filesFailed": failed_total,
        "categories": freed_by_cat,
        "transport": if sel.iter().any(|d| d.kind == "network") { "SMB" } else { "локально" },
    }))
    .into_response()
}

async fn api_cleanup_quick(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let sys = disks.iter().find(|d| d.is_system).cloned();
    let (freed, tasks) = ops::quick_cleanup(&conn, sys.as_ref());
    Json(json!({
        "freedBytes": freed,
        "tasks": tasks.iter().map(|(l, b)| json!({ "label": l, "bytes": b })).collect::<Vec<_>>(),
    }))
    .into_response()
}

// ───────────────────────── /api/rules ─────────────────────────

fn rule_dto(disks: &[RealDisk], row: &rusqlite::Row) -> rusqlite::Result<CleanupRuleDTO> {
    let id: String = row.get(0)?;
    let disk_id: Option<String> = row.get(2)?;
    // порядок колонок = RULE_COLS: id,name,diskId,path,fileTypes,olderThanDays,
    // triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,
    // deleteEmptyFolders,enabled,lastRunAt,lastRunResult,createdAt
    let enabled: bool = row.get(12)?;
    let trig: String = row.get(6)?;
    let interval: Option<i64> = row.get(7)?;
    let last_run: Option<i64> = row.get(13)?;
    let (disk_name, disk_kind) = disk_id
        .as_ref()
        .and_then(|did| disks.iter().find(|d| &d.id == did))
        .map(|d| (Some(d.name.clone()), Some(d.kind.clone())))
        .unwrap_or((None, None));
    let sched_days: Vec<i64> = serde_json::from_str(&row.get::<_, Option<String>>(19)?.unwrap_or_else(|| "[]".into())).unwrap_or_default();
    let sched_time: Option<String> = row.get(20)?;
    let next_run_at = if enabled && trig == "schedule" {
        match crate::engine::parse_hm(&sched_time.clone().unwrap_or_default()) {
            // режим «в HH:MM»: ближайший разрешённый слот после текущего момента
            Some((h, m)) => crate::engine::next_occurrence(db::now_ms(), h, m, &sched_days),
            None => interval
                .map(|h| last_run.unwrap_or_else(db::now_ms) + h * 3_600_000)
                .map(|t| crate::engine::advance_to_allowed_day(t, &sched_days)),
        }
    } else {
        None
    };
    Ok(CleanupRuleDTO {
        id,
        name: row.get(1)?,
        diskId: disk_id,
        diskName: disk_name,
        diskKind: disk_kind,
        path: row.get(3)?,
        fileTypes: row.get(4)?,
        olderThanDays: row.get(5)?,
        triggerType: trig,
        intervalHours: interval,
        usagePercent: row.get(8)?,
        freeSpaceMb: row.get(9)?,
        includeSubfolders: row.get(10)?,
        deleteEmptyFolders: row.get(11)?,
        enabled,
        lastRunAt: last_run,
        lastRunResult: row.get(14)?,
        nextRunAt: next_run_at,
        scheduleDays: sched_days,
        scheduleTime: sched_time,
        kind: row.get::<_, Option<String>>(16)?.unwrap_or_else(|| "files".into()),
        diskIds: serde_json::from_str(&row.get::<_, Option<String>>(17)?.unwrap_or_else(|| "[]".into())).unwrap_or_default(),
        junkCategories: serde_json::from_str(&row.get::<_, Option<String>>(18)?.unwrap_or_else(|| "[]".into())).unwrap_or_default(),
    })
}

const RULE_COLS: &str = "id,name,diskId,path,fileTypes,olderThanDays,triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,deleteEmptyFolders,enabled,lastRunAt,lastRunResult,createdAt,kind,diskIds,junkCategories,scheduleDays,scheduleTime";

/// Список из тела запроса: массив строк (или пусто).
fn json_list(body: &Value, key: &str) -> String {
    let v: Vec<String> = body.get(key).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    serde_json::to_string(&v).unwrap_or_else(|_| "[]".into())
}

async fn api_rules_get(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let list: Vec<CleanupRuleDTO> = conn
        .prepare(&format!("SELECT {RULE_COLS} FROM CleanupRule ORDER BY createdAt ASC"))
        .unwrap()
        .query_map([], |r| rule_dto(&disks, r))
        .unwrap()
        .flatten()
        .collect();
    Json(list).into_response()
}

async fn api_rules_post(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let name = body.get("name").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    // виды правил: "files" — файлы в папке; "junk" — системный мусор; "duplicates" — отчёт о дубликатах
    let kind = body.get("kind").and_then(|v| v.as_str()).unwrap_or("files").to_string();
    let kind = if ["files", "junk", "duplicates"].contains(&kind.as_str()) { kind } else { "files".to_string() };
    // для мусора и дубликатов папка не нужна
    let path: Option<String> = body.get("path").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let path = if kind == "files" { path } else { Some("*".to_string()) };
    let (Some(name), Some(path)) = (name, path) else {
        return bad("Укажите название и путь");
    };
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let id = db::new_id();
    let s = |k: &str, d: &str| body.get(k).and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| d.to_string());
    let opt_num = |k: &str| -> Option<i64> {
        match body.get(k) {
            Some(Value::Null) => None,
            Some(v) => v.as_f64().map(|f| f as i64),
            None => None,
        }
    };
    let disk_ids = json_list(&body, "diskIds");
    let junk_categories = json_list(&body, "junkCategories");
    // расписание: дни недели (0=Пн..6=Вс) и время «ЧЧ:ММ» (пусто — интервальный режим)
    let days: Vec<i64> = body
        .get("scheduleDays")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_i64()).filter(|d| (0..7).contains(d)).collect())
        .unwrap_or_default();
    let sched_days = serde_json::to_string(&days).unwrap_or_else(|_| "[]".into());
    let sched_time = body
        .get("scheduleTime")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && crate::engine::parse_hm(s).is_some())
        .map(String::from);
    let _ = conn.execute(
        "INSERT INTO CleanupRule(id,name,diskId,path,fileTypes,olderThanDays,triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,deleteEmptyFolders,enabled,createdAt,kind,diskIds,junkCategories,scheduleDays,scheduleTime)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
        params![
            id, name,
            body.get("diskId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()),
            path,
            s("fileTypes", "*"),
            opt_num("olderThanDays"),
            s("triggerType", "schedule"),
            opt_num("intervalHours"),
            opt_num("usagePercent"),
            opt_num("freeSpaceMb"),
            body.get("includeSubfolders").and_then(|v| v.as_bool()).unwrap_or(true),
            body.get("deleteEmptyFolders").and_then(|v| v.as_bool()).unwrap_or(false),
            body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
            db::now_ms(),
            kind,
            disk_ids,
            junk_categories,
            sched_days,
            sched_time,
        ],
    );
    db::log_event(&conn, "system", "info", &format!("Создано правило очистки «{name}» → {path}"), None);
    let disks = crate::disks::enumerate();
    match conn.query_row(&format!("SELECT {RULE_COLS} FROM CleanupRule WHERE id=?1"), [&id], |r| rule_dto(&disks, r)) {
        Ok(dto) => Json(dto).into_response(),
        Err(e) => err(&format!("Не удалось создать правило: {e}"), StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn api_rule_put(State(st): State<SharedState>, Path(id): Path<String>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let exists: bool = conn.query_row("SELECT 1 FROM CleanupRule WHERE id=?1", [&id], |_| Ok(true)).unwrap_or(false);
    if !exists {
        return not_found("Правило не найдено");
    }
    let mut sets: Vec<String> = Vec::new();
    let mut vals: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    let mut add = |sets: &mut Vec<String>, vals: &mut Vec<Box<dyn rusqlite::types::ToSql>>, col: &str, v: Box<dyn rusqlite::types::ToSql>| {
        sets.push(format!("{col}=?{}", vals.len() + 1));
        vals.push(v);
    };
    if let Some(v) = body.get("name").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "name", Box::new(v.trim().to_string()));
    }
    if let Some(v) = body.get("diskId") {
        let d: Option<String> = v.as_str().filter(|s| !s.is_empty()).map(String::from);
        add(&mut sets, &mut vals, "diskId", Box::new(d));
    }
    if let Some(v) = body.get("path").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "path", Box::new(v.trim().to_string()));
    }
    if let Some(v) = body.get("kind").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "kind", Box::new(v.to_string()));
    }
    if body.get("diskIds").is_some() {
        add(&mut sets, &mut vals, "diskIds", Box::new(json_list(&body, "diskIds")));
    }
    if body.get("junkCategories").is_some() {
        add(&mut sets, &mut vals, "junkCategories", Box::new(json_list(&body, "junkCategories")));
    }
    // расписание: дни недели и время («»/null — по интервалу)
    if let Some(v) = body.get("scheduleDays") {
        let days: Vec<i64> = v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).filter(|d| (0..7).contains(d)).collect()).unwrap_or_default();
        add(&mut sets, &mut vals, "scheduleDays", Box::new(serde_json::to_string(&days).unwrap_or_else(|_| "[]".into())));
    }
    if let Some(v) = body.get("scheduleTime") {
        let s = v.as_str().unwrap_or("").trim();
        let s = if s.is_empty() || crate::engine::parse_hm(s).is_some() { s.to_string() } else { String::new() };
        add(&mut sets, &mut vals, "scheduleTime", Box::new(s));
    }
    if let Some(v) = body.get("fileTypes").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "fileTypes", Box::new(if v.trim().is_empty() { "*".into() } else { v.trim().to_string() }));
    }
    for (col, key) in [("olderThanDays", "olderThanDays"), ("intervalHours", "intervalHours"), ("usagePercent", "usagePercent"), ("freeSpaceMb", "freeSpaceMb")] {
        if let Some(v) = body.get(key) {
            let n: Option<i64> = v.as_f64().map(|f| f as i64);
            add(&mut sets, &mut vals, col, Box::new(n));
        }
    }
    if let Some(v) = body.get("triggerType").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "triggerType", Box::new(v.to_string()));
    }
    if let Some(v) = body.get("includeSubfolders").and_then(|v| v.as_bool()) {
        add(&mut sets, &mut vals, "includeSubfolders", Box::new(v));
    }
    if let Some(v) = body.get("deleteEmptyFolders").and_then(|v| v.as_bool()) {
        add(&mut sets, &mut vals, "deleteEmptyFolders", Box::new(v));
    }
    if let Some(v) = body.get("enabled").and_then(|v| v.as_bool()) {
        add(&mut sets, &mut vals, "enabled", Box::new(v));
    }
    if !sets.is_empty() {
        let sql = format!("UPDATE CleanupRule SET {} WHERE id=?", sets.join(","));
        vals.push(Box::new(id.clone()));
        let _ = conn.execute(&sql, rusqlite::params_from_iter(vals.iter().map(|b| b.as_ref())));
    }
    Json(json!({ "ok": true, "id": id })).into_response()
}

async fn api_rule_delete(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let name: Option<String> = conn.query_row("SELECT name FROM CleanupRule WHERE id=?1", [&id], |r| r.get(0)).ok();
    let Some(name) = name else {
        return not_found("Правило не найдено");
    };
    let _ = conn.execute("DELETE FROM CleanupRule WHERE id=?1", [&id]);
    db::log_event(&conn, "system", "warning", &format!("Удалено правило очистки «{name}»"), None);
    Json(json!({ "ok": true })).into_response()
}

async fn api_rule_run(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::run_cleanup_rule(&conn, &id, "вручную из панели") {
        Some((freed, files)) => Json(json!({ "ok": true, "freedBytes": freed, "filesDeleted": files })).into_response(),
        None => not_found("Правило не найдено"),
    }
}

// ───────────────────────── /api/archive-rules ─────────────────────────

fn archive_dto(row: &rusqlite::Row) -> rusqlite::Result<ArchiveRuleDTO> {
    Ok(ArchiveRuleDTO {
        id: row.get(0)?,
        name: row.get(1)?,
        sourcePath: row.get(2)?,
        targetPath: row.get(3)?,
        fileTypes: row.get(4)?,
        dateSource: row.get(5)?,
        intervalHours: row.get(6)?,
        enabled: row.get(7)?,
        lastRunAt: row.get(8)?,
        lastRunResult: row.get(9)?,
        scheduleDays: serde_json::from_str(&row.get::<_, String>(10).unwrap_or_default()).unwrap_or_default(),
        scheduleTime: row.get(11)?,
    })
}

const ARCH_COLS: &str = "id,name,sourcePath,targetPath,fileTypes,dateSource,intervalHours,enabled,lastRunAt,lastRunResult,scheduleDays,scheduleTime";

async fn api_archive_get(State(st): State<SharedState>) -> Response {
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

async fn api_archive_post(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let t = |k: &str| body.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let (Some(name), Some(src), Some(dst)) = (t("name"), t("sourcePath"), t("targetPath")) else {
        return bad("Укажите название, источник и приёмник");
    };
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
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
    let _ = conn.execute(
        "INSERT INTO ArchiveRule(id,name,sourcePath,targetPath,fileTypes,dateSource,intervalHours,enabled,createdAt,scheduleDays,scheduleTime) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            id, name, src, dst,
            body.get("fileTypes").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("*"),
            if body.get("dateSource").and_then(|v| v.as_str()) == Some("moved") { "moved" } else { "created" },
            (body.get("intervalHours").and_then(|v| v.as_f64()).unwrap_or(24.0) as i64).max(1),
            body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
            db::now_ms(),
            serde_json::to_string(&arch_days).unwrap_or_else(|_| "[]".into()),
            arch_time,
        ],
    );
    db::log_event(&conn, "archive", "info", &format!("Создано правило архивации «{name}»: {src} → {dst}"), None);
    Json(json!({ "ok": true, "id": id })).into_response()
}

async fn api_archive_put(State(st): State<SharedState>, Path(id): Path<String>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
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
    if !sets.is_empty() {
        vals.push(Box::new(id.clone()));
        let sql = format!("UPDATE ArchiveRule SET {} WHERE id=?", sets.join(","));
        let _ = conn.execute(&sql, rusqlite::params_from_iter(vals.iter().map(|b| b.as_ref())));
    }
    Json(json!({ "ok": true, "id": id })).into_response()
}

async fn api_archive_delete(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let name: Option<String> = conn.query_row("SELECT name FROM ArchiveRule WHERE id=?1", [&id], |r| r.get(0)).ok();
    let Some(name) = name else {
        return not_found("Правило архивации не найдено");
    };
    let _ = conn.execute("DELETE FROM ArchiveRule WHERE id=?1", [&id]);
    db::log_event(&conn, "archive", "warning", &format!("Удалено правило архивации «{name}»"), None);
    Json(json!({ "ok": true })).into_response()
}

async fn api_archive_preview(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::archive_preview(&conn, &id) {
        Some((rule_name, gi, year, month, day, files, yi, mi, di, _dst)) => Json(ArchivePreviewDTO {
            ruleName: rule_name,
            globalIndex: gi,
            yearIndex: yi,
            monthIndex: mi,
            dayIndex: di,
            year,
            month,
            day,
            files,
        })
        .into_response(),
        None => not_found("Правило архивации не найдено"),
    }
}

async fn api_archive_run(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::archive_run(&conn, &id) {
        Some((count, bytes, ms, files, indexes)) => Json(json!({
            "ok": true, "movedCount": count, "movedBytes": bytes, "durationMs": ms,
            "files": files, "indexesCreated": indexes,
        }))
        .into_response(),
        None => not_found("Правило архивации не найдено"),
    }
}

// ───────────────────────── /api/duplicates ─────────────────────────

async fn api_dup_scan(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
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
    let total_wasted: i64 = groups.iter().map(|g| g.wasted).sum();
    let groups_json: Vec<Value> = groups
        .iter()
        .map(|g| {
            json!({
                "id": g.id,
                "hash": g.hash,
                "fileName": g.file_name,
                "files": g.files.iter().map(|(p, s, m)| json!({ "path": p, "size": s, "modifiedAt": m })).collect::<Vec<_>>(),
                "wastedBytes": g.wasted,
            })
        })
        .collect();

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

async fn api_dup_delete(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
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
    let disks = crate::disks::enumerate();
    let d = disk_id.and_then(|id| find_disk(&disks, id)).cloned();
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let freed = ops::delete_files(&paths);
    db::log_event(
        &conn,
        "duplicates",
        "success",
        &format!("Удалены дубликаты ({}): {} файлов, освобождено {}", d.as_ref().map(|d| d.target.clone()).unwrap_or_else(|| "несколько дисков".into()), paths.len(), ops::gb_label(freed)),
        Some(&format!(r#"{{"disk":"{}","freedBytes":{}}}"#, d.as_ref().map(|d| d.code.clone()).unwrap_or_default(), freed)),
    );
    Json(json!({ "freedBytes": freed, "deleted": paths.len() })).into_response()
}

// ───────────────────────── /api/index* ─────────────────────────

fn index_dto_for(conn: &rusqlite::Connection, d: &RealDisk) -> IndexDTO {
    let (enabled, watch, files, total, db_mb, last_scan, dur, status): (bool, bool, i64, i64, f64, Option<i64>, f64, String) = conn
        .query_row(
            "SELECT enabled,watchChanges,filesCount,totalBytes,dbSizeMb,lastScanAt,scanDurationSec,status FROM DiskIndex WHERE diskId=?1",
            [&d.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
        )
        .unwrap_or((false, false, 0, 0, 0.0, None, 0.0, "idle".into()));
    IndexDTO {
        diskId: d.id.clone(),
        diskName: d.name.clone(),
        diskTarget: d.target.clone(),
        diskKind: d.kind.clone(),
        enabled,
        watchChanges: watch,
        filesCount: files,
        totalBytes: total,
        dbSizeMb: db_mb,
        lastScanAt: last_scan,
        scanDurationSec: dur,
        status,
    }
}

async fn api_index_get(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let list: Vec<IndexDTO> = disks.iter().map(|d| index_dto_for(&conn, d)).collect();
    Json(list).into_response()
}

async fn api_index_put(State(st): State<SharedState>, Path(disk_id): Path<String>, body: Option<Json<Value>>) -> Response {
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

async fn api_index_scan(State(st): State<SharedState>, Path(disk_id): Path<String>) -> Response {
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

async fn api_index_reveal(body: Option<Json<Value>>) -> Response {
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

/// Нативный диалог выбора папки (кнопка «Обзор» у полей пути правил/архива).
/// Диалог блокирующий — выполняется в отдельном потоке, чтобы не замирал
/// async-рантайм; запрос живёт, пока пользователь не выберет папку или не закроет окно.
#[cfg(feature = "gui")]
async fn api_pick_folder() -> Response {
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_folder())
        .await
        .unwrap_or(None)
        .map(|p| p.display().to_string());
    Json(json!({ "path": picked })).into_response()
}

/// В сборке без интерфейса нативных диалогов нет.
#[cfg(not(feature = "gui"))]
async fn api_pick_folder() -> Response {
    err("выбор папки недоступен в этом режиме", StatusCode::SERVICE_UNAVAILABLE)
}

/// Самообновление: скачать установщик из последнего GitHub-релиза и запустить
/// его тихо. Установщик (NSIS-хуки) сам закроет программу, поставит новую
/// версию и запустит её. Долгая операция — в отдельном потоке.
async fn api_update_install() -> Response {
    let result = tokio::task::spawn_blocking(|| crate::update::download_and_launch())
        .await
        .unwrap_or_else(|e| Err(format!("поток загрузки: {e}")));
    match result {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => bad(&e),
    }
}

/// Открыть внешнюю ссылку в браузере по умолчанию. Разрешены только адреса
/// проекта на GitHub (кнопки «О программе»: репозиторий, релизы, звезда).
async fn api_open_url(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    let allowed = url.starts_with("https://github.com/suzcuaru/DiskWarden") || url == "https://github.com/suzcuaru";
    if !allowed {
        return bad("Открывать разрешено только страницы проекта на GitHub");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // пустой заголовок окна после start — чтобы кавычки URL не съел parsing
        if std::process::Command::new("cmd").args(["/C", "start", "", &url]).creation_flags(CREATE_NO_WINDOW).spawn().is_err() {
            return bad("Не удалось открыть браузер");
        }
    }
    #[cfg(not(windows))]
    {
        if std::process::Command::new("xdg-open").arg(&url).spawn().is_err() {
            return bad("Не удалось открыть браузер");
        }
    }
    Json(json!({ "ok": true })).into_response()
}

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
async fn api_space_scan(State(_st): State<SharedState>, body: Option<Json<Value>>) -> Response {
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
async fn api_space_progress(Query(q): Query<HashMap<String, String>>) -> Response {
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
async fn api_space_cancel(body: Option<Json<Value>>) -> Response {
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
async fn api_space_list(Query(q): Query<HashMap<String, String>>) -> Response {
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
async fn api_space_delete(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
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

async fn api_index_search(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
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

// ───────────────────────── /api/logs ─────────────────────────

async fn api_logs_get(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let from = q.get("from").and_then(|v| v.parse::<i64>().ok());
    let to = q.get("to").and_then(|v| v.parse::<i64>().ok());
    let category = q.get("category").filter(|s| s.as_str() != "all" && !s.is_empty());
    let severity = q.get("severity").filter(|s| s.as_str() != "all" && !s.is_empty());
    let search = q.get("q").filter(|s| !s.is_empty());
    let limit: i64 = q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(200).clamp(10, 500);

    let mut sql = String::from("SELECT id,category,severity,message,details,createdAt FROM EventLog WHERE 1=1");
    if from.is_some() {
        sql.push_str(" AND createdAt>=? ");
    }
    if to.is_some() {
        sql.push_str(" AND createdAt<=?");
    }
    if category.is_some() {
        sql.push_str(" AND category=?");
    }
    if severity.is_some() {
        sql.push_str(" AND severity=?");
    }
    if search.is_some() {
        sql.push_str(" AND message LIKE ?");
    }
    sql.push_str(" ORDER BY createdAt DESC LIMIT ?");
    sql = sql.replace("? ", "?");

    let mut stmt = conn.prepare(&sql).unwrap();
    let mut vals: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    if let Some(f) = from { vals.push(Box::new(f)); }
    if let Some(t) = to { vals.push(Box::new(t)); }
    if let Some(c) = category { vals.push(Box::new(c.clone())); }
    if let Some(s) = severity { vals.push(Box::new(s.clone())); }
    if let Some(s) = search { vals.push(Box::new(format!("%{s}%"))); }
    vals.push(Box::new(limit));

    let logs: Vec<LogDTO> = stmt
        .query_map(rusqlite::params_from_iter(vals.iter().map(|b| b.as_ref())), |r| {
            Ok(LogDTO {
                id: r.get(0)?,
                category: r.get(1)?,
                severity: r.get(2)?,
                message: r.get(3)?,
                details: r.get(4)?,
                createdAt: r.get(5)?,
            })
        })
        .unwrap()
        .flatten()
        .collect();
    let total = logs.len();
    Json(json!({ "logs": logs, "total": total })).into_response()
}

async fn api_logs_delete(State(st): State<SharedState>) -> Response {
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let deleted = conn.execute("DELETE FROM EventLog", []).unwrap_or(0) as i64;
    db::log_event(&conn, "system", "info", &format!("Журнал очищен вручную — удалено {deleted} записей"), None);
    Json(json!({ "ok": true, "deleted": deleted })).into_response()
}

async fn api_logs_export(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let format = q.get("format").map(|s| s.to_lowercase()).unwrap_or_else(|| "md".into());
    let from = q.get("from").and_then(|v| v.parse::<i64>().ok());
    let to = q.get("to").and_then(|v| v.parse::<i64>().ok());

    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let mut sql = String::from("SELECT createdAt,category,severity,message,details FROM EventLog WHERE 1=1");
    if from.is_some() {
        sql.push_str(" AND createdAt>=?");
    }
    if to.is_some() {
        sql.push_str(" AND createdAt<=?");
    }
    sql.push_str(" ORDER BY createdAt ASC");
    sql = sql.replace("? ", "?");

    let mut stmt = conn.prepare(&sql).unwrap();
    let mut vals: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    if let Some(f) = from { vals.push(Box::new(f)); }
    if let Some(t) = to { vals.push(Box::new(t)); }

    let rows: Vec<(i64, String, String, String, Option<String>)> = stmt
        .query_map(rusqlite::params_from_iter(vals.iter().map(|b| b.as_ref())), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .flatten()
        .collect();

    let stamp = chrono::Local::now().format("%Y-%m-%d-%H-%M-%S");
    if format == "json" {
        let events: Vec<Value> = rows
            .iter()
            .map(|(ts, cat, sev, msg, det)| {
                json!({
                    "createdAt": chrono::DateTime::<chrono::Utc>::from_timestamp_millis(*ts).map(|d| d.to_rfc3339()),
                    "category": cat, "severity": sev, "message": msg,
                    "details": det.as_deref().and_then(|d| serde_json::from_str::<Value>(d).ok()),
                })
            })
            .collect();
        let payload = json!({
            "exportedAt": chrono::Utc::now().to_rfc3339(),
            "app": "DiskWarden", "version": VERSION,
            "range": { "from": q.get("from"), "to": q.get("to") },
            "count": rows.len(), "events": events,
        });
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, "application/json; charset=utf-8".parse().unwrap());
        headers.insert(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"diskwarden-log-{stamp}.json\"").parse().unwrap(),
        );
        return (headers, serde_json::to_string_pretty(&payload).unwrap()).into_response();
    }

    let md_rows: Vec<(i64, String, String, String)> = rows
        .iter()
        .map(|(ts, c, s, m, _)| (*ts, c.clone(), s.clone(), m.clone()))
        .collect();
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "text/markdown; charset=utf-8".parse().unwrap());
    headers.insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"diskwarden-log-{stamp}.md\"").parse().unwrap(),
    );
    (headers, ops::logs_to_md(&md_rows)).into_response()
}

// ───────────────────────── /api/admin/reset ─────────────────────────

/// Показать главное окно (и открыть вкладку) — вызывается панелью трея.
async fn api_app_open(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let get = |k: &str| body.as_ref().and_then(|b| b.get(k)).and_then(|v| v.as_str()).map(|s| s.to_string());
    let section = get("section");
    let disk = get("diskCode");
    #[cfg(feature = "gui")]
    if let Some(app) = &st.app {
        crate::show_window_for(app, section.as_deref(), disk.as_deref());
        return (StatusCode::NO_CONTENT).into_response();
    }
    #[cfg(not(feature = "gui"))]
    let _ = (section, disk);
    err("приложение недоступно", StatusCode::SERVICE_UNAVAILABLE)
}

/// Текущая скорость чтения/записи тома (живой график во вкладке диска).
async fn api_disk_activity(Path(id): Path<String>) -> Response {
    let d = crate::disks::enumerate().into_iter().find(|d| d.id == id);
    let Some(d) = d else {
        return not_found("Диск не найден");
    };
    if d.kind != "local" {
        return (StatusCode::OK, Json(json!({ "points": [] }))).into_response();
    }
    let points = crate::activity::points_for(&d.code.to_uppercase());
    (StatusCode::OK, Json(json!({ "points": points }))).into_response()
}

/// Управление главным окном из шапки (она же строка заголовка):
/// {"action": "minimize" | "maximize" | "close" | "drag"}.
#[cfg(feature = "gui")]
async fn api_app_window(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let action = body.as_ref().and_then(|b| b.get("action")).and_then(|v| v.as_str()).unwrap_or("");
    let Some(app) = &st.app else { return err("приложение недоступно", StatusCode::SERVICE_UNAVAILABLE) };
    let Some(w) = app.get_webview_window("main") else { return err("окно недоступно", StatusCode::NOT_FOUND) };
    let r = match action {
        "minimize" => w.minimize(),
        "maximize" => {
            if w.is_maximized().unwrap_or(false) { w.unmaximize() } else { w.maximize() }
        }
        "close" => w.close(),
        "drag" => w.start_dragging(),
        _ => return err("неизвестное действие", StatusCode::BAD_REQUEST),
    };
    match r {
        Ok(()) => (StatusCode::NO_CONTENT).into_response(),
        Err(e) => err(&e.to_string(), StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// В сборке без интерфейса окна нет.
#[cfg(not(feature = "gui"))]
async fn api_app_window(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let _ = (st, body);
    err("окна нет в этом режиме", StatusCode::SERVICE_UNAVAILABLE)
}

/// Завершить работу приложения.
async fn api_app_exit(State(st): State<SharedState>) -> Response {
    #[cfg(feature = "gui")]
    if let Some(app) = &st.app {
        crate::EXITING.store(true, std::sync::atomic::Ordering::SeqCst);
        app.exit(0);
        return (StatusCode::NO_CONTENT).into_response();
    }
    err("приложение недоступно", StatusCode::SERVICE_UNAVAILABLE)
}

/// Скрыть всплывающее окно трея: {"window": "hover" | "panel"}.
async fn api_tray_hide(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    #[cfg(all(windows, feature = "gui"))]
    if let Some(app) = &st.app {
        match body.as_ref().and_then(|b| b.get("window")).and_then(|v| v.as_str()) {
            _ => crate::tray_panel::hide_panel(app),
        }
    }
    #[cfg(not(all(windows, feature = "gui")))]
    let _ = (st, body);
    (StatusCode::NO_CONTENT).into_response()
}

async fn api_admin_reset(State(st): State<SharedState>) -> Response {
    let mut conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    for t in ["DiskHistory", "DiskIndex", "IndexedFile", "CleanupRule", "ArchiveRule", "EventLog", "AppSetting"] {
        let _ = conn.execute(&format!("DELETE FROM {t}"), []);
    }
    db::set_setting(&conn, "engineStartedAt", &db::now_ms().to_string());
    db::log_event(&conn, "system", "info", "Данные приложения сброшены — диски определяются заново с системы", None);
    Json(json!({ "ok": true })).into_response()
}

async fn api_root() -> Response {
    Json(json!({ "message": "Hello, world!" })).into_response()
}

// ───────────────────────── маршрутизатор + статика ─────────────────────────

pub fn router(state: SharedState) -> Router {
    let api = Router::new()
        .route("/", get(api_root))
        .route("/state", get(api_state))
        .route("/disks/{id}", get(api_disk_details))
        .route("/disks/{id}/activity", get(api_disk_activity))
        .route("/settings", get(api_settings_get).put(api_settings_put))
        .route("/junk/categories", get(api_junk_categories))
        .route("/cleanup/scan", post(api_cleanup_scan))
        .route("/cleanup/run", post(api_cleanup_run))
        .route("/cleanup/quick", post(api_cleanup_quick))
        .route("/rules", get(api_rules_get).post(api_rules_post))
        .route("/rules/{id}", put(api_rule_put).delete(api_rule_delete))
        .route("/rules/{id}/run", post(api_rule_run))
        .route("/archive-rules", get(api_archive_get).post(api_archive_post))
        .route("/archive-rules/{id}", put(api_archive_put).delete(api_archive_delete))
        .route("/archive-rules/{id}/preview", get(api_archive_preview))
        .route("/archive-rules/{id}/run", post(api_archive_run))
        .route("/duplicates/scan", post(api_dup_scan))
        .route("/duplicates/delete", post(api_dup_delete))
        .route("/index", get(api_index_get))
        .route("/index/search", get(api_index_search))
        .route("/index/reveal", post(api_index_reveal))
        .route("/pick-folder", post(api_pick_folder))
        .route("/open-url", post(api_open_url))
        .route("/update/install", post(api_update_install))
        .route("/space/scan", post(api_space_scan))
        .route("/space/progress", get(api_space_progress))
        .route("/space/cancel", post(api_space_cancel))
        .route("/space/list", get(api_space_list))
        .route("/space/delete", post(api_space_delete))
        .route("/index/{disk_id}", put(api_index_put))
        .route("/index/{disk_id}/scan", post(api_index_scan))
        .route("/logs", get(api_logs_get).delete(api_logs_delete))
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

    // статика UI (Next.js export) с fallback на index.html
    let serve = ServeDir::new(&state.ui_dir)
        .not_found_service(ServeFile::new(state.ui_dir.join("index.html")));

    Router::new()
        .nest("/api", api)
        .fallback_service(serve)
        .layer(axum::middleware::from_fn_with_state(state.clone(), gate))
        .with_state(state)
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
    let app = router(state);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await;
    });
    tokio::spawn(async move {
        let _ = handle.await;
    });
    Ok(port)
}
