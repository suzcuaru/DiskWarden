// Единый пак компонентов (/api/pack*): установка из zip или из GitHub-релиза.
// Роуты — только в службе (sidecar OCR и каталог программы принадлежат ей;
// клиент вызывает их через пайп как обычные /api/*).

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::ops;
use super::{bad, SharedState};

/// POST /api/pack/install {zipPath} → {ok}: установка из готового zip идёт
/// фоном (SHA-256 сотен МБ); прогресс — GET /api/pack/install-status.
pub(crate) async fn api_pack_install(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let zip_path = body.get("zipPath").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::pack::install_from_zip(&conn, &zip_path) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => bad(&e),
    }
}

/// POST /api/pack/install-github → {ok}: фоновое скачивание zip пака из
/// последнего релиза и установка; прогресс — GET /api/pack/install-status.
pub(crate) async fn api_pack_install_github(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::pack::install_from_github(&conn) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => bad(&e),
    }
}

/// GET /api/pack/install-status → {state, msg}: idle|downloading|installing|done|error.
pub(crate) async fn api_pack_install_status(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let (state, msg) = ops::pack::install_status(&conn);
    Json(json!({ "state": state, "msg": msg })).into_response()
}
