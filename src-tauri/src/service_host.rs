// Служба DiskWarden: фоновый backend, работающий постоянно (LocalSystem).
// Собирает данные мониторинга, выполняет правила/расписания, обслуживает
// запросы тонкого клиента по именованному пайпу — без сетевых портов.
//
// Режимы (один exe — DiskWarden.exe):
//   --service            — как служба Windows (через SCM)
//   --service --console  — консольный режим (отладка, без SCM)
//   --install-service    — установить/обновить службу (нужны права администратора)
//   --uninstall-service  — остановить и удалить службу
//   (без аргументов)     — тонкий клиент (GUI), см. main.rs

#[cfg(windows)]
pub use windows_impl::*;

#[cfg(windows)]
mod windows_impl {
    use crate::ipc::{self, IpcRequest, IpcResponse};
    use crate::routes::{self, SharedState};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::System::Services::{
        OpenSCManagerW, RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        SERVICE_ACCEPT_STOP, SERVICE_CONTROL_CONTINUE, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN,
        SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE,
        SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
        SC_MANAGER_ALL_ACCESS,
    };

    pub const SVC_NAME: &str = "DiskWardenService";
    const SVC_DISPLAY: &str = "Служба DiskWarden";
    const SVC_DESC: &str = "Фоновый мониторинг дисков, очистка и правила по расписанию. Отдаёт данные клиенту DiskWarden по локальному каналу.";

    static STOP_FLAG: AtomicBool = AtomicBool::new(false);
    static STATUS_HANDLE: Mutex<Option<isize>> = Mutex::new(None);

    // ───────────────────────── точка входа ─────────────────────────

    /// Обработать аргументы службы. true — режим службы (процесс им и
    /// завершается), false — это запуск клиента.
    pub fn handle_args(args: &[String]) -> bool {
        match args.first().map(String::as_str) {
            Some("--install-service") => std::process::exit(install_service()),
            // помощник перезапуска службы (запускает сама служба по POST /api/service/restart)
            Some("--restart-service") => std::process::exit(if crate::svcctl::restart() { 0 } else { 1 }),
            Some("--uninstall-service") => std::process::exit(uninstall_service()),
            Some("--service") => {
                let console = args.iter().any(|a| a == "--console");
                if console {
                    run_console();
                } else if let Err(e) = run_as_service() {
                    eprintln!("Служба запускается только через SCM. Для отладки: --service --console. Ошибка: {e}");
                    std::process::exit(1);
                }
                true
            }
            _ => false,
        }
    }

    // ───────────────────────── backend ─────────────────────────

    /// Поднять backend службы: ядро, движок, сэмплер, опциональный сетевой
    /// слушатель и пайп-сервер IPC. Возвращает (стоп-флаг IPC, рантайм).
    fn start_backend() -> (Arc<AtomicBool>, tokio::runtime::Runtime) {
        crate::init_core();
        // Служба настраивает себя (под LocalSystem): рекавери SCM — перезапуск после
        // сбоя, право клиента без прав администратора запускать и останавливать её,
        // тип запуска из настройки «фоновый сбор данных».
        {
            let conn = crate::db::open();
            let background = crate::db::get_settings(&conn).serviceBackground;
            drop(conn);
            crate::svcctl::self_configure(background);
        }
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");

        let state: SharedState = Arc::new(routes::AppState {
            db: crate::db::Db(Mutex::new(crate::db::open())),
            ui_dir: crate::headless::ui_dir_for_service(),
            started_at: crate::db::now_ms(),
            app: None,
            sessions: Default::default(),
            pending: Default::default(),
            nonces: Default::default(),
            port: Default::default(),
        });

        // движок правил/истории и сэмплер активности — как в headless
        crate::engine::spawn(Arc::new(crate::db::Db(Mutex::new(crate::db::open()))));
        crate::activity::spawn();
        // исходящая связь службы с сервером DWM (работает и при закрытом приложении)
        crate::dwm::spawn(state.clone());

        // Сетевой слушатель:
        //  • webEnabled — локальный веб/API на 127.0.0.1 (даже без доступа из LAN);
        //  • lanAccess — открывает его в сети (0.0.0.0) и добавляет правило брандмауэра.
        // По умолчанию служба не занимает портов: клиент ходит по пайпу.
        let net_state = state.clone();
        let rt_for_net = rt.handle().clone();
        std::thread::spawn(move || {
            let s = routes::settings_dto_pub(&net_state, true);
            if !s.web_enabled {
                return;
            }
            if let Ok(exe) = std::env::current_exe() {
                let _ = crate::webaccess::set_firewall_rule(&exe, s.webPort as u16, s.lanAccess);
            }
            if let Err(e) = rt_for_net.block_on(routes::serve(net_state)) {
                eprintln!("[service] сетевой слушатель: {e}");
            }
        });

        // Пайп-сервер IPC: запрос клиента → routes::dispatch_api.
        // gate() не нужен — доступ ограничен дескриптором безопасности пайпа.
        let handle = rt.handle().clone();
        let ipc_state = state.clone();
        let stop = ipc::server::spawn(Arc::new(move |req: &IpcRequest| {
            let body = req.body().unwrap_or_default();
            // Внутренний канал клиент → служба: сетевые диски пользовательской
            // сессии (в HTTP-роутер этот путь не попадает — только через пайп).
            if req.method == "POST" && req.path.split('?').next() == Some("/api/internal/client-disks") {
                return match serde_json::from_slice::<Vec<crate::dto::RealDisk>>(&body) {
                    Ok(list) => {
                        crate::disks::set_client_disks(list);
                        IpcResponse::new(204, None, b"")
                    }
                    Err(e) => IpcResponse::new(
                        400,
                        Some("application/json".into()),
                        serde_json::json!({ "error": e.to_string() }).to_string().as_bytes(),
                    ),
                };
            }
            let route = req.path.split('?').next().unwrap_or("");
            // Задачи для клиентской сессии (правила над сетевыми дисками/путями).
            if req.method == "GET" && route == "/api/internal/client-jobs" {
                let conn = ipc_state.db.0.lock().unwrap_or_else(|p| p.into_inner());
                let jobs: Vec<serde_json::Value> = conn
                    .prepare("SELECT id,kind,targetId,reason FROM ClientJob ORDER BY createdAt LIMIT 50")
                    .and_then(|mut st| st.query_map([], |r| Ok(serde_json::json!({
                        "id": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?,
                        "targetId": r.get::<_, String>(2)?, "reason": r.get::<_, Option<String>>(3)?,
                    }))).map(|rows| rows.flatten().collect()))
                    .unwrap_or_default();
                return IpcResponse::new(200, Some("application/json".into()), serde_json::json!(jobs).to_string().as_bytes());
            }
            if req.method == "POST" && route == "/api/internal/client-jobs/done" {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body) {
                    if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
                        let conn = ipc_state.db.0.lock().unwrap_or_else(|p| p.into_inner());
                        let _ = conn.execute("DELETE FROM ClientJob WHERE id=?1", [id]);
                    }
                }
                return IpcResponse::new(204, None, b"");
            }
            // heartbeat клиента: приложение открыто → проверки дисков с полным темпом
            if req.method == "POST" && route == "/api/internal/presence" {
                crate::presence::touch();
                return IpcResponse::new(204, None, b"");
            }
            // клиент просит остановить службу (нет прав на ControlService):
            // это чистая остановка — SCM получит «остановлена» с кодом 0
            if req.method == "POST" && route == "/api/internal/shutdown" {
                STOP_FLAG.store(true, Ordering::SeqCst);
                return IpcResponse::new(202, Some("application/json".into()), b"{}");
            }
            crate::presence::touch();
            let st = ipc_state.clone();
            let method = req.method.clone();
            let path = req.path.clone();
            // поток пайпа — блокирующий; роутер async → block_on на общем рантайме
            let (status, bytes) = handle.block_on(routes::dispatch_api(&st, &method, &path, body));
            IpcResponse::new(status, Some("application/json".into()), &bytes)
        }));
        (stop, rt)
    }

    /// Консольный режим: backend без SCM, до Ctrl+C.
    pub fn run_console() {
        println!("DiskWarden service: консольный режим, пайп {}", ipc::IPC_PIPE_NAME);
        let (stop, rt) = start_backend();
        loop {
            if STOP_FLAG.load(Ordering::SeqCst) || crate::presence::should_exit() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        crate::ops::ocr_pack::sidecar_stop("остановка службы");
        stop.store(true, Ordering::SeqCst);
        rt.shutdown_timeout(Duration::from_secs(5));
    }

    // ───────────────────────── SCM ─────────────────────────

    extern "system" fn svc_main(_argc: u32, _argv: *mut windows::core::PWSTR) {
        unsafe {
            let name = to_wide(SVC_NAME);
            let h = RegisterServiceCtrlHandlerExW(PCWSTR(name.as_ptr()), Some(handler_ex), None).unwrap_or_default();
            *STATUS_HANDLE.lock().unwrap() = Some(h.0 as isize);
        }
        set_status(SERVICE_RUNNING);
        let (stop, rt) = start_backend();
        loop {
            if STOP_FLAG.load(Ordering::SeqCst) || crate::presence::should_exit() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        stop.store(true, Ordering::SeqCst);
        crate::ops::ocr_pack::sidecar_stop("остановка службы");
        rt.shutdown_timeout(Duration::from_secs(5));
        if crate::presence::should_exit() {
            crate::db::log_event(
                &crate::db::open(),
                "system",
                "info",
                "Служба остановлена: приложение закрыто, фоновый сбор данных выключен в настройках",
                None,
            );
        }
        set_status(SERVICE_STOPPED);
    }

    extern "system" fn handler_ex(ctrl: u32, _etype: u32, _edata: *mut core::ffi::c_void, _ctx: *mut core::ffi::c_void) -> u32 {
        match ctrl {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                // статус STOPPED выставит svc_main после остановки backend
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

    /// Запуск как служба через SCM-диспетчер. Err — если не из SCM.
    pub fn run_as_service() -> windows::core::Result<()> {
        unsafe {
            let name = to_wide(SVC_NAME);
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

    // ───────────────────────── установка / удаление ─────────────────────────

    fn with_scm<T>(f: impl FnOnce(windows::Win32::System::Services::SC_HANDLE) -> windows::core::Result<T>) -> windows::core::Result<T> {
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)?;
            let r = f(scm);
            let _ = windows::Win32::System::Services::CloseServiceHandle(scm);
            r
        }
    }

    fn stop_and_wait(svc: windows::Win32::System::Services::SC_HANDLE) {
        use windows::Win32::System::Services::{ControlService, QueryServiceStatus};
        unsafe {
            let mut st = SERVICE_STATUS::default();
            let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut st);
            // дождаться остановки: иначе процесс службы останется жить и
            // заблокирует exe при замене/удалении файлов
            for _ in 0..40 {
                let mut cur = SERVICE_STATUS::default();
                if QueryServiceStatus(svc, &mut cur).is_ok() && cur.dwCurrentState == SERVICE_STOPPED {
                    return;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }

    /// Установить или обновить службу и запустить её. 0 — успех, 1 — ошибка.
    pub fn install_service() -> i32 {
        use windows::Win32::System::Services::{
            ChangeServiceConfigW, CreateServiceW, OpenServiceW, StartServiceW, SERVICE_ALL_ACCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL, SERVICE_NO_CHANGE,
        };
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Не удалось определить путь exe: {e}");
                return 1;
            }
        };
        // Служба запускает этот же exe с ключом --service; кавычки — пути с пробелами
        let bin_path = format!("\"{}\" --service", exe.display());
        let r = with_scm(|scm| unsafe {
            let name = to_wide(SVC_NAME);
            // тип запуска: автоматический (служба работает с старта системы)
            let start_type = SERVICE_AUTO_START;
            // уже установлена (обновление/переустановка) — обновляем путь и перезапускаем
            if let Ok(svc) = OpenServiceW(scm, PCWSTR(name.as_ptr()), SERVICE_ALL_ACCESS) {
                stop_and_wait(svc);
                let bp = to_wide(&bin_path);
                // SERVICE_NO_CHANGE — нетипизированная u32; функции нужны типы-обёртки
                ChangeServiceConfigW(
                    svc,
                    windows::Win32::System::Services::ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                    start_type,
                    windows::Win32::System::Services::SERVICE_ERROR(SERVICE_NO_CHANGE),
                    PCWSTR(bp.as_ptr()),
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                )?;
                set_description(svc);
                crate::svcctl::apply_recovery(svc);
                crate::svcctl::apply_client_access(svc);
                StartServiceW(svc, None).ok();
                return Ok(());
            }
            let disp = to_wide(SVC_DISPLAY);
            let bp = to_wide(&bin_path);
            let svc = CreateServiceW(
                scm,
                PCWSTR(name.as_ptr()),
                PCWSTR(disp.as_ptr()),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                start_type,
                SERVICE_ERROR_NORMAL,
                PCWSTR(bp.as_ptr()),
                None,
                None,
                None,
                None,
                None,
            )?;
            set_description(svc);
            crate::svcctl::apply_recovery(svc);
            crate::svcctl::apply_client_access(svc);
            StartServiceW(svc, None).ok();
            Ok(())
        });
        match r {
            Ok(()) => {
                println!("Служба {SVC_NAME} установлена и запущена.");
                0
            }
            Err(e) => {
                eprintln!("Не удалось установить службу: {e}");
                1
            }
        }
    }

    unsafe fn set_description(svc: windows::Win32::System::Services::SC_HANDLE) {
        use windows::Win32::System::Services::{ChangeServiceConfig2W, SERVICE_CONFIG_DESCRIPTION, SERVICE_DESCRIPTIONW};
        let wide: Vec<u16> = SVC_DESC.encode_utf16().chain(std::iter::once(0)).collect();
        // строка должна жить до вызова — копия в leaked-памяти (одноразовая операция установки)
        let desc = SERVICE_DESCRIPTIONW { lpDescription: windows::core::PWSTR(Box::leak(wide.into_boxed_slice()).as_mut_ptr()) };
        let _ = ChangeServiceConfig2W(svc, SERVICE_CONFIG_DESCRIPTION, Some(&desc as *const _ as *const core::ffi::c_void));
    }

    /// Остановить и удалить службу. 0 — успех (в т.ч. если службы нет), 1 — ошибка.
    pub fn uninstall_service() -> i32 {
        use windows::Win32::System::Services::{DeleteService, OpenServiceW, SERVICE_ALL_ACCESS};
        let r = with_scm(|scm| unsafe {
            let name = to_wide(SVC_NAME);
            let svc = match OpenServiceW(scm, PCWSTR(name.as_ptr()), SERVICE_ALL_ACCESS) {
                Ok(s) => s,
                // службы нет — удалять нечего, это не ошибка (удаление программы)
                Err(_) => return Ok(()),
            };
            stop_and_wait(svc);
            DeleteService(svc)?;
            Ok(())
        });
        match r {
            Ok(()) => {
                println!("Служба {SVC_NAME} удалена.");
                0
            }
            Err(e) => {
                eprintln!("Не удалось удалить службу: {e}");
                1
            }
        }
    }

    pub fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}
