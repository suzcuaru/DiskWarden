// MCP-сервер (Model Context Protocol) — п.3.3 задачи.
// Транспорт: POST /api/mcp, обычный JSON-ответ (streamable HTTP без SSE) —
// для локальных клиентов этого достаточно. Доступ: только localhost и только
// при включённом переключателе в настройках (проверяет gate() в routes/mod.rs).
// Инструменты только для чтения: статус, диски, настройки (без секретов),
// журнал, правила очистки, OCR-пак. Никаких мутирующих операций.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::routes::SharedState;

const PROTOCOL_VERSION: &str = "2025-06-18";
// инструменты, доступные в режиме «только чтение»
const READ_TOOLS: [&str; 6] = [
    "get_status",
    "list_disks",
    "get_settings",
    "list_journal",
    "list_cleanup_rules",
    "ocr_pack_status",
];

/// Инструменты: только чтение. Описание схемы параметров — JSON Schema.
fn tool_defs() -> Value {
    json!([
        {
            "name": "get_status",
            "description": "Краткий статус DiskWarden: версия, пауза правил, диски, время работы",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_disks",
            "description": "Список дисков: имя, тип, объём, свободно, здоровье",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_settings",
            "description": "Публичные настройки (без ключей и паролей)",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_journal",
            "description": "Последние записи журнала",
            "inputSchema": {
                "type": "object",
                "properties": { "limit": { "type": "integer", "description": "Сколько записей (1-100, по умолчанию 20)" } }
            }
        },
        {
            "name": "list_cleanup_rules",
            "description": "Правила автоочистки и их состояние",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ocr_pack_status",
            "description": "Состояние OCR-пака (установлен, версия)",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

/// POST /api/mcp. Тело — JSON-RPC 2.0 (одиночный запрос или батч).
pub(crate) async fn api_mcp(State(st): State<SharedState>, body: axum::body::Bytes) -> Response {
    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return Json(json!({
                "jsonrpc": "2.0", "id": null,
                "error": { "code": -32700, "message": format!("Ошибка разбора JSON: {e}") }
            }))
            .into_response()
        }
    };
    // Батч JSON-RPC: отвечаем массивом непустых ответов; только уведомления → 202 без тела
    if parsed.is_array() {
        let outs: Vec<Value> = parsed
            .as_array()
            .map(|a| a.iter().filter_map(|item| handle_rpc(&st, item)).collect())
            .unwrap_or_default();
        if outs.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return Json(Value::Array(outs)).into_response();
    }
    match handle_rpc(&st, &parsed) {
        Some(resp) => Json(resp).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// Один RPC: Some(ответ) для запросов, None для уведомлений (без id).
fn handle_rpc(st: &SharedState, body: &Value) -> Option<Value> {
    let method = body.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = body.get("id").cloned();
    let reply = move |result: Result<Value, (i64, String)>| -> Option<Value> {
        match (id, result) {
            // уведомление (нет id) — ответа нет
            (None, _) => None,
            (Some(id), Ok(result)) => Some(json!({ "jsonrpc": "2.0", "id": id, "result": result })),
            (Some(id), Err((code, message))) => Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })),
        }
    };

    match method {
        "initialize" => reply(Ok(json!({
            "protocolVersion": body
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or(PROTOCOL_VERSION),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "diskwarden", "version": env!("DW_VERSION") }
        }))),
        "ping" => reply(Ok(json!({}))),
        "tools/list" => reply(Ok(json!({ "tools": tool_defs() }))),
        "tools/call" => {
            let name = body
                .pointer("/params/name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let args = body.pointer("/params/arguments").cloned().unwrap_or_else(|| json!({}));
            let mut out = run_tool(st, &name, &args);
            if let Ok(v) = out.as_mut() {
                sanitize_secrets(v);
            }
            reply(match out {
                Ok(v) => Ok(json!({
                    "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }],
                    "isError": false
                })),
                Err(msg) => Ok(json!({
                    "content": [{ "type": "text", "text": msg }],
                    "isError": true
                })),
            })
        }
        // уведомления жизненного цикла MCP — принимаем молча
        m if m.starts_with("notifications/") => reply(Ok(json!({}))),
        _ => reply(Err((-32601, format!("Метод не найден: {method}")))),
    }
}

/// Рекурсивно глушит секреты в ответе: MCP-агентам пароли/ключи не отдаются даже с полными правами.
fn sanitize_secrets(v: &mut Value) {
    const BAD: [&str; 9] = [
        "password", "passwd", "secret", "apikey", "api_key", "token", "credential", "weblogin", "netcreds",
    ];
    match v {
        Value::Object(map) => {
            for (k, val) in map.iter_mut() {
                let kl = k.to_lowercase();
                if BAD.iter().any(|b| kl.contains(b)) {
                    *val = Value::String("\u{2026}".into());
                } else {
                    sanitize_secrets(val);
                }
            }
        }
        Value::Array(items) => {
            for it in items.iter_mut() {
                sanitize_secrets(it);
            }
        }
        _ => {}
    }
}

fn run_tool(st: &SharedState, name: &str, args: &Value) -> Result<Value, String> {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let ro = crate::db::get_settings(&conn).mcp_read_only;
    if ro && !READ_TOOLS.contains(&name) {
        return Err("MCP в режиме только чтения: изменение данных запрещено".into());
    }
    match name {
        "get_status" => {
            let s = crate::db::get_settings(&conn);
            let disks = crate::disks::enumerate();
            let uptime_sec = (crate::db::now_ms() - st.started_at) / 1000;
            Ok(json!({
                "version": env!("DW_VERSION"),
                "rulesPaused": s.rulesPaused,
                "disks": disks.len(),
                "freeBytesTotal": disks.iter().map(|d| d.free_bytes.max(0)).sum::<i64>(),
                "uptimeSec": uptime_sec,
            }))
        }
        "list_disks" => {
            let disks = crate::disks::enumerate();
            Ok(json!(disks
                .iter()
                .map(|d| json!({
                    "code": d.code,
                    "name": d.name,
                    "kind": d.kind,
                    "target": d.target,
                    "totalBytes": d.total_bytes,
                    "freeBytes": d.free_bytes,
                    "health": d.health,
                    "isSystem": d.is_system,
                }))
                .collect::<Vec<_>>()))
        }
        // только публичные поля: никаких ключей и хешей
        "get_settings" => {
            let s = crate::db::get_settings(&conn);
            Ok(json!({
                "rulesPaused": s.rulesPaused,
                "localApiEnabled": s.local_api_enabled,
                "mcpEnabled": s.mcp_enabled,
                "lanAccess": s.lanAccess,
                "webPort": s.webPort,
                "webPasswordSet": s.webPasswordSet,
                "webWhitelist": s.web_whitelist,
                "apiEnabled": s.apiEnabled,
                "dwmServer": s.dwm_server,
                "theme": s.theme,
                "language": s.language,
            }))
        }
        "list_journal" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).clamp(1, 100) as i64;
            let mut stmt = conn
                .prepare("SELECT createdAt, category, severity, message FROM EventLog ORDER BY createdAt DESC LIMIT ?1")
                .map_err(|e| e.to_string())?;
            let rows: Vec<Value> = stmt
                .query_map([limit], |r| {
                    Ok(json!({
                        "createdAtMs": r.get::<_, i64>(0)?,
                        "category": r.get::<_, String>(1)?,
                        "severity": r.get::<_, String>(2)?,
                        "message": r.get::<_, String>(3)?,
                    }))
                })
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();
            Ok(json!(rows))
        }
        "list_cleanup_rules" => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, enabled, triggerType, usagePercent, freeSpaceMb, lastRunAt, lastRunResult FROM CleanupRule ORDER BY name",
                )
                .map_err(|e| e.to_string())?;
            let rows: Vec<Value> = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "name": r.get::<_, String>(1)?,
                        "enabled": r.get::<_, i64>(2)? != 0,
                        "triggerType": r.get::<_, String>(3)?,
                        "usagePercent": r.get::<_, Option<i64>>(4)?,
                        "freeSpaceMb": r.get::<_, Option<i64>>(5)?,
                        "lastRunAt": r.get::<_, Option<i64>>(6)?,
                        "lastRunResult": r.get::<_, Option<String>>(7)?,
                    }))
                })
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();
            Ok(json!(rows))
        }
        "ocr_pack_status" => {
            let s = crate::ops::ocr_pack::status_dto(&conn);
            Ok(serde_json::to_value(&s).map_err(|e| e.to_string())?)
        }
        _ => Err(format!("Неизвестный инструмент: {name}")),
    }
}
