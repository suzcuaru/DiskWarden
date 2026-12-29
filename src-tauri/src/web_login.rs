// Страница авторизации веб-панели. Отдаётся сервером вместо интерфейса,
// пока у браузера нет действующей сессии — до входа ни UI, ни API недоступны.
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};

const PAGE: &str = include_str!("../web-login.html");

pub fn page() -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "DENY")
        .header("referrer-policy", "no-referrer")
        .body(axum::body::Body::from(PAGE))
        .unwrap()
}
