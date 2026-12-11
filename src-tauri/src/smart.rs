// SMART-данные: единое чтение smart_core (IOCTL/WMI). Работает только в
// службе (LocalSystem) и в headless-режиме; тонкий клиент получает готовые
// данные от службы по пайпу и сюда не обращается.

#[cfg(windows)]
pub use crate::smart_core::{smart_for, DiskSmart};

/// Не-Windows: SMART через WMI/IOCTL недоступен — всегда «данных нет».
#[cfg(not(windows))]
mod smart_core_stub {
    use crate::dto::{DriveLifeDTO, SmartDTO};

    pub struct DiskSmart {
        pub temperature_c: Option<i64>,
        pub serial: String,
        pub smart_supported: bool,
        pub healthy: Option<bool>,
        pub attrs: Vec<SmartDTO>,
        pub drive_life: Option<DriveLifeDTO>,
        pub source: String,
    }

    pub fn smart_for(_id: &str) -> DiskSmart {
        DiskSmart {
            temperature_c: None,
            serial: String::new(),
            smart_supported: false,
            healthy: None,
            attrs: Vec::new(),
            drive_life: None,
            source: "unavailable".into(),
        }
    }
}

#[cfg(not(windows))]
pub use self::smart_core_stub::{smart_for, DiskSmart};
