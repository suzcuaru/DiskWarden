// Уведомления: клиент-оболочка опрашивает службу и показывает тосты.
// Вся логика порогов и дедупликации — в службе (notify_bus).
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

pub(crate) async fn api_notifications_poll() -> Response {
    let toasts = tokio::task::spawn_blocking(crate::notify_bus::poll)
        .await
        .unwrap_or_default();
    Json(json!({ "toasts": toasts })).into_response()
}
