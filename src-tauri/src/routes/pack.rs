// Паки компонентов (/api/pack*): установка из zip по указанному пути.
// GitHub-установки больше нет — паки добавляются только из готовых zip-файлов
// (каждый пак самодостаточен: PACK.json + файлы, см. ops::pack::install_pack_zip).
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


/// POST /api/pack/install-upload: установка пака из zip, переданного телом
/// запроса (drag&drop файла в окно или выбор файла в браузере). Файл
/// сохраняется во временную папку данных, затем запускается обычная фоновая
/// установка (статус — GET /api/pack/install-status).
pub(crate) async fn api_pack_install_upload(State(st): State<SharedState>, body: axum::body::Bytes) -> Response {
    if body.is_empty() {
        return bad("Пустой файл пака");
    }
    let dir = match crate::db::data_dir() {
        Some(d) => d.join("packs-upload"),
        None => return bad("не найдена папка данных"),
    };
    let _ = std::fs::create_dir_all(&dir);
    // чистка старых загрузок (старше 3 суток)
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let now = std::time::SystemTime::now();
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                if let Ok(mt) = m.modified() {
                    if now.duration_since(mt).map(|d| d.as_secs() > 3 * 86400).unwrap_or(false) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
    }
    let path = dir.join(format!("pack-{}.zip", crate::db::now_ms()));
    if let Err(e) = std::fs::write(&path, &body) {
        return bad(&format!("не записать файл пака: {e}"));
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    match ops::pack::install_from_zip(&conn, &path.to_string_lossy()) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => bad(&e),
    }
}

/// GET /api/pack/install-status → {state, msg}: idle|installing|done|error.
pub(crate) async fn api_pack_install_status(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let (state, msg) = ops::pack::install_status(&conn);
    Json(json!({ "state": state, "msg": msg })).into_response()
}

/// GET /api/pack/status → {packs[]}: список установленных паков (каждый —
/// отдельный каталог в data_dir\packs со своим PACK.json) плюс запасные
/// слоты ocr/rustyrar; карточки вкладки «Пак» строятся из этого списка.
pub(crate) async fn api_pack_status(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    Json(json!({ "packs": ops::ocr_pack::components(&conn) })).into_response()
}

/// POST /api/pack/component {id, action: enable|disable|remove}: управление
/// одним паком. ocr при выключении останавливает sidecar.
pub(crate) async fn api_pack_component(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    let action = body.get("action").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    if id.is_empty() {
        return bad("Не указан компонент");
    }
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let res: Result<(), String> = match action.as_str() {
        "enable" => {
            ops::ocr_pack::set_component_disabled(&conn, &id, false);
            Ok(())
        }
        "disable" => {
            ops::ocr_pack::set_component_disabled(&conn, &id, true);
            if id == "ocr" {
                ops::ocr_pack::sidecar_stop("компонент выключен");
            }
            Ok(())
        }
        "remove" => ops::ocr_pack::component_remove(&conn, &id),
        other => Err(format!("Неизвестное действие: {other}")),
    };
    match res {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => bad(&e),
    }
}
