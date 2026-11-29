// SMART для UI: сначала привилегированная служба DiskWardenService (пайп),
// затем прямое чтение через smart_core (WMI работает и без прав администратора).
#![allow(dead_code)]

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

#[cfg(windows)]
fn parse_service_map(raw: &[u8]) -> Option<HashMap<String, DiskSmart>> {
    #[derive(serde::Deserialize)]
    struct ServiceSnapshot {
        #[serde(default)]
        serial: String,
        temperature_c: Option<i64>,
        smart_supported: bool,
        healthy: Option<bool>,
        #[serde(default)]
        attrs: Vec<crate::dto::SmartDTO>,
        #[serde(default)]
        drive_life: Option<crate::dto::DriveLifeDTO>,
        #[serde(default)]
        source: String,
    }
    let raw: HashMap<String, ServiceSnapshot> = serde_json::from_slice(raw).ok()?;
    Some(
        raw.into_iter()
            .map(|(k, v)| {
                (
                    k,
                    DiskSmart {
                        serial: v.serial,
                        temperature_c: v.temperature_c,
                        smart_supported: v.smart_supported,
                        healthy: v.healthy,
                        attrs: v.attrs,
                        drive_life: v.drive_life,
                        source: v.source,
                    },
                )
            })
            .collect(),
    )
}

/// Карта «буква → DiskSmart» от службы (если она установлена).
#[cfg(windows)]
pub fn query_service() -> Option<HashMap<String, DiskSmart>> {
    crate::service::client::query_via_service_raw().and_then(|raw| parse_service_map(&raw))
}

#[cfg(not(windows))]
pub fn query_service() -> Option<HashMap<String, DiskSmart>> {
    None
}

use std::collections::HashMap;
