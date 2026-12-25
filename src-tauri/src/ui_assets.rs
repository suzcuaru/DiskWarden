// UI (Next.js export из out\), вшитый в бинарь через rust-embed.
//
// Портативная версия — один exe без папки ui/: интерфейс отдаётся отсюда.
// Debug-сборка читает папку с диска при каждом запросе (правки фронтенда
// подхватываются без перекомпиляции), release вшивает содержимое при компиляции.
//
// Папка на диске имеет приоритет (client_shell::serve_static и routes::serve_ui):
// она позволяет переопределить интерфейс без пересборки; вшитые ресурсы — запасной
// источник, когда папки нет (портативная) или файла в ней не хватает.

use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../out"]
pub struct UiAssets;

/// MIME по расширению пути — единый источник и для диска, и для embedded.
pub fn mime_by_ext(path: &str) -> &'static str {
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

/// Файл из вшитых ресурсов: (байты, MIME). Путь относительный, без ведущего '/'.
/// Пустой путь и «/» — это корень, то есть index.html.
pub fn get(rel: &str) -> Option<(Vec<u8>, &'static str)> {
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() {
        return get("index.html");
    }
    let file = UiAssets::get(rel)?;
    Some((file.data.into_owned(), mime_by_ext(rel)))
}
