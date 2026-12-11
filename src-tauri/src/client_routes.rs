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
        "/api/app/space" => Some(api_app_space(req.body())),
        "/api/open-url" => Some(api_open_url(req.body())),
        _ => None,
    }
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

/// Открыть (или вывести на передний план) отдельное окно «Анализ места».
/// Повторное нажатие не создаёт вторую копию — существующее окно получает фокус.
fn api_app_space(body: &[u8]) -> Response<Vec<u8>> {
    let v = body_json(body);
    let disk = v.get("diskCode").and_then(|x| x.as_str()).unwrap_or("");
    let Some(app) = app() else { return err(503, "приложение недоступно") };
    let label = "space";
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return no_content();
    }
    let base = crate::client_shell::base_url();
    let url: tauri::Url = format!("{base}/space.html?disk={}", urlencoding(disk)).parse().unwrap_or_else(|_| "http://127.0.0.1/".parse().unwrap());
    match WebviewWindowBuilder::new(&app, label, WebviewUrl::External(url))
        .title("DiskWarden — Анализ места")
        .inner_size(1120.0, 760.0)
        .min_inner_size(820.0, 560.0)
        .resizable(true)
        .center()
        .build()
    {
        Ok(_) => no_content(),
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
