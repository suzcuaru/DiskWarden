// SMART для UI: сначала привилегированная служба DiskWardenService (пайп),
// затем прямое чтение через smart_core (WMI работает и без прав администратора).
#![allow(dead_code)]

pub use crate::smart_core::{smart_for, DiskSmart};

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
