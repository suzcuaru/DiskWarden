// Настройки, локали, утилиты ОС: выбор папки, самообновление, внешние ссылки,
// управление окном и завершение приложения.

use crate::db;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{json, Value};

#[cfg(feature = "gui")]
use tauri::Manager;

use super::dto::settings_dto;
use super::{Access, bad, err, not_found, SharedState};
// ───────────────────────── /api/settings ─────────────────────────

pub(crate) async fn api_settings_get(State(st): State<SharedState>, Extension(access): Extension<Access>) -> Response {
    Json(settings_dto(&st, access == Access::Full)).into_response()
}

/// Экспорт текущих настроек в JSON по схеме установщика (docs/SERVER-INSTALL.md):
/// файл можно скормить мастеру серверной установки (install-config.json).
/// Пароль не экспортируется (хранится только хэш), ключ API — экспортируется.
pub(crate) async fn api_settings_export(State(st): State<SharedState>, Extension(access): Extension<Access>) -> Response {
    if access != Access::Full {
        return err("экспорт настроек требует полного доступа (пароль)", StatusCode::FORBIDDEN);
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let s = db::get_settings(&conn);
    Json(json!({
        "webEnabled": s.web_enabled,
        "lanAccess": s.lanAccess,
        "webPort": s.webPort,
        "localApiEnabled": s.local_api_enabled,
        "mcpEnabled": s.mcp_enabled,
            "mcpReadOnly": s.mcp_read_only,
        "apiEnabled": s.apiEnabled,
        "apiKey": s.apiKey,
        "dwmServer": s.dwm_server,
        "dwmPort": s.dwm_port,
        "webWhitelist": s.web_whitelist,
        "webLogin": s.webLogin,
        "autoAnalysisEnabled": s.auto_analysis_enabled,
        "autoAnalysisMinChangeGb": s.auto_analysis_min_change_gb,
        "autoAnalysisMaxLoadPercent": s.auto_analysis_max_load_percent,
        "llmTagsEnabled": s.llm_tags_enabled,
        "updateFolder": s.update_folder,
    }))
    .into_response()
}

pub(crate) async fn api_settings_put(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let b = |k: &str| body.get(k).and_then(|v| v.as_bool());
    let n = |k: &str| body.get(k).and_then(|v| v.as_f64());
    // Настройка autostart хранится здесь; саму задачу планировщика создаёт
    // КЛИЕНТ (autostart.rs при старте и из меню трея) — она живёт в сессии
    // пользователя и ведёт на его exe. Служба (LocalSystem) задачу не создаёт.
    if let Some(v) = b("autostart") {
        db::set_setting(&conn, "autostart", &v.to_string());
    }
    if let Some(v) = b("startMinimized") { db::set_setting(&conn, "startMinimized", &v.to_string()); }
    if let Some(v) = b("confirmCleanup") { db::set_setting(&conn, "confirmCleanup", &v.to_string()); }
    if let Some(v) = b("animationsEnabled") { db::set_setting(&conn, "animationsEnabled", &v.to_string()); }
    if let Some(v) = b("rulesPaused") { db::set_setting(&conn, "rulesPaused", &v.to_string()); }
    if let Some(v) = b("watchNetworkChanges") { db::set_setting(&conn, "watchNetworkChanges", &v.to_string()); }
    if let Some(v) = b("notifyProblems") { db::set_setting(&conn, "notifyProblems", &v.to_string()); }
    if let Some(v) = b("notifyRules") { db::set_setting(&conn, "notifyRules", &v.to_string()); }
    if let Some(v) = b("notifyCritTemp") { db::set_setting(&conn, "notifyCritTemp", &v.to_string()); }
    if let Some(v) = b("notifyFreeSpace") { db::set_setting(&conn, "notifyFreeSpace", &v.to_string()); }
    if let Some(v) = n("logRetentionDays") { db::set_setting(&conn, "logRetentionDays", &v.round().clamp(1.0, 365.0).to_string()); }
    if let Some(v) = n("historyIntervalMin") { db::set_setting(&conn, "historyIntervalMin", &v.round().clamp(2.0, 60.0).to_string()); }
    // пороги занятости для шкалы интерфейса (жёлтый/красный) и состав дисков панели трея
    if let Some(v) = n("usageWarnPercent") { db::set_setting(&conn, "usageWarnPercent", &(v.round().clamp(5.0, 95.0) as i64).to_string()); }
    if let Some(v) = n("usageCritPercent") { db::set_setting(&conn, "usageCritPercent", &(v.round().clamp(6.0, 100.0) as i64).to_string()); }
    if let Some(v) = body.get("trayDisksMode").and_then(|x| x.as_str()) {
        db::set_setting(&conn, "trayDisksMode", if v == "issues" { "issues" } else { "all" });
    }
    // обновления и обслуживание базы
    if let Some(v) = b("autoAnalysisEnabled") {
        db::set_setting(&conn, "autoAnalysisEnabled", &v.to_string());
    }
    if let Some(v) = n("autoAnalysisMinChangeGb") {
        db::set_setting(&conn, "autoAnalysisMinChangeGb", &v.to_string());
    }
    if let Some(v) = b("llmTagsEnabled") {
        db::set_setting(&conn, "llmTagsEnabled", &v.to_string());
    }
    if let Some(v) = n("autoAnalysisMaxLoadPercent") {
        db::set_setting(&conn, "autoAnalysisMaxLoadPercent", &v.to_string());
    }
    if let Some(v) = b("autoUpdateCheck") { db::set_setting(&conn, "autoUpdateCheck", &v.to_string()); }
    if let Some(v) = body.get("updateFolder").and_then(|x| x.as_str()) { db::set_setting(&conn, "updateFolder", v.trim()); }
    if let Some(v) = b("backupAuto") { db::set_setting(&conn, "backupAuto", &v.to_string()); }
    if let Some(v) = body.get("backupFreq").and_then(|x| x.as_str()) {
        let v = if v == "weekly" { "weekly" } else { "daily" };
        db::set_setting(&conn, "backupFreq", &v);
    }
    if let Some(v) = n("backupDay") { db::set_setting(&conn, "backupDay", &(v.round().clamp(0.0, 6.0) as i64).to_string()); }
    if let Some(v) = body.get("backupTime").and_then(|x| x.as_str()) {
        if let Some((h, m)) = crate::engine::parse_hm(v) {
            db::set_setting(&conn, "backupTime", &format!("{h:02}:{m:02}"));
        }
    }
    if let Some(v) = n("backupKeep") { db::set_setting(&conn, "backupKeep", &(v.round().clamp(1.0, 60.0) as i64).to_string()); }
    if let Some(v) = n("historyDays") { db::set_setting(&conn, "historyDays", &(v.round().clamp(7.0, 365.0) as i64).to_string()); }
    if let Some(v) = b("keepPreviousYear") {
        db::set_setting(&conn, "keepPreviousYear", &v.to_string());
        // выключили хранение прошлого года — сразу убираем дневные сводки старше текущего года
        if !v {
            crate::maintenance::prune_daily(&conn, db::now_ms());
        }
    }
    if let Some(v) = b("dbCompactAuto") { db::set_setting(&conn, "dbCompactAuto", &v.to_string()); }
    if let Some(v) = n("dbCompactMb") { db::set_setting(&conn, "dbCompactMb", &(v.round().clamp(10.0, 1_000_000.0) as i64).to_string()); }
    // периоды опроса метрик: сохраняем и сразу применяем к фоновым потокам
    if let Some(v) = n("pollActivitySec") {
        let v = v.round().clamp(1.0, 120.0) as u64;
        db::set_setting(&conn, "pollActivitySec", &v.to_string());
        crate::activity::set_interval(v);
    }
    // фоновая служба: сбор данных при закрытом приложении и экономные интервалы
    if let Some(v) = b("serviceBackground") {
        db::set_setting(&conn, "serviceBackground", &v.to_string());
        crate::presence::set_background(v);
        // тип запуска (авто/по требованию) меняет сама служба — у неё есть права
        let _ = crate::svcctl::set_start_type(v);
    }
    if let Some(v) = n("serviceIdleActivitySec") {
        let v = v.round().clamp(5.0, 900.0) as u64;
        db::set_setting(&conn, "serviceIdleActivitySec", &v.to_string());
        crate::activity::set_idle_interval(v);
    }
    if let Some(v) = n("serviceIdleHistoryMin") {
        let v = v.round().clamp(5.0, 180.0);
        db::set_setting(&conn, "serviceIdleHistoryMin", &v.to_string());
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
    // простой локальный API (п.3.2): localhost без пароля, пока включён
    if let Some(v) = b("localApiEnabled") { db::set_setting(&conn, "localApiEnabled", &v.to_string()); }
    // MCP-сервер (п.3.3): отдельный ручной переключатель
    if let Some(v) = b("mcpEnabled") { db::set_setting(&conn, "mcpEnabled", &v.to_string()); }
            if let Some(v) = b("mcpReadOnly") {
                db::set_setting(&conn, "mcpReadOnly", &v.to_string());
            }
    // веб-интерфейс целиком (п.4): false = headless «только DWM»
    if let Some(v) = b("webEnabled") { db::set_setting(&conn, "webEnabled", &v.to_string()); }
    // белый список IP веб-доступа (п.3.4): массив строк "IP" или "IP/маска";
    // пустой массив = доступ из сети не ограничен адресом (пароль остаётся)
    if let Some(list) = body.get("webWhitelist").and_then(|v| v.as_array()) {
        let mut entries: Vec<String> = list
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        for e in &entries {
            if !crate::webaccess::valid_whitelist_entry(e) {
                drop(conn);
                return bad(&format!("Неверный адрес в белом списке: «{e}» — ждётся IP вида 192.168.1.5 или подсеть 10.0.0.0/24"));
            }
        }
        entries.sort();
        entries.dedup();
        db::set_setting(&conn, "webWhitelist", &serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into()));
    }
    // сервер DWM: приложению достаточно адреса — связь держит служба
    if let Some(v) = body.get("dwmServer").and_then(|v| v.as_str()) {
        let v = v.trim();
        db::set_setting(&conn, "dwmServer", v);
        db::set_setting(&conn, "dwmStatus", if v.is_empty() { "not_configured" } else { "connecting" });
    }
    if let Some(v) = n("dwmPort") { db::set_setting(&conn, "dwmPort", &v.round().clamp(1.0, 65535.0).to_string()); }
    // логин веб-панели: до сих пор значение молча игнорировалось и
    // логин всегда оставался заводским admin
    if let Some(v) = body.get("webLogin").and_then(|v| v.as_str()) {
        let v = v.trim();
        if !v.is_empty() {
            db::set_setting(&conn, "webLogin", v);
        }
    }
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
    let lan = db::get_settings(&conn).lanAccess;
    drop(conn);
    // доступ из сети открывает порт в брандмауэре
    if let Ok(exe) = std::env::current_exe() {
        let port = st.port.load(std::sync::atomic::Ordering::SeqCst);
        let _ = crate::webaccess::set_firewall_rule(&exe, port, lan);
    }
    Json(settings_dto(&st, true)).into_response()
}
/// Настройка языка и список доступных языков (встроенные + файлы из папки locales).
pub(crate) async fn api_locales(State(st): State<SharedState>) -> Response {
    let s = settings_dto(&st, true);
    let locales: Vec<Value> = crate::webaccess::list_locales()
        .into_iter()
        .map(|(code, name, built_in)| json!({ "code": code, "name": name, "builtIn": built_in }))
        .collect();
    Json(json!({ "language": s.language, "locales": locales })).into_response()
}

/// Словарь пользовательского языка — содержимое файла.
pub(crate) async fn api_locale_dict(Path(code): Path<String>) -> Response {
    match crate::webaccess::read_locale(&code) {
        Some(txt) => (
            [(header::CONTENT_TYPE, header::HeaderValue::from_static("application/json; charset=utf-8"))],
            txt,
        )
            .into_response(),
        None => not_found("Язык не найден"),
    }
}
/// Нативный диалог выбора папки (кнопка «Обзор» у полей пути правил/архива).
/// Диалог блокирующий — выполняется в отдельном потоке, чтобы не замирал
/// async-рантайм; запрос живёт, пока пользователь не выберет папку или не закроет окно.
#[cfg(feature = "gui")]
pub(crate) async fn api_pick_folder() -> Response {
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_folder())
        .await
        .unwrap_or(None)
        .map(|p| p.display().to_string());
    Json(json!({ "path": picked })).into_response()
}

/// В сборке без интерфейса нативных диалогов нет.
#[cfg(not(feature = "gui"))]
pub(crate) async fn api_pick_folder() -> Response {
    err("выбор папки недоступен в этом режиме", StatusCode::SERVICE_UNAVAILABLE)
}

/// Нативный диалог выбора файла (установка OCR-пака из ZIP).
/// Как и выбор папки — блокирующий, в отдельном потоке.
#[cfg(feature = "gui")]
pub(crate) async fn api_pick_file() -> Response {
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_file())
        .await
        .unwrap_or(None)
        .map(|p| p.display().to_string());
    Json(json!({ "path": picked })).into_response()
}

/// В сборке без интерфейса нативных диалогов нет.
#[cfg(not(feature = "gui"))]
pub(crate) async fn api_pick_file() -> Response {
    err("выбор файла недоступен в этом режиме", StatusCode::SERVICE_UNAVAILABLE)
}

/// Самообновление: скачать установщик из последнего GitHub-релиза и запустить
/// его тихо. Установщик (NSIS-хуки) сам закроет программу, поставит новую
/// версию и запустит её. Долгая операция — в отдельном потоке.
pub(crate) async fn api_update_install() -> Response {
    // скачивание идёт в фоне, прогресс — GET /api/update/status
    match crate::update::start_download_and_launch() {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => bad(&e),
    }
}

/// Состояние обновления для индикатора в футере: последняя проверка (кэш,
/// без сети; при истёкшем кэше проверка уходит в фон) + ход установки.
pub(crate) async fn api_update_status() -> Response {
    let info = crate::update::check_in_background();
    let prog = crate::update::progress();
    Json(json!({
        "available": info.as_ref().map(|i| i.available).unwrap_or(false),
        "tag": info.map(|i| i.tag).unwrap_or_default(),
        "progress": prog,
    }))
    .into_response()
}

/// Проверка обновлений: последний релиз GitHub против текущей версии ядра.
/// Зеркала и кэш (авто-режим) — в update.rs. Сетевая операция — в отдельном потоке.
pub(crate) async fn api_update_check() -> Response {
    let info = tokio::task::spawn_blocking(|| crate::update::check_latest(false))
        .await
        .unwrap_or_else(|e| Err(format!("поток проверки: {e}")));
    match info {
        Ok(info) => Json(info).into_response(),
        Err(e) => bad(&e),
    }
}

/// Открыть внешнюю ссылку в браузере по умолчанию. Разрешены только адреса
/// проекта на GitHub (кнопки «О программе»: репозиторий, релизы, звезда).
pub(crate) async fn api_open_url(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    let allowed = url.starts_with("https://github.com/suzcuaru/DiskWarden")
        || url.starts_with("https://github.com/sponsors/suzcuaru")
        || url == "https://github.com/suzcuaru";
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
/// Показать главное окно (и открыть вкладку) — вызывается панелью трея.
pub(crate) async fn api_app_open(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let get = |k: &str| body.as_ref().and_then(|b| b.get(k)).and_then(|v| v.as_str()).map(|s| s.to_string());
    let section = get("section");
    let disk = get("diskCode");
    #[cfg(feature = "gui")]
    if let Some(app) = &st.app {
        crate::show_window_for(app, section.as_deref(), disk.as_deref());
        return (StatusCode::NO_CONTENT).into_response();
    }
    #[cfg(not(feature = "gui"))]
    let _ = (st, section, disk);
    err("приложение недоступно", StatusCode::SERVICE_UNAVAILABLE)
}
/// Управление главным окном из шапки (она же строка заголовка):
/// {"action": "minimize" | "maximize" | "close" | "drag"}.
#[cfg(feature = "gui")]
pub(crate) async fn api_app_window(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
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
pub(crate) async fn api_app_window(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let _ = (st, body);
    err("окна нет в этом режиме", StatusCode::SERVICE_UNAVAILABLE)
}

/// Завершить работу приложения.
pub(crate) async fn api_app_exit(State(st): State<SharedState>) -> Response {
    #[cfg(feature = "gui")]
    if let Some(app) = &st.app {
        crate::EXITING.store(true, std::sync::atomic::Ordering::SeqCst);
        app.exit(0);
        return (StatusCode::NO_CONTENT).into_response();
    }
    #[cfg(not(feature = "gui"))]
    let _ = st;
    err("приложение недоступно", StatusCode::SERVICE_UNAVAILABLE)
}

/// Скрыть всплывающее окно трея: {"window": "hover" | "panel"}.
pub(crate) async fn api_tray_hide(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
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
/// Состояние службы Windows «Служба DiskWarden» (вкладка настроек «Служба»).
pub(crate) async fn api_service_status() -> Response {
    Json(crate::svcctl::status()).into_response()
}

/// Перезапустить службу. Служба не может перезапустить сама себя: отвечаем 202
/// и запускаем процесс-помощник `--restart-service` — он остановит службу
/// и поднимет её снова.
pub(crate) async fn api_service_restart() -> Response {
    let ok = crate::svcctl::spawn_restart_helper();
    (StatusCode::ACCEPTED, Json(json!({ "ok": ok }))).into_response()
}

pub(crate) async fn api_root() -> Response {
    Json(json!({ "message": "Hello, world!" })).into_response()
}

// ───────────────────────── EnableLinkedConnections ─────────────────────────
// Повышенные процессы (релизный клиент — администратор) по умолчанию не видят
// сетевые диски пользователя («net use» живёт в его logon-сессии). Политика
// EnableLinkedConnections объединяет токены — диски и диалоги выбора папки
// начинают их видеть. HKLM, нужны права администратора на запись.

const LNK_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
const LNK_VAL: &str = "EnableLinkedConnections";

fn reg_output(args: &[&str]) -> Result<String, String> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("reg")
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| format!("reg: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        return Err(text.trim().to_string());
    }
    Ok(text)
}

fn linked_connections_enabled() -> bool {
    reg_output(&["query", LNK_KEY, "/v", LNK_VAL])
        .map(|t| t.contains("0x1"))
        .unwrap_or(false)
}

/// GET /api/net/linked → { enabled } — включена ли политика EnableLinkedConnections.
pub(crate) async fn api_net_linked() -> Response {
    Json(json!({ "enabled": linked_connections_enabled() })).into_response()
}

/// POST /api/net/linked { enabled } — включить/выключить политику (HKLM, нужны админ-права).
pub(crate) async fn api_net_linked_set(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let Some(on) = body.get("enabled").and_then(|v| v.as_bool()) else {
        return bad("Укажите enabled: true|false");
    };
    let res = if on {
        reg_output(&["add", LNK_KEY, "/v", LNK_VAL, "/t", "REG_DWORD", "/d", "1", "/f"])
    } else {
        reg_output(&["delete", LNK_KEY, "/v", LNK_VAL, "/f"])
    };
    if let Err(e) = res {
        let denied = e.contains("denied") || e.contains("Отказано");
        let msg = if denied {
            "Не удалось изменить политику — нужны права администратора (перезапустите приложение от администратора)".to_string()
        } else {
            format!("Не удалось изменить политику: {e}")
        };
        return bad(&msg);
    }
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        db::log_event(&conn, "system", "info", &format!("Политика EnableLinkedConnections: {}", if on { "включена" } else { "выключена" }), None);
    }
    Json(json!({ "ok": true, "enabled": on })).into_response()
}


/// Сохранённые учётные данные сетевых серверов (без паролей).
pub(crate) async fn api_net_creds_get() -> Response {
    Json(json!({ "list": crate::netcreds::list() })).into_response()
}

/// Добавить/обновить учётные данные сервера (с проверкой подключения).
pub(crate) async fn api_net_creds_set(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let host = body.get("host").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let user = body.get("user").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let test = body.get("test").and_then(|v| v.as_bool()).unwrap_or(true);
    match crate::netcreds::store(&host, &user, &password, test) {
        Ok(warning) => Json(json!({ "ok": true, "warning": warning })).into_response(),
        Err(e) => bad(&e),
    }
}

/// Удалить учётные данные сервера.
pub(crate) async fn api_net_creds_del(body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    // сервер может быть пустым — это запись «без сервера» (запасная)
    let Some(host) = body.get("host").and_then(|v| v.as_str()) else {
        return bad("Сервер не указан");
    };
    crate::netcreds::remove(host);
    Json(json!({ "ok": true })).into_response()
}
