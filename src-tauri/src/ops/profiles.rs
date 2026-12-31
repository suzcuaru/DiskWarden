// Профили пользователей Windows — из реестра, а не из переменных окружения.
//
// Переменные LOCALAPPDATA/TEMP/USERPROFILE существуют только в сессии
// пользователя: у службы (LocalSystem) они пустые или указывают на системный
// профиль, и все пользовательские категории мусора превращаются в пустоту.
// Реестр HKLM\...\ProfileList перечисляет ВСЕ профили машины — по нему
// категории строятся для каждого пользователя независимо от того, чей процесс.

use std::path::PathBuf;

/// Системный профиль (LocalSystem и др.) — мусор в нём не трогаем.
const SYSTEM_SIDS: [&str; 5] = [
    "S-1-5-18", // LocalSystem
    "S-1-5-19", // LocalService
    "S-1-5-20", // NetworkService
    "S-1-5-90-", // Defender (на всякий случай)
    "S-1-5-80-", // службы
];

/// Чтение строкового значения реестра (REG_EXPAND_SZ читается как есть —
/// разворачиваем базовые переменные вручную).
#[allow(dead_code)]
fn reg_string(hkey: windows::Win32::System::Registry::HKEY, subkey: &str, value: &str) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, REG_VALUE_TYPE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
    use windows::core::PCWSTR;
    let sub_wide: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let val_wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut dtype = REG_VALUE_TYPE::default();
        let mut cb = 0u32;
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        // первый вызов — получить размер
        let rc = RegGetValueW(hkey, PCWSTR(sub_wide.as_ptr()), PCWSTR(val_wide.as_ptr()), flags, Some(&mut dtype), None, Some(&mut cb));
        if rc.is_err() || cb == 0 {
            return None;
        }
        let mut buf = vec![0u16; (cb as usize) / 2 + 1];
        let mut cb2 = cb;
        let rc = RegGetValueW(hkey, PCWSTR(sub_wide.as_ptr()), PCWSTR(val_wide.as_ptr()), flags, Some(&mut dtype), Some(buf.as_mut_ptr() as *mut _), Some(&mut cb2));
        if rc.is_err() {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// Развернуть %VAR% вручную для базовых системных переменных (без процессов).
fn expand_env(s: &str) -> String {
    let mut out = s.to_string();
    // системные корни, не зависящие от профиля
    if let Ok(windir) = std::env::var("SystemRoot") {
        out = out.replace("%SystemRoot%", &windir).replace("%systemroot%", &windir).replace("%windir%", &windir);
    }
    if let Ok(sd) = std::env::var("SystemDrive") {
        out = out.replace("%SystemDrive%", &sd).replace("%systemdrive%", &sd);
    }
    out
}

/// Системный том («C») — для фильтра «этот профиль на этом диске?».
#[allow(dead_code)]
pub fn windows_drive_letter() -> String {
    let w = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    w.chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or('C').to_string()
}

/// Профиль текущего процесса (для не-служебных запусков — как раньше).
pub fn current_profile_root() -> Option<PathBuf> {
    std::env::var("SystemDrive").ok().and_then(|sd| {
        // не используется для путей напрямую; корень профиля — из env
        let _ = sd;
        std::env::var("USERPROFILE").ok().map(PathBuf::from)
    })
}

pub struct Profile {
    /// корень профиля: C:\Users\ivan
    pub root: PathBuf,
    /// том профиля: «C»
    pub drive: String,
    /// SID строки профиля
#[allow(dead_code)]
    pub sid: String,
}

/// Перечислить реальные профили пользователей машины.
/// Работает и из службы (LocalSystem): реестр HKLM глобален.
pub fn list() -> Vec<Profile> {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        REG_VALUE_TYPE,
    };
    use windows::core::{PCWSTR, PWSTR};

    let profile_list = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
    let list_wide: Vec<u16> = profile_list.encode_utf16().chain(std::iter::once(0)).collect();
    let mut out: Vec<Profile> = Vec::new();

    unsafe {
        let mut hlist = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(list_wide.as_ptr()), 0, KEY_READ, &mut hlist).is_err() {
            // нет доступа к реестру — откат: профиль текущего процесса
            if let Some(root) = current_profile_root() {
                let drive = root.to_string_lossy().chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or_default().to_string();
                out.push(Profile { root, drive, sid: String::new() });
            }
            return out;
        }
        let mut idx = 0u32;
        let mut name_buf = [0u16; 256];
        loop {
            let mut name_len = (name_buf.len() as u32) - 1;
            let rc = RegEnumKeyExW(hlist, idx, PWSTR(name_buf.as_mut_ptr()), &mut name_len, None, PWSTR(std::ptr::null_mut()), None, None);
            if rc.is_err() {
                break; // ERROR_NO_MORE_ITEMS или ошибка — конец перечисления
            }
            let sid = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            idx += 1;
            // системные SID пропускаем: мусор в служебных профилях не трогаем
            if SYSTEM_SIDS.iter().any(|s| sid.starts_with(s)) {
                continue;
            }
            let sub = format!(r"{profile_list}\{sid}");
            let _sub_wide: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
            let mut image_buf = [0u16; 1024];
            let mut cb = ((image_buf.len() * 2) as u32) - 2;
            let mut dtype = REG_VALUE_TYPE::default();
            let image = r"ProfileImagePath";
            let image_wide: Vec<u16> = image.encode_utf16().chain(std::iter::once(0)).collect();
            if RegQueryValueExW(hlist, PCWSTR(image_wide.as_ptr()), None, Some(&mut dtype), Some(image_buf.as_mut_ptr() as *mut _), Some(&mut cb)).is_err()
            {
                continue;
            }
            let len = image_buf.iter().position(|&c| c == 0).unwrap_or(image_buf.len());
            let root = PathBuf::from(expand_env(&String::from_utf16_lossy(&image_buf[..len])));
            let drive = root.to_string_lossy().chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or_default().to_string();
            if drive.is_empty() || !root.is_dir() {
                continue;
            }
            out.push(Profile { root, drive, sid });
        }
        let _ = RegCloseKey(hlist);
    }
    out
}

/// Первый (или переданный) том, где живут профили. Для проверки
/// «категория с профилем вообще есть на этом диске».
#[allow(dead_code)]
pub fn profile_drives() -> Vec<String> {
    let mut v: Vec<String> = list().into_iter().map(|p| p.drive).collect();
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;

    #[test]
    fn system_sids_filtered() {
        // сам список — константы, проверяем фильтр на типичных SID
        let is_sys = |sid: &str| SYSTEM_SIDS.iter().any(|s| sid.starts_with(s));
        assert!(is_sys("S-1-5-18"));
        assert!(is_sys("S-1-5-20"));
        assert!(!is_sys("S-1-5-21-1004336348-1176097102-397242686-1001"));
    }

    #[test]
    fn windows_drive_letter_is_ascii() {
        let d = windows_drive_letter();
        assert_eq!(d.len(), 1);
        assert!(d.chars().all(|c| c.is_ascii_uppercase()));
    }

    #[test]
    fn current_profile_root_from_env() {
        // корень профиля = USERPROFILE при наличии SystemDrive
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let tree = testkit::tmp_dir("profiles-root");
        testkit::with_env("SystemDrive", "Z:", || {
            testkit::with_env("USERPROFILE", &tree.to_string_lossy(), || {
                let root = current_profile_root().unwrap();
                assert_eq!(root, PathBuf::from(tree.to_string_lossy().to_string()));
            });
        });
    }

    #[test]
    fn expand_env_replaces_system_vars() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        testkit::with_env("SystemRoot", r"C:\Windows", || {
            testkit::with_env("SystemDrive", "C:", || {
                assert_eq!(expand_env(r"%SystemRoot%\Temp"), r"C:\Windows\Temp");
                assert_eq!(expand_env(r"%systemroot%\system32"), r"C:\Windows\system32");
                assert_eq!(expand_env(r"%windir%\x"), r"C:\Windows\x");
                assert_eq!(expand_env(r"%SystemDrive%"), "C:");
                assert_eq!(expand_env("plain path"), "plain path");
                // неизвестные %VAR% остаются как есть
                assert_eq!(expand_env(r"%NotAVar%\x"), r"%NotAVar%\x");
            });
        });
    }

    #[test]
    fn list_structural() {
        // реестр реален: проверяем инварианты, а не конкретный состав
        let profiles = list();
        for p in &profiles {
            assert!(p.root.is_dir(), "корень профиля существует: {:?}", p.root);
            assert!(!p.drive.is_empty());
            assert_eq!(p.drive, p.root.to_string_lossy().chars().next().unwrap().to_ascii_uppercase().to_string());
            // системные SID исключены
            assert!(!SYSTEM_SIDS.iter().any(|s| p.sid.starts_with(s)));
        }
    }

    #[test]
    fn profile_drives_sorted_unique() {
        let v = profile_drives();
        let mut sorted = v.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(v, sorted);
    }
}
