// Управление службой DiskWardenService: состояние, запуск, остановка и
// перезапуск из клиента, настройка службы при установке и старте.
//
// Клиент работает БЕЗ прав администратора (манифест asInvoker), поэтому права
// на службу ограничены: интерактивные пользователи могут читать состояние,
// запускать и останавливить службу (см. SERVICE_SDDL). Конфигурацию службы
// (тип запуска, рекавери, DACL) меняют только LocalSystem и администраторы —
// это делает сама служба при старте либо установщик (--install-service).

use serde::Serialize;

/// Состояние службы Windows «Служба DiskWarden».
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    /// служба зарегистрирована в диспетчере служб
    pub installed: bool,
    pub running: bool,
    /// stopped | startPending | stopPending | running | paused | unknown
    pub state: &'static str,
    /// auto | manual | disabled | unknown
    pub start_type: &'static str,
    pub exit_code: u32,
}

impl ServiceStatus {
    const NOT_INSTALLED: ServiceStatus = ServiceStatus {
        installed: false,
        running: false,
        state: "unknown",
        start_type: "unknown",
        exit_code: 0,
    };
}

#[cfg(windows)]
pub use windows_impl::*;

#[cfg(windows)]
mod windows_impl {
    use super::ServiceStatus;
    use crate::service_host::SVC_NAME;
    use std::time::Duration;
    use windows::core::{HRESULT, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_CANNOT_ACCEPT_CTRL, ERROR_SERVICE_NOT_ACTIVE,
    };
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PROTECTED_DACL_SECURITY_INFORMATION};
    use windows::Win32::System::Services::*;

    /// Права на службу. SYSTEM и администраторы — полный доступ; интерактивным
    /// пользователям (IU) — чтение состояния, запуск (RP) и остановка (WP):
    /// клиент с манифестом asInvoker иначе не смог бы поднять упавшую службу.
    /// Изменять конфигурацию службы (DC) и права (WD) они не могут.
    pub const SERVICE_SDDL: &str =
        "D:(A;;GA;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPWPLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;SU)";

    fn wide(s: &str) -> Vec<u16> {
        crate::service_host::to_wide(s)
    }

    fn scm<T>(access: u32, f: impl FnOnce(SC_HANDLE) -> windows::core::Result<T>) -> windows::core::Result<T> {
        unsafe {
            let m = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access)?;
            let r = f(m);
            let _ = CloseServiceHandle(m);
            r
        }
    }

    fn is(e: &windows::core::Error, code: u32) -> bool {
        e.code() == HRESULT::from_win32(code)
    }

    /// Конфигурация службы: тип запуска и строка запуска (`"C:\…\DiskWarden.exe" --service`).
    unsafe fn query_config(svc: SC_HANDLE) -> Option<(SERVICE_START_TYPE, String)> {
        // конфигурация — в буфер переменной длины (строки идут после структуры)
        let mut buf = [0u8; 2048];
        let mut need = 0u32;
        if QueryServiceConfigW(svc, Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW), buf.len() as u32, &mut need).is_err() {
            return None;
        }
        let cfg = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
        let path = cfg.lpBinaryPathName.to_string().unwrap_or_default();
        Some((cfg.dwStartType, path))
    }

    /// Исполняемый файл из строки запуска службы — без кавычек и аргументов.
    fn exe_of(bin_path: &str) -> &str {
        let p = bin_path.trim();
        if let Some(rest) = p.strip_prefix('"') {
            return rest.split('"').next().unwrap_or(rest);
        }
        match p.to_ascii_lowercase().find(".exe") {
            Some(i) => &p[..i + 4],
            // без «.exe» путь без кавычек заканчивается первым пробелом
            None => p.split(' ').next().unwrap_or(p),
        }
    }

    fn same_path(a: &str, b: &std::path::Path) -> bool {
        let norm = |p: &std::path::Path| -> String {
            std::fs::canonicalize(p).map(|c| c.to_string_lossy().to_lowercase()).unwrap_or_else(|_| p.to_string_lossy().to_lowercase())
        };
        let pa = std::path::Path::new(a);
        norm(pa) == norm(b)
    }

    fn state_name(s: SERVICE_STATUS_CURRENT_STATE) -> &'static str {
        match s {
            SERVICE_STOPPED => "stopped",
            SERVICE_START_PENDING => "startPending",
            SERVICE_STOP_PENDING => "stopPending",
            SERVICE_RUNNING => "running",
            SERVICE_CONTINUE_PENDING => "continuePending",
            SERVICE_PAUSE_PENDING => "pausePending",
            SERVICE_PAUSED => "paused",
            _ => "unknown",
        }
    }

    fn start_name(t: SERVICE_START_TYPE) -> &'static str {
        match t {
            SERVICE_BOOT_START | SERVICE_SYSTEM_START => "auto",
            SERVICE_AUTO_START => "auto",
            SERVICE_DEMAND_START => "manual",
            SERVICE_DISABLED => "disabled",
            _ => "unknown",
        }
    }

    /// Состояние службы (или «не установлена»).
    pub fn status() -> ServiceStatus {
        scm(SC_MANAGER_CONNECT, |m| unsafe {
            let name = wide(SVC_NAME);
            let svc = OpenServiceW(m, PCWSTR(name.as_ptr()), SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)?;
            let r = (|| -> windows::core::Result<ServiceStatus> {
                let mut st = SERVICE_STATUS::default();
                QueryServiceStatus(svc, &mut st)?;
                let (start, _) = query_config(svc).unwrap_or((SERVICE_START_TYPE(u32::MAX), String::new()));
                Ok(ServiceStatus {
                    installed: true,
                    running: st.dwCurrentState == SERVICE_RUNNING,
                    state: state_name(st.dwCurrentState),
                    start_type: start_name(start),
                    exit_code: st.dwWin32ExitCode,
                })
            })();
            let _ = CloseServiceHandle(svc);
            r
        })
        .unwrap_or(ServiceStatus::NOT_INSTALLED)
    }

    fn wait_pipe(ms: u64) -> bool {
        for _ in 0..(ms / 250).max(1) {
            if crate::ipc::client::service_available() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        false
    }

    /// Поднять остановленную службу. true — служба отвечает по пайпу.
    pub fn ensure_running() -> bool {
        if crate::ipc::client::service_available() {
            return true;
        }
        let r = scm(SC_MANAGER_CONNECT, |m| unsafe {
            let name = wide(SVC_NAME);
            let svc = OpenServiceW(m, PCWSTR(name.as_ptr()), SERVICE_QUERY_STATUS | SERVICE_START)?;
            let r = (|| -> windows::core::Result<()> {
                let mut st = SERVICE_STATUS::default();
                QueryServiceStatus(svc, &mut st)?;
                // START_PENDING / STOP_PENDING — только ждём: повторный запуск даст ошибку
                if st.dwCurrentState == SERVICE_STOPPED {
                    if let Err(e) = StartServiceW(svc, None) {
                        // 1056 — её уже запустил другой процесс, это не ошибка
                        if !is(&e, ERROR_SERVICE_ALREADY_RUNNING.0) {
                            return Err(e);
                        }
                    }
                }
                Ok(())
            })();
            let _ = CloseServiceHandle(svc);
            r
        });
        // служба поднимается не мгновенно — ждём появления пайпа (до 20 с)
        r.is_ok() && wait_pipe(20_000)
    }

    /// Остановить службу. true — служба остановлена (или уже была).
    fn stop_by_scm() -> bool {
        let sent = scm(SC_MANAGER_CONNECT, |m| unsafe {
            let name = wide(SVC_NAME);
            let svc = OpenServiceW(m, PCWSTR(name.as_ptr()), SERVICE_QUERY_STATUS | SERVICE_STOP)?;
            let r = (|| -> windows::core::Result<()> {
                let mut st = SERVICE_STATUS::default();
                QueryServiceStatus(svc, &mut st)?;
                if st.dwCurrentState != SERVICE_STOPPED {
                    if let Err(e) = ControlService(svc, SERVICE_CONTROL_STOP, &mut st) {
                        // 1062 уже остановлена, 1061 не принимает команды (останавливается)
                        if !is(&e, ERROR_SERVICE_NOT_ACTIVE.0) && !is(&e, ERROR_SERVICE_CANNOT_ACCEPT_CTRL.0) {
                            return Err(e);
                        }
                    }
                }
                Ok(())
            })();
            let _ = CloseServiceHandle(svc);
            r
        });
        if sent.is_err() {
            return false;
        }
        for _ in 0..60 {
            let s = status();
            if s.installed && (s.state == "stopped" || s.state == "stopPending") && !crate::ipc::client::service_available() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        false
    }

    /// Остановить службу (упрощённый трей сервера — «Выключить»).
    pub fn stop() -> bool {
        stop_by_scm()
    }

    /// Перезапустить службу (обновление ПО, смена настроек, зависание).
    /// Остановка всегда чистая: служба сама докладывает SCM состояние
    /// «остановлена» с кодом 0, поэтому рекавери её тут же не поднимает.
    pub fn restart() -> bool {
        if !stop_by_scm() {
            // прав на ControlService нет (службу ставила старая сборка) —
            // просим службу остановиться самой через пайп
            let _ = crate::ipc::client::call(
                &crate::ipc::IpcRequest::new("POST", "/api/internal/shutdown", &[]),
                1_000,
                10,
            );
            for _ in 0..40 {
                if !crate::ipc::client::service_available() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        ensure_running()
    }

    /// Тип запуска: автоматический (служба работает всегда) или по требованию
    /// (её запускает клиент, а без клиента служба сама завершается).
    /// Нужно право SERVICE_CHANGE_CONFIG — есть у LocalSystem и администраторов.
    pub fn set_start_type(auto: bool) -> bool {
        scm(SC_MANAGER_CONNECT, |m| unsafe {
            let name = wide(SVC_NAME);
            let svc = OpenServiceW(m, PCWSTR(name.as_ptr()), SERVICE_CHANGE_CONFIG)?;
            ChangeServiceConfigW(
                svc,
                ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                if auto { SERVICE_AUTO_START } else { SERVICE_DEMAND_START },
                SERVICE_ERROR(SERVICE_NO_CHANGE),
                PCWSTR::null(),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            )?;
            let _ = CloseServiceHandle(svc);
            Ok(())
        })
        .is_ok()
    }

    /// Рекавери: упавшая (не «остановленная») служба перезапускается SCM
    /// через 5 с, затем ещё через 5 с и через минуту; счётчик сбрасывается раз в сутки.
    pub unsafe fn apply_recovery(svc: SC_HANDLE) {
        let mut actions = [
            SC_ACTION { Type: SC_ACTION_RESTART, Delay: 5_000 },
            SC_ACTION { Type: SC_ACTION_RESTART, Delay: 5_000 },
            SC_ACTION { Type: SC_ACTION_RESTART, Delay: 60_000 },
        ];
        let fa = SERVICE_FAILURE_ACTIONSW {
            dwResetPeriod: 86_400,
            lpRebootMsg: PWSTR::null(),
            lpCommand: PWSTR::null(),
            cActions: actions.len() as u32,
            lpsaActions: actions.as_mut_ptr(),
        };
        let _ = ChangeServiceConfig2W(svc, SERVICE_CONFIG_FAILURE_ACTIONS, Some(&fa as *const _ as *const core::ffi::c_void));
        // действовать и при «обычном» завершении с ненулевым кодом выхода
        let flag = SERVICE_FAILURE_ACTIONS_FLAG { fFailureActionsOnNonCrashFailures: true.into() };
        let _ = ChangeServiceConfig2W(svc, SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, Some(&flag as *const _ as *const core::ffi::c_void));
    }

    /// Разрешить клиенту (без прав администратора) запускать и останавливать службу.
    pub unsafe fn apply_client_access(svc: SC_HANDLE) {
        let sddl: Vec<u16> = SERVICE_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None).is_err() {
            return;
        }
        let _ = SetServiceObjectSecurity(svc, DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, sd);
        // дескриптор выделен LocalFree — возвращаем память
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(sd.0));
    }

    /// Настройка «самой себя» при старте службы (под LocalSystem): рекавери,
    /// доступ клиента и тип запуска из настроек. В консольном режиме без прав
    /// администратора SCM отказывает — это не ошибка.
    pub fn self_configure(start_auto: bool) {
        let _ = scm(SERVICE_ALL_ACCESS, |m| unsafe {
            let name = wide(SVC_NAME);
            let svc = OpenServiceW(m, PCWSTR(name.as_ptr()), SERVICE_ALL_ACCESS)?;
            apply_recovery(svc);
            apply_client_access(svc);
            let mut st = SERVICE_STATUS::default();
            QueryServiceStatus(svc, &mut st)?;
            // тип запуска меняем только у СВОЕЙ записи службы: в консольном режиме
            // отладки под тем же именем может работать настоящая служба
            let ours = query_config(svc).is_some_and(|(_, p)| {
                std::env::current_exe().is_ok_and(|exe| same_path(exe_of(&p), &exe))
            });
            if st.dwCurrentState == SERVICE_RUNNING && ours {
                ChangeServiceConfigW(
                    svc,
                    ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                    if start_auto { SERVICE_AUTO_START } else { SERVICE_DEMAND_START },
                    SERVICE_ERROR(SERVICE_NO_CHANGE),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                )?;
            }
            let _ = CloseServiceHandle(svc);
            Ok(())
        });
    }

    /// Запустить отдельный процесс-помощник `--restart-service`: он остановит
    /// службу и поднимет её снова. Так перезапуск работает и из веб-интерфейса,
    /// где запрос обслуживает сама перезапускаемая служба.
    pub fn spawn_restart_helper() -> bool {
        use std::os::windows::process::CommandExt;
        let Ok(exe) = std::env::current_exe() else { return false };
        std::process::Command::new(exe)
            .arg("--restart-service")
            // CREATE_NO_WINDOW — без окна консоли
            .creation_flags(0x0800_0000)
            .spawn()
            .is_ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn exe_is_cut_out_of_service_command() {
            let p = r#""C:\Program Files\DiskWarden\DiskWarden.exe" --service"#;
            assert_eq!(exe_of(p), r"C:\Program Files\DiskWarden\DiskWarden.exe");
            assert_eq!(exe_of(r"C:\dw\diskwarden.exe --service"), r"C:\dw\diskwarden.exe");
            assert_eq!(exe_of(r"/opt/diskwarden --service"), "/opt/diskwarden");
        }

        #[test]
        fn sddl_is_valid_and_gives_users_start_and_stop() {
            // SDDL разбирается Windows (та же функция, что в apply_client_access)
            let sddl: Vec<u16> = SERVICE_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
            let mut sd = PSECURITY_DESCRIPTOR::default();
            unsafe {
                assert!(
                    ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None).is_ok(),
                    "SDDL службы не разобран"
                );
            }
            // интерактивные пользователи: запуск (RP) и остановка (WP), но без
            // изменения конфигурации (DC) и прав (WD)
            let iu = SERVICE_SDDL.split(')').find(|ace| ace.ends_with(";;;IU")).expect("ACE для IU");
            assert!(iu.contains("RP") && iu.contains("WP"), "IU: нужны запуск и остановка службы: {iu}");
            assert!(!iu.contains("DC") && !iu.contains("WD"), "IU не должен менять службу: {iu}");
        }

        #[test]
        fn service_names_are_stable() {
            assert_eq!(state_name(SERVICE_STOPPED), "stopped");
            assert_eq!(state_name(SERVICE_RUNNING), "running");
            assert_eq!(state_name(SERVICE_START_PENDING), "startPending");
            assert_eq!(start_name(SERVICE_AUTO_START), "auto");
            assert_eq!(start_name(SERVICE_DEMAND_START), "manual");
            assert_eq!(start_name(SERVICE_DISABLED), "disabled");
            assert!(ServiceStatus::NOT_INSTALLED.installed == false);
        }
    }
}

#[cfg(not(windows))]
mod stub {
    use super::ServiceStatus;

    pub fn status() -> ServiceStatus {
        ServiceStatus::NOT_INSTALLED
    }
    pub fn ensure_running() -> bool {
        true
    }
    pub fn restart() -> bool {
        false
    }
    pub fn stop() -> bool {
        false
    }
    pub fn set_start_type(_auto: bool) -> bool {
        false
    }
    pub fn spawn_restart_helper() -> bool {
        false
    }
    pub fn self_configure(_start_auto: bool) {}
}
