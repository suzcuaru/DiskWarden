// Веб-служба DiskWarden (DiskWardenWebService): отдельный процесс, который
// терминирует HTTPS и проксирует каждый запрос в backend-службу по пайпу IPC.
// Здесь нет БД, ядра, движка правил и мониторинга: падение или перезапуск
// веба не роняет backend, и наоборот. Режимы:
//   --web-service            — как служба Windows (через SCM)
//   --web-service --console  — консольный режим (отладка)
//   --web                    — то же, что --web-service --console
// Настройки (webEnabled, webPort, lanAccess) читаются у службы через IPC.

use crate::ipc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const WEB_SVC_NAME: &str = "DiskWardenWebService";
pub const WEB_SVC_DISPLAY: &str = "Служба веб-интерфейса DiskWarden";
pub const WEB_SVC_DESC: &str =
    "Веб-интерфейс и HTTPS/API DiskWarden. Работает отдельным процессом и обращается к фоновой службе по локальному каналу.";

#[cfg(windows)]
static STOP_FLAG: AtomicBool = AtomicBool::new(false);
static RESTART_FLAG: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
struct WebCfg {
    enabled: bool,
    port: u16,
    lan: bool,
}

/// Прочитать конфигурацию веба у backend-службы (None — служба недоступна).
fn fetch_cfg() -> Option<WebCfg> {
    let v = ipc::api_get("/api/internal/web-config")?;
    Some(WebCfg {
        enabled: v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false),
        port: v.get("port").and_then(|x| x.as_u64()).unwrap_or(8477) as u16,
        lan: v.get("lanAccess").and_then(|x| x.as_bool()).unwrap_or(false),
    })
}

fn report_port(port: u16) {
    let _ = ipc::api_call("POST", "/api/internal/web-port", Some(serde_json::json!({ "port": port })));
}

/// Следить за настройками службы: при смене порта/доступа/выключении веба
/// поднять RESTART_FLAG, чтобы текущий слушатель аккуратно завершился.
fn start_watcher() {
    std::thread::spawn(|| {
        let mut last = fetch_cfg();
        loop {
            if STOP_FLAG.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
            let cur = fetch_cfg();
            if cur != last {
                last = cur;
                RESTART_FLAG.store(true, Ordering::SeqCst);
            }
        }
    });
}

async fn shutdown_signal() {
    loop {
        if STOP_FLAG.load(Ordering::SeqCst) || RESTART_FLAG.swap(false, Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn json_error(status: axum::http::StatusCode, msg: &str, flag: Option<&str>) -> axum::response::Response {
    use axum::response::IntoResponse;
    let mut v = serde_json::json!({ "error": msg });
    if let Some(f) = flag {
        v[f] = serde_json::Value::Bool(true);
    }
    (status, axum::Json(v)).into_response()
}

/// Один HTTP-запрос от браузера: упаковать и отправить в службу по пайпу.
async fn handle_http(
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<crate::tls::PeerAddr>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let method = req.method().as_str().to_string();
    let path = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".into());
    let mut headers: Vec<(String, String)> = Vec::new();
    for (k, v) in req.headers() {
        let name = k.as_str().to_ascii_lowercase();
        // заголовки соединения и длины тела формирует сам сервер
        if matches!(
            name.as_str(),
            "connection" | "keep-alive" | "transfer-encoding" | "upgrade" | "content-length" | "proxy-connection"
        ) {
            continue;
        }
        if let Ok(vs) = v.to_str() {
            headers.push((name, vs.to_string()));
        }
    }
    let body = match axum::body::to_bytes(req.into_body(), 128 * 1024 * 1024).await {
        Ok(b) => b.to_vec(),
        Err(_) => return json_error(axum::http::StatusCode::BAD_REQUEST, "слишком большой запрос", None),
    };
    let payload = serde_json::json!({
        "method": method,
        "path": path,
        "headers": headers,
        "bodyB64": ipc::frame::b64_encode(&body),
        "peerIp": peer.ip().to_string(),
        "peerPort": peer.0.port(),
    })
    .to_string()
    .into_bytes();
    let ipc_req = ipc::IpcRequest::new("POST", "/api/internal/web-request", &payload);
    let read_secs = ipc::client::read_timeout_secs(&path);
    let res = tokio::task::spawn_blocking(move || ipc::client::call(&ipc_req, 5_000, read_secs)).await;
    let resp = match res {
        Ok(Ok(r)) => r,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::TimedOut => {
            return json_error(axum::http::StatusCode::GATEWAY_TIMEOUT, "Служба DiskWarden не успевает ответить", Some("serviceBusy"));
        }
        _ => {
            return json_error(axum::http::StatusCode::SERVICE_UNAVAILABLE, "Служба DiskWarden не запущена", Some("serviceDown"));
        }
    };
    if resp.status != 200 {
        return json_error(axum::http::StatusCode::BAD_GATEWAY, "Ошибка обмена со службой DiskWarden", None);
    }
    let raw = match resp.body() {
        Ok(b) => b,
        Err(_) => return json_error(axum::http::StatusCode::BAD_GATEWAY, "Повреждённый ответ службы", None),
    };
    let v: serde_json::Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(_) => return json_error(axum::http::StatusCode::BAD_GATEWAY, "Повреждённый ответ службы", None),
    };
    let status = axum::http::StatusCode::from_u16(v.get("status").and_then(|x| x.as_u64()).unwrap_or(500) as u16)
        .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    let out_body = v
        .get("bodyB64")
        .and_then(|x| x.as_str())
        .and_then(|s| ipc::frame::b64_decode(s).ok())
        .unwrap_or_default();
    let mut builder = axum::http::Response::builder().status(status);
    if let Some(arr) = v.get("headers").and_then(|x| x.as_array()) {
        for pair in arr {
            let k = pair.get(0).and_then(|x| x.as_str());
            let val = pair.get(1).and_then(|x| x.as_str());
            if let (Some(k), Some(val)) = (k, val) {
                if matches!(
                    k.to_ascii_lowercase().as_str(),
                    "content-length" | "transfer-encoding" | "connection"
                ) {
                    continue;
                }
                if let (Ok(hn), Ok(hv)) = (axum::http::HeaderName::try_from(k), axum::http::HeaderValue::from_str(val)) {
                    builder = builder.header(hn, hv);
                }
            }
        }
    }
    match builder.body(axum::body::Body::from(out_body)) {
        Ok(r) => r.into_response(),
        Err(_) => json_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "Ошибка формирования ответа", None),
    }
}

fn web_router() -> axum::Router {
    axum::Router::new().fallback(handle_http)
}

/// Основной цикл веб-службы: дождаться backend по IPC, поднять HTTPS-слушатель,
/// перезапускать его при смене настроек. Возвращается при остановке службы.
fn run_loop() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime веб-службы");
    start_watcher();
    std::thread::spawn(|| {
        let _ = crate::tls::install_trust();
    });
    loop {
        #[cfg(windows)]
        if STOP_FLAG.load(Ordering::SeqCst) {
            break;
        }
        let cfg = match fetch_cfg() {
            Some(c) => c,
            None => {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
        };
        if !cfg.enabled {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = crate::webaccess::set_firewall_rule(&exe, cfg.port, cfg.lan);
        }
        let host = if cfg.lan { "0.0.0.0" } else { "127.0.0.1" };
        let want = std::env::var("DW_PORT")
            .or_else(|_| std::env::var("DW_HTTP_PORT"))
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p > 0)
            .unwrap_or(cfg.port);
        let std_listener = match std::net::TcpListener::bind((host, want)) {
            Ok(l) => l,
            Err(_) => match std::net::TcpListener::bind((host, 0)) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("[web] не удалось открыть порт: {e}");
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            },
        };
        let port = match std_listener.local_addr() {
            Ok(a) => a.port(),
            Err(_) => continue,
        };
        if let Err(_) = std_listener.set_nonblocking(true) {
            continue;
        }
        let listener = match tokio::net::TcpListener::from_std(std_listener) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[web] слушатель: {e}");
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        report_port(port);
        let acceptor = match crate::tls::acceptor() {
            Ok(a) => a,
            Err(e) => {
                eprintln!("[web] HTTPS-сертификат: {e}");
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let tls_listener = crate::tls::TlsListener::new(listener, acceptor);
        RESTART_FLAG.store(false, Ordering::SeqCst);
        let app = web_router();
        rt.block_on(async move {
            let _ = axum::serve(
                tls_listener,
                app.into_make_service_with_connect_info::<crate::tls::PeerAddr>(),
            )
            .with_graceful_shutdown(shutdown_signal())
            .await;
        });
        report_port(0);
    }
}

/// Консольный режим веб-службы (отладка).
pub fn run_console() {
    println!("DiskWarden web: консольный режим, IPC {}", ipc::IPC_PIPE_NAME);
    run_loop();
}

// ───────────────────────── SCM ─────────────────────────

#[cfg(windows)]
mod scm {
    use super::*;
    use std::sync::Mutex;
    use windows::core::PCWSTR;
    use windows::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        SERVICE_ACCEPT_STOP, SERVICE_CONTROL_CONTINUE, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN,
        SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE,
        SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };

    static STATUS_HANDLE: Mutex<Option<isize>> = Mutex::new(None);

    fn set_status(state: SERVICE_STATUS_CURRENT_STATE) {
        if let Some(ptr) = *STATUS_HANDLE.lock().unwrap() {
            let h = SERVICE_STATUS_HANDLE(ptr as *mut core::ffi::c_void);
            let st = SERVICE_STATUS {
                dwServiceType: SERVICE_WIN32_OWN_PROCESS,
                dwCurrentState: state,
                dwControlsAccepted: if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP } else { 0 },
                dwWin32ExitCode: 0,
                dwServiceSpecificExitCode: 0,
                dwCheckPoint: 0,
                dwWaitHint: 0,
            };
            unsafe {
                let _ = SetServiceStatus(h, &st);
            }
        }
    }

    extern "system" fn handler_ex(ctrl: u32, _etype: u32, _edata: *mut core::ffi::c_void, _ctx: *mut core::ffi::c_void) -> u32 {
        match ctrl {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                STOP_FLAG.store(true, Ordering::SeqCst);
                0
            }
            SERVICE_CONTROL_CONTINUE | SERVICE_CONTROL_INTERROGATE => {
                set_status(SERVICE_RUNNING);
                0
            }
            _ => 0,
        }
    }

    extern "system" fn svc_main(_argc: u32, _argv: *mut windows::core::PWSTR) {
        unsafe {
            let name: Vec<u16> = WEB_SVC_NAME.encode_utf16().chain(std::iter::once(0)).collect();
            let h = RegisterServiceCtrlHandlerExW(PCWSTR(name.as_ptr()), Some(handler_ex), None).unwrap_or_default();
            *STATUS_HANDLE.lock().unwrap() = Some(h.0 as isize);
        }
        set_status(SERVICE_RUNNING);
        run_loop();
        set_status(SERVICE_STOPPED);
    }

    pub fn run_as_service() -> windows::core::Result<()> {
        unsafe {
            let name: Vec<u16> = WEB_SVC_NAME.encode_utf16().chain(std::iter::once(0)).collect();
            let mut table = [
                SERVICE_TABLE_ENTRYW { lpServiceName: windows::core::PWSTR(name.as_ptr() as _), lpServiceProc: Some(svc_main) },
                SERVICE_TABLE_ENTRYW { lpServiceName: windows::core::PWSTR::null(), lpServiceProc: None },
            ];
            if StartServiceCtrlDispatcherW(table.as_mut_ptr()).is_ok() {
                Ok(())
            } else {
                Err(windows::core::Error::from_win32())
            }
        }
    }
}

#[cfg(windows)]
pub use scm::run_as_service;
