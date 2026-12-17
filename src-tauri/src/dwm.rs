// Исходящая связь службы DiskWarden с сервером DWM (DiskWarden Monitor).
//
// Идея: в настройках приложения указывается только адрес сервера DWM (IP или
// host[:port]); всё остальное делает СЛУЖБА. Фоновый поток периодически шлёт
// серверу телеметрию (overview/disks/logs) и получает от него команды —
// произвольные вызовы локального API (/api/*), которые исполняет служба.
// Так DWM управляет системой через службу, даже когда приложение закрыто.
//
// Протокол (docs/DWM.md):
//   POST http://<dwm>/api/agent/telemetry  {agentId, host, version, receivedAt, overview, disks, logs}
//        ответ: {commands:[{id, method, path, body}]} (или [] / отсутствует)
//   POST http://<dwm>/api/agent/results    {agentId, results:[{id, status, body}]}

use crate::db;
use crate::routes::{self, SharedState};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::Ordering;
use std::time::Duration;

const TICK: Duration = Duration::from_secs(10);
const IO_TIMEOUT: Duration = Duration::from_secs(6);

/// Запустить фоновый поток связи с DWM-сервером.
pub fn spawn(state: SharedState) {
    std::thread::Builder::new()
        .name("dwm-link".into())
        .spawn(move || worker(state))
        .ok();
}

fn worker(state: SharedState) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(r) => r,
        Err(_) => return,
    };
    loop {
        if crate::EXITING.load(Ordering::SeqCst) {
            return;
        }
        let (server, port) = {
            let conn = state.db.0.lock().unwrap_or_else(|p| p.into_inner());
            let s = db::get_settings(&conn);
            (s.dwm_server.trim().to_string(), s.dwm_port)
        };
        if server.is_empty() {
            set_status(&state, "not_configured");
        } else {
            match tick(&rt, &state, &server, port) {
                Ok(()) => set_status(&state, "connected"),
                Err(e) => {
                    let short: String = e.chars().take(160).collect();
                    set_status(&state, &format!("error: {short}"));
                }
            }
        }
        // спим, но просыпаемся чаще, если адрес только что поменяли
        let mut waited = 0u64;
        while waited < TICK.as_millis() as u64 && !crate::EXITING.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(500));
            waited += 500;
            let cur = {
                let conn = state.db.0.lock().unwrap_or_else(|p| p.into_inner());
                db::get_setting(&conn, "dwmStatus").unwrap_or_default()
            };
            if cur == "connecting" && waited >= 1000 {
                break;
            }
        }
    }
}

fn set_status(state: &SharedState, status: &str) {
    let conn = state.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let cur = db::get_setting(&conn, "dwmStatus").unwrap_or_default();
    // для ошибок не дёргаем запись каждые 10с одинаковым текстом
    if cur != status {
        db::set_setting(&conn, "dwmStatus", status);
    }
}

fn agent_id(state: &SharedState) -> String {
    let conn = state.db.0.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(id) = db::get_setting(&conn, "dwmAgentId").filter(|s| !s.is_empty()) {
        return id;
    }
    let id = uuid::Uuid::new_v4().to_string();
    db::set_setting(&conn, "dwmAgentId", &id);
    id
}

fn tick(rt: &tokio::runtime::Runtime, state: &SharedState, server: &str, port: i64) -> Result<(), String> {
    // 1. собираем данные локальным API (как если бы их запросил внешний монитор)
    let overview = api_json(rt, state, "GET", "/api/v1/overview", Vec::new());
    let disks = api_json(rt, state, "GET", "/api/v1/disks", Vec::new());
    let logs = api_json(rt, state, "GET", "/api/v1/logs?limit=100", Vec::new());
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "DiskWarden".into());
    let payload = json!({
        "agentId": agent_id(state),
        "host": host,
        "version": routes::VERSION,
        "receivedAt": db::now_ms(),
        "overview": overview,
        "disks": disks,
        "logs": logs,
    });
    // 2. отправляем на DWM-сервер, в ответ приходят команды
    let resp = http_request(server, port, "POST", "/api/agent/telemetry", Some(payload.to_string().as_bytes()))?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("DWM ответил HTTP {}", resp.status));
    }
    let answer: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
    let commands = answer
        .get("commands")
        .and_then(|v| v.as_array())
        .cloned()
        .or_else(|| answer.as_array().cloned())
        .unwrap_or_default();
    if commands.is_empty() {
        return Ok(());
    }
    // 3. исполняем команды через тот же API (полный доступ), результаты — обратно
    let mut results = Vec::new();
    for cmd in commands {
        let id = cmd.get("id").cloned().unwrap_or(Value::Null);
        let method = cmd.get("method").and_then(|v| v.as_str()).unwrap_or("GET").to_ascii_uppercase();
        let path = cmd.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let allowed = matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "PATCH");
        if !allowed || !path.starts_with("/api/") {
            results.push(json!({"id": id, "status": 400, "body": {"error": "недопустимая команда"}}));
            continue;
        }
        let body = match cmd.get("body") {
            Some(b) if !b.is_null() => serde_json::to_vec(b).unwrap_or_default(),
            _ => Vec::new(),
        };
        let (status, bytes) = rt.block_on(routes::dispatch_api(state, &method, path, body));
        let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        results.push(json!({"id": id, "status": status, "body": parsed}));
    }
    let results_payload = json!({"agentId": agent_id(state), "results": results});
    let _ = http_request(server, port, "POST", "/api/agent/results", Some(results_payload.to_string().as_bytes()));
    Ok(())
}

fn api_json(rt: &tokio::runtime::Runtime, state: &SharedState, method: &str, path: &str, body: Vec<u8>) -> Value {
    let (_, bytes) = rt.block_on(routes::dispatch_api(state, method, path, body));
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

struct HttpResp {
    status: u16,
    body: Vec<u8>,
}

/// Разбор адреса сервера: "1.2.3.4", "host:8080", "http://host:8477/".
fn split_host_port(server: &str, default_port: i64) -> (String, u16) {
    let s = server.trim().trim_start_matches("http://").trim_start_matches("https://");
    let s = s.split('/').next().unwrap_or(s);
    if let Some((h, p)) = s.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            if !h.is_empty() {
                return (h.to_string(), port);
            }
        }
    }
    (s.to_string(), default_port.clamp(1, 65535) as u16)
}

/// Минимальный HTTP/1.1-клиент на std::net (без внешних крейтов): только для
/// JSON-обмена со своим сервером DWM в локальной сети.
fn http_request(server: &str, default_port: i64, method: &str, path: &str, body: Option<&[u8]>) -> Result<HttpResp, String> {
    let (host, port) = split_host_port(server, default_port);
    let addr = format!("{host}:{port}");
    let mut stream = TcpStream::connect(&addr).map_err(|e| format!("нет связи с {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let payload = body.unwrap_or(&[]);
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nUser-Agent: DiskWarden/{}\r\nAccept: application/json\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        routes::VERSION,
        payload.len()
    )
    .into_bytes();
    req.extend_from_slice(payload);
    stream.write_all(&req).map_err(|e| format!("отправка: {e}"))?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| format!("чтение ответа: {e}"))?;
    let head_end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| "сервер закрыл соединение без ответа".to_string())?;
    let head = String::from_utf8_lossy(&raw[..head_end]);
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or_else(|| "некорректный HTTP-ответ".to_string())?;
    let mut body_bytes = raw[head_end + 4..].to_vec();
    // если chunked — раскодировать
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body_bytes = decode_chunked(&body_bytes);
    }
    Ok(HttpResp { status, body: body_bytes })
}

fn decode_chunked(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 <= data.len() {
        let Some(rel) = data[i..].windows(2).position(|w| w == b"\r\n") else { break };
        let line = String::from_utf8_lossy(&data[i..i + rel]);
        let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
        i += rel + 2;
        if size == 0 || i + size > data.len() {
            break;
        }
        out.extend_from_slice(&data[i..i + size]);
        i += size + 2;
    }
    out
}

/// Одноразовое применение настроек, записанных установщиком службы в
/// `%ProgramData%\DiskWarden\install-settings.ini` (ключ=значение, UTF-8).
/// Пароль веба в файле лежит открытым текстом и сразу заменяется хэшем.
pub fn apply_install_settings(conn: &rusqlite::Connection) {
    let Some(dir) = db::data_dir() else { return };
    let path = dir.join("install-settings.ini");
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        let v = v.trim();
        match k {
            "lanAccess" => { let _ = db::set_setting(conn, "lanAccess", if v == "1" || v.eq_ignore_ascii_case("true") { "true" } else { "false" }); }
            "webPort" => {
                if let Ok(p) = v.parse::<i64>() {
                    let _ = db::set_setting(conn, "webPort", &p.clamp(1024, 65535).to_string());
                }
            }
            "webPassword" => {
                if !v.is_empty() {
                    let _ = db::set_setting(conn, "webPasswordHash", &crate::webaccess::hash_password(v));
                }
            }
            "apiEnabled" => { let _ = db::set_setting(conn, "apiEnabled", if v == "1" || v.eq_ignore_ascii_case("true") { "true" } else { "false" }); }
            "dwmServer" => {
                let _ = db::set_setting(conn, "dwmServer", v);
                let _ = db::set_setting(conn, "dwmStatus", if v.is_empty() { "not_configured" } else { "connecting" });
            }
            "dwmPort" => {
                if let Ok(p) = v.parse::<i64>() {
                    let _ = db::set_setting(conn, "dwmPort", &p.clamp(1, 65535).to_string());
                }
            }
            _ => {}
        }
    }
    // доступ из локальной сети: сразу разрешаем порт в брандмауэре
    // (служба работает от LocalSystem и может менять правило)
    let s = db::get_settings(conn);
    if s.lanAccess {
        if let Ok(exe) = std::env::current_exe() {
            let _ = crate::webaccess::set_firewall_rule(&exe, s.webPort as u16, true);
        }
    }
    // файл с паролем больше не нужен
    let _ = std::fs::remove_file(&path);
}
