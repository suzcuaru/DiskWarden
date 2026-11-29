// dw-service — привилегированная служба DiskWarden (LocalSystem).
// Архитектура как у Argus: UI работает обычным пользователем, привилегированные
// операции (SMART-чтение через storage-ioctl) выполняет служба и отдаёт
// результаты по именованному пайпу \\.\pipe\diskwarden-smart.
//
// Режимы запуска:
//   dw-service                       — как служба Windows (SCM)
//   dw-service --console             — консольный режим (отладка)
//   dw-service --install             — установить службу (нужны права админа)
//   dw-service --uninstall           — удалить службу
//
// Служба существует только в Windows: на других ОС бинарник собирается,
// но запускается с подсказкой и завершается.
#![cfg_attr(windows, windows_subsystem = "windows")]

// пути у корня крейта: файлы service/* ссылаются на crate::dto / crate::smart_core
#[cfg(windows)]
#[path = "dto.rs"]
pub mod dto;
#[cfg(windows)]
#[path = "service.rs"]
mod service;
#[cfg(windows)]
#[path = "service/smart_core.rs"]
mod smart_core;
#[cfg(windows)]
#[path = "service/server.rs"]
mod server;

#[cfg(windows)]
const PIPE_NAME: &str = r"\\.\pipe\diskwarden-smart";
#[cfg(windows)]
const SVC_NAME: &str = "DiskWardenService";
#[cfg(windows)]
const SVC_DISPLAY: &str = "Служба DiskWarden";
#[cfg(windows)]
const SVC_DESC: &str = "Выполняет привилегированные операции DiskWarden (чтение SMART/температур дисков) и отдаёт результаты локальным приложениям.";

#[cfg(windows)]
fn main() {
    use std::time::Duration;

    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("--install") => {
            install_service();
        }
        Some("--uninstall") => {
            uninstall_service();
        }
        Some("--console") => {
            println!("dw-service: консольный режим, пайп {PIPE_NAME}");
            server::run_pipe_server();
        }
        _ => {
            // как служба
            match server::run_as_service() {
                Ok(_) => {}
                Err(e) => {
                    // запуск не из SCM (двойной клик) — подсказка
                    eprintln!("Запустите с --install для установки службы или --console для отладки. Ошибка SCM: {e}");
                    // не закрываемся мгновенно, чтобы сообщение успело показаться
                    std::thread::sleep(Duration::from_secs(3));
                    std::process::exit(1);
                }
            }
        }
    }
}

/// Не-Windows: служба с именованным пайпом и SCM невозможна.
#[cfg(not(windows))]
fn main() {
    eprintln!("dw-service: служба доступна только в Windows");
    std::process::exit(1);
}

// ───────────────────────── установка/удаление ─────────────────────────

#[cfg(windows)]
fn install_service() {
    let exe = std::env::current_exe().unwrap_or_default();
    let path = format!("\"{}\"", exe.display());
    let ok = server::scm(|scm| unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::System::Services::{
            CreateServiceW, OpenSCManagerW, SERVICE_AUTO_START, SERVICE_ERROR_NORMAL,
            SERVICE_WIN32_OWN_PROCESS,
        };
        let name = to_wide(SVC_NAME);
        let disp = to_wide(SVC_DISPLAY);
        let pathw = to_wide(&path);
        let scdb = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), windows::Win32::System::Services::SC_MANAGER_CREATE_SERVICE)?;
        let svc = CreateServiceW(
            scdb,
            PCWSTR(name.as_ptr()),
            PCWSTR(disp.as_ptr()),
            windows::Win32::System::Services::SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            PCWSTR(pathw.as_ptr()),
            None, None, None, None, None,
        )?;
        // описание
        let _ = windows::Win32::System::Services::ChangeServiceConfig2W(
            svc,
            windows::Win32::System::Services::SERVICE_CONFIG(1),
            Some(&server::service_description_ptr(SVC_DESC) as *const _ as *const core::ffi::c_void),
        );
        // запуск
        let _ = windows::Win32::System::Services::StartServiceW(svc, None);
        Ok(())
    });
    match ok {
        Ok(_) => println!("Служба {SVC_NAME} установлена и запущена."),
        Err(e) => {
            eprintln!("Не удалось установить службу: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
fn uninstall_service() {
    let ok = server::scm(|scm| unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::System::Services::{DeleteService, OpenSCManagerW, OpenServiceW, SERVICE_ALL_ACCESS, ControlService, SERVICE_CONTROL_STOP, SERVICE_STATUS};
        let name = to_wide(SVC_NAME);
        let svc = OpenServiceW(scm, PCWSTR(name.as_ptr()), SERVICE_ALL_ACCESS)?;
        // остановить если работает
        let mut st = SERVICE_STATUS::default();
        let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut st);
        let _ = DeleteService(svc);
        Ok(())
    });
    match ok {
        Ok(_) => println!("Служба {SVC_NAME} удалена."),
        Err(e) => {
            eprintln!("Не удалось удалить службу: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
