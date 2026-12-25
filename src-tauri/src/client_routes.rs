// Маршруты, которые тонкий клиент обрабатывает САМ, не пересылая в службу:
// они управляют окном, треем и нативными диалогами — служба о них не знает.
// Семантика 1:1 с прежними routes/system.rs (те же пути, тела и коды ответов).

use std::sync::Mutex;
use tauri::http::{Request, Response};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

/// Дескриптор приложения для обработчика протокола (ставится в setup).
static APP: Mutex<Option<tauri::AppHandle>> = Mutex::new(None);

pub fn set_app(app: tauri::AppHandle) {
    *APP.lock().unwrap_or_else(|p| p.into_inner()) = Some(app);
}

fn app() -> Option<tauri::AppHandle> {
    APP.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Доступ к дескриптору приложения из других модулей клиента (перекраска окон).
pub(crate) fn app_handle() -> Option<tauri::AppHandle> {
    app()
}

fn json(status: u16, body: String) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .header("Access-Control-Allow-Origin", "*")
        .body(body.into_bytes())
        .unwrap()
}

fn no_content() -> Response<Vec<u8>> {
    Response::builder().status(204).header("Access-Control-Allow-Origin", "*").body(Vec::new()).unwrap()
}

fn err(status: u16, msg: &str) -> Response<Vec<u8>> {
    json(status, serde_json::json!({ "error": msg }).to_string())
}

/// Обработать локальный (клиентский) маршрут. None — путь не наш, идёт в службу.
pub fn handle_local(path: &str, req: &Request<Vec<u8>>) -> Option<Response<Vec<u8>>> {
    // отсекаем query
    let route = path.split('?').next().unwrap_or(path);
    match route {
        "/api/app/open" => Some(api_app_open(req.body())),
        "/api/app/window" => Some(api_app_window(req.body())),
        "/api/app/exit" => Some(api_app_exit()),
        "/api/tray/hide" => Some(api_tray_hide()),
        "/api/pick-folder" => Some(api_pick_folder()),
        "/api/pick-file" => Some(api_pick_file()),
        "/api/app/space" => Some(api_app_space(req.body())),
        "/api/app/cleanup" => Some(api_app_cleanup(req.body())),
        "/api/open-url" => Some(api_open_url(req.body())),
        // Служба Windows: состояние и управление — локально, через SCM. Когда
        // служба остановлена, её API недоступно, поэтому эти маршруты не идут в пайп.
        "/api/service/status" => Some(api_service_status()),
        "/api/service/start" => Some(api_service_start()),
        "/api/service/restart" => Some(api_service_restart()),
        // интерфейс сообщил, какая тема реально показана — подложка окон перекрашивается
        "/api/app/theme" => Some(api_app_theme(req.body())),
        // проверка папки-источника архивации: сетевые шары читаются правами пользователя,
        // поэтому считаем в клиентской сессии (служба LocalSystem их не видит)
        "/api/archive/source-preview" => Some(api_archive_source_preview(req.body())),
        // движок сжатия ищется и в клиенте: архивы по сети выполняет клиентский процесс
        "/api/archive/engine" => Some(api_archive_engine()),
        // версии приёмной папки: читаются и восстанавливаются в клиентской сессии
        // (служба LocalSystem может не иметь прав на шару)
        "/api/archive/versions" => Some(api_archive_versions(req.body())),
        "/api/archive/versions/restore" => Some(api_archive_versions_restore(req.body())),
        _ => None,
    }
}

/// Статус движка сжатия RustyRar (см. routes/archive.rs).
fn api_archive_engine() -> Response<Vec<u8>> {
    let (found, path, version) = crate::ops::archive::engine_status();
    json(200, serde_json::json!({ "found": found, "path": path, "version": version }).to_string())
}

/// Список файлов приёмника с сохранёнными версиями (см. routes/archive.rs).
fn api_archive_versions(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let Some(id) = v.get("ruleId").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) else {
        return err(400, "Укажите правило");
    };
    let Some(dst) = v.get("targetPath").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) else {
        return err(400, "Укажите приёмник");
    };
    let files = crate::ops::archive::versions_list(dst, id);
    json(200, serde_json::json!({ "files": files }).to_string())
}

/// Восстановить файл из выбранной версии (см. routes/archive.rs).
fn api_archive_versions_restore(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let Some(id) = v.get("ruleId").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) else {
        return err(400, "Укажите правило");
    };
    let Some(dst) = v.get("targetPath").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) else {
        return err(400, "Укажите приёмник");
    };
    let Some(rel) = v.get("path").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) else {
        return err(400, "Укажите файл");
    };
    let Some(ver) = v.get("version").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) else {
        return err(400, "Укажите версию");
    };
    match crate::ops::archive::versions_restore(dst, id, rel, ver) {
        Ok(()) => json(200, serde_json::json!({ "ok": true }).to_string()),
        Err(e) => err(400, &e),
    }
}

/// Быстрый подсчёт файлов/байт в папке под фильтр типов (см. routes/archive.rs).
fn api_archive_source_preview(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let Some(path) = v.get("path").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) else {
        return err(400, "Укажите путь");
    };
    let file_types = v.get("fileTypes").and_then(|x| x.as_str()).unwrap_or("*").to_string();
    let path = path.to_string();
    let (files, bytes, samples, truncated) = crate::ops::archive::source_preview(&path, &file_types);
    json(200, serde_json::json!({ "files": files, "bytes": bytes, "samples": samples, "truncated": truncated }).to_string())
}

/// Состояние службы Windows: установлена, запущена, тип запуска.
fn api_service_status() -> Response<Vec<u8>> {
    let s = crate::svcctl::status();
    json(200, serde_json::to_string(&s).unwrap_or_else(|_| "{}".into()))
}

/// Интерфейс сообщает, какая тема показана (светлая/тёмная/системная уже разрешена
/// на его стороне): подложка окон красится в фон этой темы, чтобы при изменении
/// размера окна не белел открытый край (см. client_shell::background_color).
fn api_app_theme(body: &[u8]) -> Response<Vec<u8>> {
    #[derive(serde::Deserialize)]
    struct ThemeBody {
        dark: bool,
    }
    let dark = serde_json::from_slice::<ThemeBody>(body).map(|b| b.dark).unwrap_or(true);
    crate::client_shell::set_windows_background(dark);
    no_content()
}

/// Запустить остановленную службу (клиенту разрешено: см. svcctl::SERVICE_SDDL).
fn api_service_start() -> Response<Vec<u8>> {
    let ok = crate::svcctl::ensure_running();
    json(if ok { 200 } else { 503 }, serde_json::json!({ "ok": ok }).to_string())
}

/// Перезапустить службу (зависла, обновление, смена настроек).
fn api_service_restart() -> Response<Vec<u8>> {
    let ok = crate::svcctl::restart();
    json(if ok { 200 } else { 503 }, serde_json::json!({ "ok": ok }).to_string())
}

fn body_json(body: &[u8]) -> serde_json::Value {
    serde_json::from_slice(body).unwrap_or(serde_json::json!({}))
}

/// Показать главное окно (и открыть вкладку) — вызывается панелью трея.
fn api_app_open(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let get = |k: &str| v.get(k).and_then(|x| x.as_str()).map(|s| s.to_string());
    match app() {
        Some(app) => {
            crate::show_window_for(&app, get("section").as_deref(), get("diskCode").as_deref());
            no_content()
        }
        None => err(503, "приложение недоступно"),
    }
}

/// Управление окном из шапки: {"action": "minimize" | "maximize" | "close" | "drag"}.
fn api_app_window(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let action = v.get("action").and_then(|x| x.as_str()).unwrap_or("");
    let Some(app) = app() else { return err(503, "приложение недоступно") };
    // необязательное поле «window» — имя окна (по умолчанию главное)
    let name = v.get("window").and_then(|x| x.as_str()).unwrap_or("main").to_string();
    let Some(w) = app.get_webview_window(name.as_str()) else { return err(404, "окно недоступно") };
    let r = match action {
        "minimize" => w.minimize(),
        "maximize" => {
            if w.is_maximized().unwrap_or(false) {
                w.unmaximize()
            } else {
                w.maximize()
            }
        }
        "close" => w.close(),
        "drag" => w.start_dragging(),
        _ => return err(400, "неизвестное действие"),
    };
    match r {
        Ok(()) => no_content(),
        Err(e) => err(500, &e.to_string()),
    }
}

/// Диск, который сейчас показывает окно «Анализ места» (в том же виде, что в URL).
static SPACE_WINDOW_DISK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Открыть (или вывести на передний план) отдельное окно «Анализ места».
/// Повторное нажатие не создаёт вторую копию — существующее окно получает фокус.
/// Окно одно на все диски: если просят другой диск, его страница перегружается.
fn api_app_space(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let disk = v.get("diskCode").and_then(|x| x.as_str()).unwrap_or("");
    let Some(app) = app() else { return err(503, "приложение недоступно") };
    let label = "space";
    let base = crate::client_shell::base_url();
    // urlencoding пропускает только буквы, цифры, '-' и '_' — в JS-строку можно вставлять как есть
    let disk_key = urlencoding(disk);
    if let Some(w) = app.get_webview_window(label) {
        let mut shown = SPACE_WINDOW_DISK.lock().unwrap_or_else(|p| p.into_inner());
        if shown.as_deref() != Some(disk_key.as_str()) {
            let _ = w.eval(&format!("window.location.replace('{base}/space.html?disk={disk_key}')"));
            *shown = Some(disk_key);
        }
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return no_content();
    }
    let url: tauri::Url = format!("{base}/space.html?disk={disk_key}").parse().unwrap_or_else(|_| "http://127.0.0.1/".parse().unwrap());
    // как у главного окна: без рамки — строку заголовка с перетаскиванием и кнопками
    // (свернуть/развернуть/закрыть) рисует сам интерфейс (src/app/space/page.tsx)
    match WebviewWindowBuilder::new(&app, label, WebviewUrl::External(url))
        .title("DiskWarden — Анализ места")
        .decorations(false)
        .inner_size(1120.0, 760.0)
        .min_inner_size(820.0, 560.0)
        .resizable(true)
        .center()
        // подложка — фон темы: иначе при изменении размера окна открытый край белеет
        .background_color(crate::client_shell::background_color(crate::client_shell::theme_is_dark()))
        .visible(false)
        .on_page_load(|w, _| {
            // показываем только после загрузки страницы — без мигания пустого окна
            let _ = w.show();
            let _ = w.set_focus();
        })
        .build()
    {
        Ok(_) => {
            *SPACE_WINDOW_DISK.lock().unwrap_or_else(|p| p.into_inner()) = Some(disk_key);
            no_content()
        }
        Err(e) => err(500, &e.to_string()),
    }
}

/// Диск в отдельном окне «Очистка» (синхронизируется с URL).
static CLEANUP_WINDOW_DISK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Открыть (или вывести на передний план) отдельное окно «Очистка».
/// Одно окно на все диски: при смене диска его страница перегружается с новым параметром.
fn api_app_cleanup(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let disk = v.get("diskCode").and_then(|x| x.as_str()).unwrap_or("");
    let Some(app) = app() else { return err(503, "приложение недоступно") };
    let label = "cleanup";
    let base = crate::client_shell::base_url();
    let disk_key = urlencoding(disk);
    if let Some(w) = app.get_webview_window(label) {
        let mut shown = CLEANUP_WINDOW_DISK.lock().unwrap_or_else(|p| p.into_inner());
        if shown.as_deref() != Some(disk_key.as_str()) {
            let _ = w.eval(&format!("window.location.replace('{base}/cleanup.html?disk={disk_key}')"));
            *shown = Some(disk_key);
        }
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return no_content();
    }
    let url: tauri::Url = format!("{base}/cleanup.html?disk={disk_key}").parse().unwrap_or_else(|_| "http://127.0.0.1/".parse().unwrap());
    match WebviewWindowBuilder::new(&app, label, WebviewUrl::External(url))
        .title("DiskWarden — Очистка")
        .decorations(false)
        .inner_size(1120.0, 760.0)
        .min_inner_size(820.0, 560.0)
        .resizable(true)
        .center()
        .background_color(crate::client_shell::background_color(crate::client_shell::theme_is_dark()))
        .visible(false)
        .on_page_load(|w, _| {
            let _ = w.show();
            let _ = w.set_focus();
        })
        .build()
    {
        Ok(_) => {
            *CLEANUP_WINDOW_DISK.lock().unwrap_or_else(|p| p.into_inner()) = Some(disk_key);
            no_content()
        }
        Err(e) => err(500, &e.to_string()),
    }
}

/// Минимальная кодировка query-параметра (буква диска/код — только безопасные символы).
fn urlencoding(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(16).collect()
}

/// Завершить работу КЛИЕНТА (служба продолжает работать).
fn api_app_exit() -> Response<Vec<u8>> {
    match app() {
        Some(app) => {
            crate::EXITING.store(true, std::sync::atomic::Ordering::SeqCst);
            app.exit(0);
            no_content()
        }
        None => err(503, "приложение недоступно"),
    }
}

/// Скрыть всплывающее окно трея.
fn api_tray_hide() -> Response<Vec<u8>> {
    if let Some(app) = app() {
        #[cfg(windows)]
        crate::tray_panel::hide_panel(&app);
        let _ = &app;
    }
    no_content()
}

/// Нативный диалог выбора папки. Блокирующий — обработчик протокола
/// вызывается WebView2 не на UI-потоке, поэтому можно ждать результат.
fn api_pick_folder() -> Response<Vec<u8>> {
    let picked = rfd::FileDialog::new().pick_folder().map(|p| p.display().to_string());
    json(200, serde_json::json!({ "path": picked }).to_string())
}

/// Нативный диалог выбора файла (установка OCR-пака из ZIP).
fn api_pick_file() -> Response<Vec<u8>> {
    let picked = rfd::FileDialog::new().pick_file().map(|p| p.display().to_string());
    json(200, serde_json::json!({ "path": picked }).to_string())
}

/// Открыть внешнюю ссылку в браузере. Разрешены только адреса проекта на GitHub.
fn api_open_url(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let url = v.get("url").and_then(|x| x.as_str()).unwrap_or_default().trim().to_string();
    let allowed = url.starts_with("https://github.com/suzcuaru/DiskWarden") || url == "https://github.com/suzcuaru";
    if !allowed {
        return err(400, "Открывать разрешено только страницы проекта на GitHub");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // пустой заголовок окна после start — чтобы кавычки URL не съел parsing
        if std::process::Command::new("cmd").args(["/C", "start", "", &url]).creation_flags(0x0800_0000).spawn().is_err() {
            return err(400, "Не удалось открыть браузер");
        }
    }
    #[cfg(not(windows))]
    {
        if std::process::Command::new("xdg-open").arg(&url).spawn().is_err() {
            return err(400, "Не удалось открыть браузер");
        }
    }
    json(200, serde_json::json!({ "ok": true }).to_string())
}
