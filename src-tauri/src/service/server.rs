// Служебная машина dw-service: SCM-диспетчер и пайп-сервер SMART-снимков.
// Компилируется только в бинарнике dw-service (см. service_main.rs).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Services::{
    OpenSCManagerW, StartServiceCtrlDispatcherW, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_CONTINUE, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN,
    SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STATUS,
    SERVICE_STATUS_HANDLE, SERVICE_STATUS_CURRENT_STATE, SERVICE_STOPPED,
    SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SC_MANAGER_ALL_ACCESS,
};

use crate::{to_wide, PIPE_NAME, SVC_NAME};

static STOP_FLAG: AtomicBool = AtomicBool::new(false);
static STATUS_HANDLE: Mutex<Option<isize>> = Mutex::new(None);

/// Выполнить операцию с подключением к SCM.
pub fn scm<T>(f: impl FnOnce(windows::Win32::System::Services::SC_HANDLE) -> windows::core::Result<T>) -> windows::core::Result<T> {
    unsafe {
        let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)?;
        let r = f(scm);
        let _ = windows::Win32::System::Services::CloseServiceHandle(scm);
        r
    }
}


/// Указатель на SERVICE_DESCRIPTIONW (для ChangeServiceConfig2W).
pub fn service_description_ptr(desc: &str) -> windows::Win32::System::Services::SERVICE_DESCRIPTIONW {
    let wide: Vec<u16> = desc.encode_utf16().chain(std::iter::once(0)).collect();
    // строки живут в 'static (литералы/копии утекаем — одноразовая установка)
    let leaked = wide.leak().as_mut_ptr();
    windows::Win32::System::Services::SERVICE_DESCRIPTIONW { lpDescription: windows::core::PWSTR(leaked) }
}


// Главная функция службы: SCM вызывает её после StartServiceCtrlDispatcherW.
extern "system" fn svc_main(_argc: u32, _argv: *mut windows::core::PWSTR) {
    run_service_loop();
}


extern "system" fn service_handler_entry(_argc: u32, _argv: *mut windows::core::PWSTR) {
    run_service_loop();
}


extern "system" fn handler_ex(ctrl: u32, _etype: u32, _edata: *mut core::ffi::c_void, _ctx: *mut core::ffi::c_void) -> u32 {
    match ctrl {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            STOP_FLAG.store(true, Ordering::SeqCst);
            set_status(SERVICE_STOPPED, 0);
            0
        }
        SERVICE_CONTROL_CONTINUE | SERVICE_CONTROL_INTERROGATE => {
            set_status(SERVICE_RUNNING, 0);
            0
        }
        _ => 0,
    }
}

fn set_status(state: SERVICE_STATUS_CURRENT_STATE, wait: u32) {
    if let Some(ptr) = *STATUS_HANDLE.lock().unwrap() {
        let h = SERVICE_STATUS_HANDLE(ptr as *mut core::ffi::c_void);
        let st = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP } else { 0 },
            dwWin32ExitCode: 0,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: 0,
            dwWaitHint: wait,
        };
        unsafe {
            let _ = windows::Win32::System::Services::SetServiceStatus(h, &st);
        }
    }
}

extern "system" fn service_handler_real(_: u32, _: *mut *mut u16) {}


fn run_service_loop() {
    unsafe {
        let h = windows::Win32::System::Services::RegisterServiceCtrlHandlerExW(
            PCWSTR(to_wide(SVC_NAME).as_ptr()),
            Some(handler_ex),
            None,
        )
        .unwrap_or_default();
        *STATUS_HANDLE.lock().unwrap() = Some(h.0 as isize);
        set_status(SERVICE_RUNNING, 0);
    }
    run_pipe_server();
    set_status(SERVICE_STOPPED, 0);
}

/// Запуск как служба через SCM-диспетчер. Err — если не из SCM.
pub fn run_as_service() -> windows::core::Result<()> {
    unsafe {
        let name = to_wide(SVC_NAME);
        let mut table = [SERVICE_TABLE_ENTRYW {
            lpServiceName: windows::core::PWSTR(name.as_ptr() as _),
            lpServiceProc: Some(svc_main),
        }, SERVICE_TABLE_ENTRYW {
            lpServiceName: windows::core::PWSTR::null(),
            lpServiceProc: None,
        }];
        let ok = StartServiceCtrlDispatcherW(table.as_mut_ptr());
        if ok.is_ok() {
            Ok(())
        } else {
            Err(windows::core::Error::from_win32())
        }
    }
}


// ───────────────────────── Пайп-сервер ─────────────────────────

/// Протокол: клиент присылает букву тома ("C:"), служба отвечает JSON-снимком
/// DiskSmart (см. smart_core::DiskSmart, serde-совместимые поля).
pub fn run_pipe_server() {
    loop {
        if STOP_FLAG.load(Ordering::SeqCst) {
            return;
        }
        match serve_one() {
            Ok(_) => {}
            Err(e) => {
                // пайп мог быть сломан клиентом — ждём и пересоздаём
                let _ = e;
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
}

fn serve_one() -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::FlushFileBuffers;
    use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe,
        PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};

    const OPEN_EXISTING: u32 = 3;
    unsafe {
        let wname: Vec<u16> = PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
        // inbound: клиент пишет запрос; ответ клиент забирает из второго пайпа
        // для простоты — duplex: используем PIPE_ACCESS_DUPLEX
        // SECURITY: доступ Всем (SDDL D:(A;;GRGW;;;WD)) — клиенты от обычного пользователя
        let sddl = to_wide(r"D:(A;;GRGW;;;WD)");
        let mut sd = windows::Win32::Security::PSECURITY_DESCRIPTOR::default();
        let _ = windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW(
            windows::core::PCWSTR(sddl.as_ptr()),
            windows::Win32::Security::Authorization::SDDL_REVISION_1,
            &mut sd,
            None,
        );
        let da = windows::Win32::Security::SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<windows::Win32::Security::SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: windows::Win32::Foundation::FALSE,
        };
        let h = CreateNamedPipeW(
            PCWSTR(wname.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            512 * 1024,
            4096,
            0,
            Some(&da),
        );
        if h.is_invalid() {
            return Err(std::io::Error::last_os_error());
        }
        let connected = ConnectNamedPipe(h, None).is_ok() || std::io::Error::last_os_error().raw_os_error() == Some(535); // ERROR_PIPE_CONNECTED
        if !connected {
            CloseHandle(h).ok();
            return Ok(());
        }
        // чтение запроса: одна строка-буква тома
        let mut req = vec![0u8; 16];
        let n = read_exact_upto(h, &mut req).unwrap_or(0);
        let letter = String::from_utf8_lossy(&req[..n]).trim().to_string();

        // "*" — снимок всех дисков; иначе одна буква тома
        let resp = if letter == "*" {
            serde_json::to_vec(&crate::smart_core::read_all()).unwrap_or_default()
        } else {
            serde_json::to_vec(&crate::smart_core::read_smart_for(&letter)).unwrap_or_default()
        };
        // сериализация: serde_json структуры smart_core (поля DTO-совместимые)
        // (resp вычислен выше: карта "*" или одиночный снимок)

        // запись ответа в тот же пайп (duplex)
        write_all_handle(h, &(resp.len() as u32).to_le_bytes());
        write_all_handle(h, &resp);
        FlushFileBuffers(h).ok();
        DisconnectNamedPipe(h).ok();
        CloseHandle(h).ok();
        Ok(())
    }
}

fn read_exact_upto(h: HANDLE, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    let mut got_any = false;
    while total < buf.len() {
        let mut tmp = [0u8; 16];
        let n = read_handle(h, &mut tmp)?;
        if n == 0 {
            break;
        }
        got_any = true;
        let end = (total + n).min(buf.len());
        buf[total..end].copy_from_slice(&tmp[..end - total]);
        total = end;
        // запрос короткий: завершаем на newline
        if tmp[..n].contains(&b'\n') {
            break;
        }
        if total >= buf.len() {
            break;
        }
    }
    Ok(if got_any { total } else { 0 })
}

fn read_handle(h: HANDLE, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut read: u32 = 0;
    unsafe {
        windows::Win32::Storage::FileSystem::ReadFile(h, Some(buf), Some(&mut read as *mut u32), None)?;
    }
    Ok(read as usize)
}

fn write_all_handle(h: HANDLE, mut data: &[u8]) -> bool {
    while !data.is_empty() {
        let mut written: u32 = 0;
        let ok = unsafe {
            windows::Win32::Storage::FileSystem::WriteFile(h, Some(data), Some(&mut written as *mut u32), None)
        };
        if ok.is_err() || written == 0 {
            return false;
        }
        data = &data[written as usize..];
    }
    true
}

// вспомогательное для service_main (переиспользуем через pub(crate))

