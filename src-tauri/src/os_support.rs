// Поддерживаемые версии Windows — три уровня.
//
//  Modern       Windows 10/11, Windows Server 2016+ — всё, включая окно.
//  Legacy       Windows 8/8.1, Windows Server 2012/2012 R2 — программа
//               работает без окна: интерфейс открывается в браузере.
//  Unsupported  Windows 7 / Server 2008 R2 и старше — exe не загрузится:
//               std импортирует WaitOnAddress, ProcessPrng и WinRT (Windows 8+).
//
// Почему на Legacy нет окна: WebView2 на этих системах не новее 109
// (Chromium 109, без обновлений безопасности с октября 2023), а интерфейс
// собран на Tailwind v4 (oklch()/color-mix() — Chromium 111+) и там рисуется
// неправильно. Сам exe на Legacy грузится: в его таблице импорта нет ни одной
// функции новее Windows 8 (проверено dumpbin /imports).
//
// Версию берём из реестра (CurrentMajorVersionNumber), а не из GetVersionEx:
// GetVersionEx без supportedOS-манифеста врёт (на Windows 10 отдаёт 6.2), а
// headless-сборка собирается вообще без манифеста. Значение в реестре
// появилось вместе с Windows 10; где его нет (8.1 и старше), GetVersionEx
// при манифесте честен.
//
// Подробности: docs/WINDOWS-COMPAT.md.

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
use windows::core::w;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tier {
    Modern,
    Legacy,
    Unsupported,
}

/// Профиль установки/работы ОС (для единого установщика и режимов запуска):
///  DesktopFull    — Windows 10/11, Windows Server 2016+ с рабочим столом:
///                   служба + веб-служба + окно (GUI) + трей + WebView2;
///  ServerCore     — Windows Server 2016+ без оболочки (Server Core):
///                   служба + веб-служба, без окна/трея/WebView2;
///  LegacyWebOnly  — Windows 8/8.1, Server 2012/2012 R2: только веб-режим;
///  Unsupported    — Windows 7 / Server 2008 R2 и старше (не запускается).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum Profile {
    DesktopFull,
    ServerCore,
    LegacyWebOnly,
    Unsupported,
}

#[allow(dead_code)]
impl Profile {
    /// Нужно ли ставить/запускать оконный клиент (GUI, трей, WebView2).
    pub fn has_gui(self) -> bool {
        self == Profile::DesktopFull
    }
    /// Нужен ли веб-режим (веб-служба): есть везде, кроме Unsupported.
    pub fn has_web(self) -> bool {
        self != Profile::Unsupported
    }
    pub fn key(self) -> &'static str {
        match self {
            Profile::DesktopFull => "desktop",
            Profile::ServerCore => "server-core",
            Profile::LegacyWebOnly => "legacy-web",
            Profile::Unsupported => "unsupported",
        }
    }
}

impl Tier {
    /// Окно программы на этой ОС невозможно — работаем без окна.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn no_window(self) -> bool {
        self == Tier::Legacy
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
const UNSUPPORTED: &str = "DiskWarden требует Windows 8 / Windows Server 2012 или новее \
(окно программы — Windows 10 / Windows Server 2016 или новее).\n\n\
Эта версия Windows (7, Vista, Server 2008/2008 R2) не поддерживается:\n\
программе нужны системные функции, появившиеся в Windows 8.\n\n\
DiskWarden requires Windows 8 / Windows Server 2012 or later \
(the application window requires Windows 10 / Windows Server 2016 or later).";

/// Проверить ОС и вернуть уровень поддержки. На Unsupported программа без
/// окна пишет предупреждение в stderr, с окном — показывает сообщение и
/// завершается.
pub fn check(no_window: bool) -> Tier {
    #[cfg(windows)]
    {
        let t = tier();
        if t == Tier::Unsupported {
            if no_window {
                eprintln!("{UNSUPPORTED}");
            } else {
                show_message(UNSUPPORTED);
                std::process::exit(1);
            }
        }
        t
    }
    #[cfg(not(windows))]
    {
        let _ = no_window;
        Tier::Modern
    }
}

/// Уровень поддержки текущей ОС.
pub fn tier() -> Tier {
    #[cfg(windows)]
    {
        // отладочный переключатель: проверить ветку «без окна» на современной системе
        if std::env::var("DW_FORCE_TIER").as_deref() == Ok("legacy") {
            return Tier::Legacy;
        }
        match registry_version() {
            Some(v) => tier_of(v),
            None => tier_of(get_version()),
        }
    }
    #[cfg(not(windows))]
    {
        Tier::Modern
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn tier_of((major, minor): (u32, u32)) -> Tier {
    match (major, minor) {
        (m, _) if m >= 10 => Tier::Modern,
        // 6.2 — Windows 8 / Server 2012, 6.3 — Windows 8.1 / Server 2012 R2
        (6, 2..=3) => Tier::Legacy,
        _ => Tier::Unsupported,
    }
}

/// (major, minor) из реестра; None — значения нет (Windows 8.1 и старше).
#[cfg(windows)]
fn registry_version() -> Option<(u32, u32)> {
    let major = reg_dword(w!("CurrentMajorVersionNumber"))?;
    let minor = reg_dword(w!("CurrentMinorVersionNumber")).unwrap_or(0);
    Some((major, minor))
}

#[cfg(windows)]
fn reg_dword(value: windows::core::PCWSTR) -> Option<u32> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    (rc == ERROR_SUCCESS).then_some(data)
}

/// Строковое значение из ключа CurrentVersion (DisplayVersion и т.п.).
#[cfg(windows)]
fn reg_string(value: windows::core::PCWSTR) -> Option<String> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

    let mut buf = [0u16; 128];
    let mut size = (buf.len() as u32) * 2;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = (size as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]);
    let s = s.trim_end_matches('\0').trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

/// Windows Server? ProductType из GetVersionExW (1 = рабочая станция) или
/// ProductName в реестре («Windows Server ...»). На современных Windows
/// ProductName у клиентских ОС не содержит «Server»; у серверных — содержит.
#[cfg(windows)]
pub fn is_server() -> bool {
    let name = reg_string(w!("ProductName")).unwrap_or_default();
    if name.to_ascii_lowercase().starts_with("windows server") {
        return true;
    }
    product_type() != 1
}

/// ProductType из `ProductOptions\ProductType`: 1 — рабочая станция (WinNT),
/// 2 — сервер (ServerNT / LanmanNT). GetVersionExW здесь не используем: без
/// манифеста он врёт, а поле wProductType есть только у OSVERSIONINFOEXW.
#[cfg(windows)]
fn product_type() -> u32 {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

    let mut buf = [0u16; 32];
    let mut size = (buf.len() as u32) * 2;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SYSTEM\\CurrentControlSet\\Control\\ProductOptions"),
            w!("ProductType"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if rc != ERROR_SUCCESS {
        return 1;
    }
    let len = (size as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]);
    let s = s.trim_end_matches('\0').trim();
    if s.is_empty() || s.eq_ignore_ascii_case("WinNT") { 1 } else { 2 }
}

/// Server Core (без графической оболочки): InstallationType = "Server Core"
/// в HKLM\...\CurrentVersion (есть с Server 2012).
#[cfg(windows)]
pub fn is_server_core() -> bool {
    if !is_server() {
        return false;
    }
    reg_string(w!("InstallationType"))
        .map(|s| s.eq_ignore_ascii_case("Server Core"))
        .unwrap_or(false)
}

/// Профиль текущей ОС.
#[allow(dead_code)] // профили установщика — логика документирована в docs/WINDOWS-COMPAT.md
pub fn profile() -> Profile {
    #[cfg(windows)]
    {
        match tier() {
            Tier::Unsupported => Profile::Unsupported,
            Tier::Legacy => Profile::LegacyWebOnly,
            Tier::Modern => {
                if is_server() && is_server_core() {
                    Profile::ServerCore
                } else {
                    Profile::DesktopFull
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        Profile::DesktopFull
    }
}

/// Имя серверной ОС по номеру сборки (Windows Server 2016+).
#[cfg_attr(not(windows), allow(dead_code))]
fn server_name_for_build(build: u32) -> Option<&'static str> {
    match build {
        26100.. => Some("Windows Server 2025"),
        20348..=26099 => Some("Windows Server 2022"),
        17763..=20347 => Some("Windows Server 2019"),
        14393..=17762 => Some("Windows Server 2016"),
        _ => None,
    }
}

/// Чистое вычисление человекочитаемого имени ОС (тестируется без реестра).
#[cfg_attr(not(windows), allow(dead_code))]
fn friendly_name_for(server: bool, server_core: bool, build: u32, ver: (u32, u32), display: &str) -> String {
    let name: String = if server {
        let base = match server_name_for_build(build) {
            Some(s) => s.to_string(),
            None => match ver {
                (6, 3) => "Windows Server 2012 R2".into(),
                (6, 2) => "Windows Server 2012".into(),
                (6, 1) => "Windows Server 2008 R2".into(),
                (6, 0) => "Windows Server 2008".into(),
                _ => "Windows Server".into(),
            },
        };
        if server_core {
            format!("{base} Core")
        } else {
            base
        }
    } else if build >= 22000 {
        "Windows 11".into()
    } else if build >= 10240 {
        "Windows 10".into()
    } else {
        match ver {
            (6, 3) => "Windows 8.1".into(),
            (6, 2) => "Windows 8".into(),
            (6, 1) => "Windows 7".into(),
            _ => "Windows".into(),
        }
    };
    if display.is_empty() {
        name
    } else {
        format!("{name} {display}")
    }
}

#[cfg(windows)]
fn registry_build() -> u32 {
    reg_string(w!("CurrentBuildNumber"))
        .and_then(|s| s.parse::<u32>().ok())
        .or_else(|| reg_dword(w!("CurrentBuildNumber")))
        .unwrap_or(0)
}

/// Человекочитаемое имя ОС для телеметрии DWM: «Windows 11 24H2»,
/// «Windows Server 2022 21H2», «Windows Server 2016 Core» и т.п.
/// На прочих платформах — «os arch».
pub fn friendly_name() -> String {
    #[cfg(windows)]
    {
        let build = registry_build();
        let display = reg_string(w!("DisplayVersion")).unwrap_or_default();
        friendly_name_for(is_server(), is_server_core(), build, get_version(), &display)
    }
    #[cfg(not(windows))]
    {
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
    }
}

#[cfg(windows)]
fn get_version() -> (u32, u32) {
    use windows::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};

    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetVersionExW(&mut info);
    }
    (info.dwMajorVersion, info.dwMinorVersion)
}

// ───────────────────────── сообщение на Legacy ─────────────────────────

// Запрошено ли сообщение «окна нет, интерфейс — в браузере»: его показывает
// headless-режим, когда сервер уже слушает и адрес известен.
static LEGACY_NOTICE: AtomicBool = AtomicBool::new(false);

/// Попросить показать сообщение после старта сервера (интерактивный запуск).
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn request_legacy_notice(yes: bool) {
    LEGACY_NOTICE.store(yes, Ordering::SeqCst);
}

/// Забрать запрос на сообщение (показывается один раз).
pub fn take_legacy_notice() -> bool {
    LEGACY_NOTICE.swap(false, Ordering::SeqCst)
}

/// Сообщение на Legacy: окна нет, интерфейс — в браузере по адресу `url`.
pub fn legacy_notice(url: &str) {
    let text = format!(
        "На этой версии Windows (8/8.1 или Windows Server 2012/2012 R2) DiskWarden работает \
без окна: интерфейс открывается в браузере.\n\n\
Адрес на этом компьютере: {url}\n\n\
Браузеры этой системы (Internet Explorer, Edge 109) отображают интерфейс неправильно. \
Чтобы работать с другого компьютера:\n\
1. Запустите от имени администратора:  DiskWarden.exe --lan on\n\
2. Откройте в современном браузере  https://<адрес сервера>:<порт>/\n\n\
DiskWarden runs without a window on this Windows version. Open {url} in a modern \
browser (from another computer: run \"DiskWarden.exe --lan on\" as administrator)."
    );
    #[cfg(all(windows, feature = "gui"))]
    {
        show_message(&text);
    }
    #[cfg(not(all(windows, feature = "gui")))]
    {
        println!("{text}");
    }
}

#[cfg(all(windows, feature = "gui"))]
pub fn show_message(text: &str) {
    let _ = rfd::MessageDialog::new()
        .set_title("DiskWarden")
        .set_description(text)
        .set_level(rfd::MessageLevel::Error)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

#[cfg(all(windows, not(feature = "gui")))]
pub fn show_message(text: &str) {
    eprintln!("{text}");
}

#[cfg(not(windows))]
pub fn show_message(text: &str) {
    eprintln!("{text}");
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    // Страховка от ложного «без окна»: если проверка сломается, окно
    // пропадёт у всех. Машина CI и разработки — Windows 10+.
    #[test]
    fn registry_reports_windows_10_or_newer() {
        let (major, _) = registry_version().expect("CurrentMajorVersionNumber должен читаться на Windows 10+");
        assert!(major >= 10);
    }

    #[test]
    fn this_machine_is_modern() {
        assert_eq!(tier(), Tier::Modern);
    }

    #[test]
    fn nt_versions_map_to_tiers() {
        assert_eq!(tier_of((10, 0)), Tier::Modern);
        assert_eq!(tier_of((6, 3)), Tier::Legacy);
        assert_eq!(tier_of((6, 2)), Tier::Legacy);
        assert_eq!(tier_of((6, 1)), Tier::Unsupported);
        assert_eq!(tier_of((6, 0)), Tier::Unsupported);
    }

    #[test]
    fn friendly_names_server_and_desktop() {
        // серверные сборки не должны называться Windows 10/11
        assert_eq!(friendly_name_for(true, false, 14393, (10, 0), "1607"), "Windows Server 2016 1607");
        assert_eq!(friendly_name_for(true, false, 17763, (10, 0), "1809"), "Windows Server 2019 1809");
        assert_eq!(friendly_name_for(true, false, 20348, (10, 0), "21H2"), "Windows Server 2022 21H2");
        assert_eq!(friendly_name_for(true, false, 26100, (10, 0), "24H2"), "Windows Server 2025 24H2");
        assert_eq!(friendly_name_for(true, true, 14393, (10, 0), ""), "Windows Server 2016 Core");
        assert_eq!(friendly_name_for(true, false, 9600, (6, 3), ""), "Windows Server 2012 R2");
        assert_eq!(friendly_name_for(true, false, 9200, (6, 2), ""), "Windows Server 2012");
        assert_eq!(friendly_name_for(false, false, 22631, (10, 0), "23H2"), "Windows 11 23H2");
        assert_eq!(friendly_name_for(false, false, 19045, (10, 0), "22H2"), "Windows 10 22H2");
        assert_eq!(friendly_name_for(false, false, 9600, (6, 3), ""), "Windows 8.1");
        assert_eq!(friendly_name_for(false, false, 9200, (6, 2), ""), "Windows 8");
    }

    #[test]
    fn profiles_map_to_capabilities() {
        assert!(Profile::DesktopFull.has_gui() && Profile::DesktopFull.has_web());
        assert!(!Profile::ServerCore.has_gui() && Profile::ServerCore.has_web());
        assert!(!Profile::LegacyWebOnly.has_gui() && Profile::LegacyWebOnly.has_web());
        assert!(!Profile::Unsupported.has_gui() && !Profile::Unsupported.has_web());
        assert_eq!(Profile::DesktopFull.key(), "desktop");
        assert_eq!(Profile::LegacyWebOnly.key(), "legacy-web");
    }
}
