// Тонкий клиент: интерфейс без сетевого порта.
//
// Статика (Next.js export из ui/) и запросы /api/* отдаются через
// пользовательский URI-протокол Tauri — WebView2 перехватывает их сам,
// сокет не открывается. /api/* уходит в службу по именованному пайпу.
//
// URL окна: http://dw.localhost/  (на Windows Tauri мапит схему в .localhost)

use crate::ipc::{self, IpcRequest};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::http::{Request, Response};
use tauri::Manager;

/// Имя схемы. Окно открывается на `http://dw.localhost/`.
pub const SCHEME: &str = "dw";

/// Таймаут подключения к службе (мс). Чтение ответа — по пути запроса:
/// скан диска может идти минутами (ipc::client::read_timeout_secs).
const CONNECT_TIMEOUT_MS: u32 = 5_000;

/// Ответ «служба не запущена» — фронт показывает экран подключения.
fn service_down() -> Response<Vec<u8>> {
    let body = serde_json::json!({ "error": "Служба DiskWarden не запущена", "serviceDown": true }).to_string();
    Response::builder()
        .status(503)
        .header("Content-Type", "application/json")
        .header("Access-Control-Allow-Origin", "*")
        .body(body.into_bytes())
        .unwrap()
}

/// Ответ «служба не ответила»: она работает, но занята или зависла —
/// это не «не запущена», фронт показывает причину, а не экран подключения.
fn service_unresponsive(detail: &str) -> Response<Vec<u8>> {
    let body =
        serde_json::json!({ "error": format!("Служба DiskWarden не ответила ({detail})"), "serviceBusy": true }).to_string();
    Response::builder()
        .status(504)
        .header("Content-Type", "application/json")
        .header("Access-Control-Allow-Origin", "*")
        .body(body.into_bytes())
        .unwrap()
}

/// Обработать запрос, пришедший через URI-протокол: статику из ui/ и /api/*.
/// Вызывается из фонового потока — блокирующие операции (пайп, чтение файлов,
/// создание окна) здесь безопасны для интерфейса.
pub fn handle(ui_dir: &Arc<PathBuf>, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let path = req.uri().path();
    // /api/*: маршруты окна/диалогов — сам клиент, остальное — служба по пайпу
    if path.starts_with("/api/") {
        return match crate::client_routes::handle_local(path, req) {
            Some(r) => r,
            None => proxy_to_service(req),
        };
    }
    serve_static(ui_dir, path)
}

/// Поднять упавшую службу — не чаще раза в 10 с: иначе при недоступной службе
/// каждый запрос ждал бы полного таймаута запуска. true — служба отвечает.
fn ensure_service() -> bool {
    static LAST_TRY: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if ipc::client::service_available() {
        return true;
    }
    let mut last = LAST_TRY.lock().unwrap_or_else(|p| p.into_inner());
    if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(10)) {
        return false;
    }
    *last = Some(std::time::Instant::now());
    drop(last);
    crate::svcctl::ensure_running()
}

/// Heartbeat присутствия: каждые 10 с, пока клиент жив, сообщаем службе, что
/// приложение открыто (POST /api/internal/presence — только IPC). По этому
/// сигналу служба проверяет диски с полным темпом, без него — в экономном режиме.
#[cfg(windows)]
pub fn spawn_heartbeat() {
    std::thread::spawn(|| loop {
        for _ in 0..100 {
            if crate::EXITING.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = ipc::api_call("POST", "/api/internal/presence", None);
    });
}

/// Проксировать HTTP-запрос в службу по пайпу и вернуть ответ.
pub fn proxy_to_service(req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let method = req.method().as_str().to_string();
    // path + query: служба разбирает их сама (dispatch_api)
    let path_q = match req.uri().path_and_query() {
        Some(pq) => pq.to_string(),
        None => req.uri().path().to_string(),
    };
    let body = req.body().clone();
    let ipc_req = IpcRequest::new(&method, &path_q, &body);
    let send = || ipc::client::call(&ipc_req, CONNECT_TIMEOUT_MS, ipc::client::read_timeout_secs(&path_q));
    let result = match send() {
        // служба не запущена (упала, не стартовала после загрузки): клиент
        // поднимает её и повторяет запрос
        Err(ref e) if e.kind() == std::io::ErrorKind::NotFound => {
            if ensure_service() { send() } else { Err(std::io::Error::new(std::io::ErrorKind::NotFound, "служба не запущена")) }
        }
        other => other,
    };
    match result {
        Ok(resp) => {
            let bytes = resp.body().unwrap_or_default();
            let ct = resp.content_type.unwrap_or_else(|| "application/json".into());
            Response::builder()
                .status(resp.status)
                .header("Content-Type", ct)
                .header("Access-Control-Allow-Origin", "*")
                .body(bytes)
                .unwrap()
        }
        // работает, но не ответила за отведённое время — «занята», а не «не запущена»
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => service_unresponsive(&e.to_string()),
        Err(_) => service_down(),
    }
}

fn mime_of(path: &str) -> &'static str {
    crate::ui_assets::mime_by_ext(path)
}

/// Отдать файл статики. Пути с `..` отбрасываются — только внутри ui_dir.
/// Нет файла на диске — берём из вшитых ресурсов (портативная: один exe без ui/).
pub fn serve_static(ui_dir: &Path, raw_path: &str) -> Response<Vec<u8>> {
    let rel = raw_path.trim_start_matches('/');
    if rel.is_empty() {
        return serve_index(ui_dir);
    }
    let candidate = ui_dir.join(rel);
    // защита от обхода каталога: канонический путь должен оставаться внутри ui_dir
    let ok = candidate.starts_with(ui_dir) && !rel.contains("..");
    if !ok {
        return Response::builder().status(404).body(b"not found".to_vec()).unwrap();
    }
    // В релизе главный источник — вшитый в exe интерфейс (совпадает со сборкой).
    // Папка ui/ на диске важнее только в debug-сборке; в релизе она запасной
    // вариант, чтобы старая папка от прошлой версии не перекрывала новый UI.
    if cfg!(debug_assertions) && candidate.is_file() {
        return serve_file(ui_dir, &candidate, false);
    }
    if let Some((data, mime)) = crate::ui_assets::get(rel) {
        return serve_bytes(rel, data, mime);
    }
    if candidate.is_file() {
        return serve_file(ui_dir, &candidate, false);
    }
    // SPA-fallback: неизвестный путь → index.html (навигация на стороне клиента)
    serve_index(ui_dir)
}

/// index.html: с диска (переопределение интерфейса без пересборки) либо вшитый.
fn serve_index(ui_dir: &Path) -> Response<Vec<u8>> {
    let index = ui_dir.join("index.html");
    if cfg!(debug_assertions) && index.is_file() {
        return serve_file(ui_dir, &index, true);
    }
    if let Some((data, mime)) = crate::ui_assets::get("index.html") {
        return serve_bytes("index.html", data, mime);
    }
    if index.is_file() {
        return serve_file(ui_dir, &index, true);
    }
    Response::builder()
        .status(404)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body("Интерфейс не найден".to_string().into_bytes())
        .unwrap()
}

/// Ответ из вшитых байтов — заголовки кэша те же, что у файлов с диска.
fn serve_bytes(rel: &str, data: Vec<u8>, mime: &'static str) -> Response<Vec<u8>> {
    let immutable = rel.contains("_next") && !rel.ends_with(".html");
    let mut b = Response::builder()
        .status(200)
        .header("Content-Type", mime)
        .header("Access-Control-Allow-Origin", "*");
    if immutable {
        b = b.header("Cache-Control", "public, max-age=31536000, immutable");
    } else if rel.ends_with(".html") {
        b = b// no-store (не no-cache!): после обновления WebView2 мог показать старую кэшированную страницу
            .header("Cache-Control", "no-store");
    }
    b.body(data).unwrap()
}

fn serve_file(_ui_dir: &Path, file: &Path, is_html: bool) -> Response<Vec<u8>> {
    match std::fs::read(file) {
        Ok(data) => {
            let mime = if is_html { "text/html; charset=utf-8" } else { mime_of(&file.to_string_lossy()) };
            // хэшированные чанки Next.js (_next/static) кэшируются навсегда
            let immutable = file.to_string_lossy().contains("_next") && !is_html;
            let mut b = Response::builder()
                .status(200)
                .header("Content-Type", mime)
                .header("Access-Control-Allow-Origin", "*");
            if immutable {
                b = b.header("Cache-Control", "public, max-age=31536000, immutable");
            } else if is_html {
                b = b.header("Cache-Control", "no-store");
            }
            b.body(data).unwrap()
        }
        Err(_) => Response::builder()
            .status(404)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body("Интерфейс не найден: папка ui/ отсутствует рядом с программой".to_string().into_bytes())
            .unwrap(),
    }
}

/// Папка интерфейса, доступная обработчику протокола.
pub struct UiDir(pub Arc<PathBuf>);

/// URL главного окна и панели трея.
pub fn base_url() -> String {
    // Windows: Tauri представляет схему как http://<scheme>.localhost
    format!("http://{SCHEME}.localhost")
}

/// Цвет подложки окна и веб-обозревателя — фон темы интерфейса (`--background`).
/// Без него WebView2 красит белым всё, что ещё не успел отрисовать: при изменении
/// размера окна открытый край белеет, а интерфейс «плывёт» до следующего кадра.
pub fn background_color(dark: bool) -> tauri::window::Color {
    if dark {
        tauri::window::Color(14, 16, 18, 255)
    } else {
        tauri::window::Color(244, 246, 245, 255)
    }
}

/// Тема на момент создания окна (страница ещё не загрузилась) — из настроек.
/// «Системная» считается тёмной: интерфейс поправит цвет сразу после загрузки
/// (`POST /api/app/theme`).
/// dark / light — как задано; «Как в системе» — по реестру Windows.
pub fn theme_is_dark() -> bool {
    // Тонкий клиент не открывает БД: настройку темы отдаёт служба по IPC.
    let theme = crate::ipc::settings().map(|s| s.theme);
    match theme.as_deref() {
        Some("light") => false,
        Some("dark") => true,
        _ => !system_uses_light_theme(),
    }
}

/// Windows сейчас в светлой теме? Chromium (а значит и prefers-color-scheme)
/// смотрит на HKCU\...\Themes\Personalize\SystemUsesLightTheme; нет значения — светлая.
#[cfg(windows)]
fn system_uses_light_theme() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (sub, val) = (wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), wide("SystemUsesLightTheme"));
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: строки закрыты нулём, буфер ровно под DWORD
    let rc = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), PCWSTR(val.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut data as *mut u32 as *mut _), Some(&mut size))
    };
    rc.is_err() || data != 0
}

#[cfg(not(windows))]
fn system_uses_light_theme() -> bool {
    true
}

/// Перекрасить подложку окон под тему, которую реально показал интерфейс.
/// Панель трея прозрачная по замыслу; главное окно «main» тоже не трогаем —
/// оно создано с .transparent(true), скруглённые углы рисует CSS (#app-root).
pub fn set_windows_background(dark: bool) {
    let Some(app) = crate::client_routes::app_handle() else { return };
    let color = background_color(dark);
    for label in ["space", "cleanup"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_background_color(Some(color));
        }
    }
}

// ───────────────────────── тесты раздачи статики ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_by_extension() {
        assert!(mime_of("a/b/index.html").starts_with("text/html"));
        assert!(mime_of("x.JS").starts_with("text/javascript"));
        assert!(mime_of("chunk.css").starts_with("text/css"));
        assert!(mime_of("font.woff2").starts_with("font/woff2"));
        assert_eq!(mime_of("blob.bin"), "application/octet-stream");
    }

    #[test]
    fn static_never_escapes_ui_dir() {
        let dir = std::env::temp_dir().join("dw-client-static-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.html"), b"<html>ok</html>").unwrap();
        // обход каталога — 404, а не чтение чужого файла
        let r = serve_static(&dir, "/../Cargo.toml");
        assert_eq!(r.status(), 404);
        // существующий файл
        let r = serve_static(&dir, "/index.html");
        assert_eq!(r.status(), 200);
        assert_eq!(r.body(), b"<html>ok</html>");
        // SPA-fallback
        let r = serve_static(&dir, "/tray");
        assert_eq!(r.status(), 200);
        assert_eq!(r.body(), b"<html>ok</html>");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
