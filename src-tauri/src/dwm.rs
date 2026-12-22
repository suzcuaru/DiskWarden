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
            "webEnabled" | "localApiEnabled" | "mcpEnabled" => {
                let on = v == "1" || v.eq_ignore_ascii_case("true");
                let _ = db::set_setting(conn, k, if on { "true" } else { "false" });
            }
            // адреса через запятую/точку с запятой/пробел; неверные молча пропускаем —
            // строгая валидация с сообщениями у JSON-конфигурации (apply_install_config)
            "webWhitelist" => {
                let list: Vec<String> = v
                    .split([',', ';', ' '])
                    .map(|s| s.trim())
                    .filter(|s| crate::webaccess::valid_whitelist_entry(s))
                    .map(String::from)
                    .collect();
                let _ = db::set_setting(conn, "webWhitelist", &serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()));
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

/// Одноразовое применение JSON-конфигурации установщика
/// (`%ProgramData%\DiskWarden\install-config.json`). Схема — docs/SERVER-INSTALL.md:
/// плоский объект, все поля необязательны. Ошибки валидации собираются и пишутся в
/// install-config-error.log + журнал; файл при ошибке НЕ удаляется (исправят —
/// применится при следующем старте). При успехе применяется и удаляется.
pub fn apply_install_config(conn: &rusqlite::Connection) {
    let Some(dir) = db::data_dir() else { return };
    let path = dir.join("install-config.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let _ = std::fs::remove_file(dir.join("install-config-error.log"));
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return finish_config_error(conn, &dir, &format!("JSON не разобран: {e}")),
    };
    let Some(obj) = value.as_object() else {
        return finish_config_error(conn, &dir, "Ожидался JSON-объект с полями конфигурации — схема в docs/SERVER-INSTALL.md");
    };
    let mut errors: Vec<String> = Vec::new();

    fn bool_kv(errors: &mut Vec<String>, k: &str, v: &serde_json::Value) -> Option<bool> {
        match v.as_bool() {
            Some(b) => Some(b),
            None => {
                errors.push(format!("«{k}»: ожидалось true/false, получено {v}"));
                None
            }
        }
    }
    fn int_kv(errors: &mut Vec<String>, k: &str, v: &serde_json::Value, min: i64, max: i64) -> Option<i64> {
        match v.as_i64() {
            Some(p) if (min..=max).contains(&p) => Some(p),
            _ => {
                errors.push(format!("«{k}»: ожидалось целое число от {min} до {max}, получено {v}"));
                None
            }
        }
    }
    fn str_kv(errors: &mut Vec<String>, k: &str, v: &serde_json::Value, max: usize) -> Option<String> {
        match v.as_str() {
            Some(s) if !s.trim().is_empty() && s.trim().chars().count() <= max => Some(s.trim().to_string()),
            _ => {
                errors.push(format!("«{k}»: ожидалась непустая строка до {max} символов"));
                None
            }
        }
    };

    let mut web_off = false;
    if let Some(v) = obj.get("webEnabled") {
        if let Some(b) = bool_kv(&mut errors, "webEnabled", v) {
            web_off = !b;
        }
    }
    if let Some(v) = obj.get("lanAccess") {
        if let Some(b) = bool_kv(&mut errors, "lanAccess", v) {
            let _ = db::set_setting(conn, "lanAccess", if b { "true" } else { "false" });
        }
    }
    if let Some(v) = obj.get("webPort") {
        if let Some(p) = int_kv(&mut errors, "webPort", v, 1024, 65535) {
            let _ = db::set_setting(conn, "webPort", &p.to_string());
        }
    }
    if let Some(v) = obj.get("localApiEnabled") {
        if let Some(b) = bool_kv(&mut errors, "localApiEnabled", v) {
            let _ = db::set_setting(conn, "localApiEnabled", if b { "true" } else { "false" });
        }
    }
    if let Some(v) = obj.get("mcpEnabled") {
        if let Some(b) = bool_kv(&mut errors, "mcpEnabled", v) {
            let _ = db::set_setting(conn, "mcpEnabled", if b { "true" } else { "false" });
        }
    }
    if let Some(v) = obj.get("apiEnabled") {
        if let Some(b) = bool_kv(&mut errors, "apiEnabled", v) {
            let _ = db::set_setting(conn, "apiEnabled", if b { "true" } else { "false" });
        }
    }
    if let Some(v) = obj.get("webPassword") {
        if let Some(p) = str_kv(&mut errors, "webPassword", v, 128) {
            let _ = db::set_setting(conn, "webPasswordHash", &crate::webaccess::hash_password(&p));
        }
    }
    if let Some(v) = obj.get("apiKey") {
        if let Some(p) = str_kv(&mut errors, "apiKey", v, 128) {
            if p.chars().count() < 16 {
                errors.push("«apiKey»: ключ короче 16 символов — создайте ключ длиннее или оставьте поле программе".into());
            } else {
                let _ = db::set_setting(conn, "apiKey", &p);
            }
        }
    }
    if let Some(v) = obj.get("dwmServer") {
        if let Some(p) = str_kv(&mut errors, "dwmServer", v, 255) {
            let _ = db::set_setting(conn, "dwmServer", &p);
            let _ = db::set_setting(conn, "dwmStatus", "connecting");
        }
    }
    if let Some(v) = obj.get("dwmPort") {
        if let Some(p) = int_kv(&mut errors, "dwmPort", v, 1, 65535) {
            let _ = db::set_setting(conn, "dwmPort", &p.to_string());
        }
    }
    if let Some(v) = obj.get("webWhitelist") {
        match v.as_array() {
            Some(list) => {
                let mut entries: Vec<String> = Vec::new();
                for (i, x) in list.iter().enumerate() {
                    match x.as_str().map(|s| s.trim()) {
                        Some(s) if crate::webaccess::valid_whitelist_entry(s) => entries.push(s.to_string()),
                        _ => errors.push(format!("«webWhitelist[{i}]»: ожидался IP вида 192.168.1.5 или подсеть 10.0.0.0/24, получено {x}")),
                    }
                }
                if entries.len() == list.len() {
                    entries.sort();
                    entries.dedup();
                    let _ = db::set_setting(conn, "webWhitelist", &serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into()));
                }
            }
            None => errors.push("«webWhitelist»: ожидался массив строк".into()),
        }
    }
    // неизвестные поля не ошибка — просто предупреждение в лог (совместимость вперёд)
    let known = [
        "webEnabled", "lanAccess", "webPort", "localApiEnabled", "mcpEnabled", "apiEnabled",
        "webPassword", "apiKey", "dwmServer", "dwmPort", "webWhitelist",
    ];
    let unknown: Vec<&String> = obj.keys().filter(|k| !known.contains(&k.as_str())).collect();
    if !unknown.is_empty() {
        errors.insert(0, format!("Неизвестные поля (пропущены): {}", unknown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if !errors.is_empty() {
        return finish_config_error(conn, &dir, &errors.join("\n"));
    }
    if web_off {
        // headless «только DWM»: веб и MCP без веба не имеют смысла — гасим
        let _ = db::set_setting(conn, "localApiEnabled", "false");
        let _ = db::set_setting(conn, "mcpEnabled", "false");
    }
    // доступ из сети: открываем порт в брандмауэре, как делает apply_install_settings
    let s = db::get_settings(conn);
    if s.lanAccess {
        if let Ok(exe) = std::env::current_exe() {
            let _ = crate::webaccess::set_firewall_rule(&exe, s.webPort as u16, true);
        }
    }
    db::log_event(conn, "system", "info", "Конфигурация install-config.json применена", None);
    let _ = std::fs::remove_file(&path);
}

/// Ошибка применения install-config.json: пишем install-config-error.log и журнал,
/// сам файл оставляем на месте.
fn finish_config_error(conn: &rusqlite::Connection, dir: &std::path::Path, msg: &str) {
    let _ = std::fs::write(
        dir.join("install-config-error.log"),
        format!("Ошибка применения install-config.json:\n{msg}\nИсправьте файл и перезапустите службу — конфигурация применится при старте.\n"),
    );
    db::log_event(conn, "system", "error", "install-config.json не применён — см. install-config-error.log рядом с базой", None);
}
