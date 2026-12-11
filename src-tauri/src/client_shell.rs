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

/// Таймаут одного запроса к службе: скан диска может идти минутами,
/// поэтому ожидание подключения короткое, а чтение ответа — длинное.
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
    match ipc::client::call(&ipc_req, CONNECT_TIMEOUT_MS) {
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
        Err(_) => service_down(),
    }
}

fn mime_of(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "webp" => "image/webp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "txt" | "map" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Отдать файл статики. Пути с `..` отбрасываются — только внутри ui_dir.
pub fn serve_static(ui_dir: &Path, raw_path: &str) -> Response<Vec<u8>> {
    let rel = raw_path.trim_start_matches('/');
    if rel.is_empty() {
        return serve_file(ui_dir, &ui_dir.join("index.html"), true);
    }
    let candidate = ui_dir.join(rel);
    // защита от обхода каталога: канонический путь должен оставаться внутри ui_dir
    let ok = candidate.starts_with(ui_dir) && !rel.contains("..");
    if !ok {
        return Response::builder().status(404).body(b"not found".to_vec()).unwrap();
    }
    if candidate.is_file() {
        return serve_file(ui_dir, &candidate, false);
    }
    // SPA-fallback: неизвестный путь → index.html (навигация на стороне клиента)
    serve_file(ui_dir, &ui_dir.join("index.html"), true)
}

fn serve_file(ui_dir: &Path, file: &Path, is_html: bool) -> Response<Vec<u8>> {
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
                b = b.header("Cache-Control", "no-cache");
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
