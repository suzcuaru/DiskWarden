// Единое чтение SMART с физических дисков: используется и UI-приложением,
// и службой (LocalSystem). Значения сверены с CrystalDiskInfo.
//
// Источники (в порядке приоритета):
//  1. IOCTL_STORAGE_PREDICT_FAILURE — таблица ATA-атрибутов (нужен дескриптор
//     с GENERIC_READ, т.е. права администратора);
//  2. WMI root\wmi MSStorageDriver_FailurePredictData — та же таблица,
//     работает и без прав администратора;
//  3. NVMe: IOCTL_STORAGE_QUERY_PROPERTY (StorageDeviceProtocolSpecificProperty,
//     health-log 0x02) и StorageDeviceTemperatureProperty.
//
// Формат записи атрибута — 12 байт (IDRIVEATTRIBUTES), смещение 2 от начала:
//   [0] id  [1..3] служебные  [3] value  [4] worst  [5..11] raw (6 байт, LE)
#![allow(dead_code)]

use crate::dto::{DriveLifeDTO, SmartDTO};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, HANDLE};
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING, FILE_SHARE_READ, FILE_SHARE_WRITE};
#[cfg(windows)]
use windows::Win32::System::IO::DeviceIoControl;
#[cfg(windows)]
use windows::Win32::System::Ioctl::{
    IOCTL_STORAGE_PREDICT_FAILURE, NVMeDataTypeIdentify, NVMeDataTypeLogPage, PropertyStandardQuery,
    ProtocolTypeNvme, STORAGE_PREDICT_FAILURE, STORAGE_PROPERTY_QUERY,
    STORAGE_PROTOCOL_DATA_DESCRIPTOR, STORAGE_PROTOCOL_SPECIFIC_DATA,
};

const FILE_READ_ATTRIBUTES: u32 = 0x80;
const GENERIC_READ: u32 = 0x8000_0000;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x2D1400;
const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 0x2D1080;

/// Одна строка SMART-таблицы.
#[derive(Clone, Copy)]
pub struct Attr {
    pub id: u8,
    pub value: u8,
    pub worst: u8,
    pub threshold: u8,
    pub raw: u64,
}

impl Attr {
    /// Атрибуты, чей ненулевой raw означает дефекты поверхности.
    fn is_defect_kind(&self) -> bool {
        matches!(self.id, 5 | 197 | 198 | 187)
    }

    fn status(&self) -> &'static str {
        let thr = self.threshold;
        if thr > 0 && thr <= 100 && self.value <= thr {
            "critical"
        } else if self.is_defect_kind() && self.raw > 0 {
            "caution"
        } else if thr > 0 && thr <= 100 && self.value as u16 <= thr as u16 + (100 - thr as u16).max(1) / 2 {
            "caution"
        } else {
            "ok"
        }
    }
}

#[derive(Clone, serde::Serialize)]
pub struct DiskSmart {
    pub temperature_c: Option<i64>,
    /// Настоящий серийный номер из NVMe Identify (пусто — брать WMI-вариант)
    pub serial: String,
    pub smart_supported: bool,
    /// None — данных нет; Some(true) — критичных атрибутов нет
    pub healthy: Option<bool>,
    pub attrs: Vec<SmartDTO>,
    pub drive_life: Option<DriveLifeDTO>,
    /// Откуда получены данные: "ata", "wmi", "nvme", "temperature", "unavailable"
    pub source: String,
    /// Виртуальный диск (гипервизор не пробрасывает SMART физического накопителя)
    pub virtual_disk: bool,
    /// Причина недоступности SMART: "virtual_disk", "removable", "driver", "no_data"
    pub unavailable_reason: Option<String>,
}

/// Эвристика виртуального диска по модели/PNP-ID (Hyper-V, VMware, KVM/QEMU, VirtualBox, Xen).
pub fn is_virtual_disk(model: &str, pnp: &str) -> bool {
    let m = model.to_ascii_lowercase();
    let p = pnp.to_ascii_uppercase();
    const NAME_MARKERS: &[&str] = &[
        "virtual", "vmware", "vbox", "qemu", "virtio", "hyper-v", "xen", "bochs", "red hat",
    ];
    if NAME_MARKERS.iter().any(|k| m.contains(k)) {
        return true;
    }
    const PNP_MARKERS: &[&str] = &[
        "VEN_15AD", "VEN_1AF4", "VEN_80EE", "VEN_5853", "VEN_1234", // VMware / VirtIO / VirtualBox / QEMU
        "VEN_MSFT", "ACPI\\VPC", // Hyper-V
    ];
    PNP_MARKERS.iter().any(|k| p.contains(k))
}

fn unavailable_smart(virtual_disk: bool, reason: &str) -> DiskSmart {
    DiskSmart {
        serial: String::new(),
        temperature_c: None,
        smart_supported: false,
        healthy: None,
        attrs: vec![],
        drive_life: None,
        source: "unavailable".into(),
        virtual_disk,
        unavailable_reason: Some(reason.to_string()),
    }
}

fn dbg(msg: &str) {
    if std::env::var("DW_SMART_DEBUG").is_ok() {
        eprintln!("[smart] {msg}");
    }
}

// ─────────────────────────── разбор таблицы ───────────────────────────

/// Разобрать 12-байтные записи атрибутов (WMI VendorSpecific и PREDICT_FAILURE).
pub fn parse_attrs(data: &[u8]) -> Vec<Attr> {
    let mut attrs = Vec::new();
    for i in 0..30 {
        let o = 2 + i * 12;
        if o + 12 > data.len() {
            break;
        }
        let id = data[o];
        if id == 0 {
            continue;
        }
        let mut b = [0u8; 8];
        b[..6].copy_from_slice(&data[o + 5..o + 11]);
        attrs.push(Attr { id, value: data[o + 3], worst: data[o + 4], threshold: 0, raw: u64::from_le_bytes(b) });
    }
    attrs
}

/// Разобрать таблицу порогов (MSStorageDriver_FailurePredictThresholds): id + порог.
pub fn parse_thresholds(data: &[u8]) -> HashMap<u8, u8> {
    let mut out = HashMap::new();
    for i in 0..30 {
        let o = 2 + i * 12;
        if o + 12 > data.len() || data[o] == 0 {
            continue;
        }
        out.insert(data[o], data[o + 1]);
    }
    out
}

/// Русские названия атрибутов; фирменные — как «Атрибут 0xA5».
pub fn attr_name(id: u8) -> String {
    let s: &str = match id {
        1 => "Частота ошибок чтения",
        3 => "Время раскрутки",
        4 => "Циклы старт/стоп",
        5 => "Переназначенные секторы",
        7 => "Ошибки позиционирования",
        9 => "Наработка (часы)",
        10 => "Повторные раскрутки",
        11 => "Повторная калибровка",
        12 => "Циклы включения",
        161 => "Доступный резерв",
        169 => "Остаток ресурса",
        170 => "Доступная резервная ёмкость",
        171 => "Сбои записи ячеек",
        172 => "Сбои стирания ячеек",
        173 => "Износ (выравнивание)",
        174 => "Аварийные отключения",
        184 => "Сквозные ошибки",
        187 => "Неисправимые ошибки",
        188 => "Командные таймауты",
        190 => "Температура воздуха",
        192 => "Аварийные отводы",
        193 => "Циклы загрузки/выгрузки",
        194 => "Температура",
        195 => "Аппаратные ошибки ECC",
        196 => "События переназначения",
        197 => "Нестабильные секторы",
        198 => "Неисправимые секторы",
        199 => "Ошибки CRC (UltraDMA)",
        200 => "Ошибки записи",
        230 => "Износ накопителя",
        231 => "Остаток ресурса SSD",
        232 => "Доступный резерв",
        233 => "Запись NAND",
        241 => "Всего записано (хост)",
        242 => "Всего прочитано (хост)",
        249 => "Запись NAND",
        _ => return format!("Атрибут 0x{id:02X}"),
    };
    s.to_string()
}

fn thousands(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('\u{a0}');
        }
        out.push(ch);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

fn fmt_bytes(bytes: u64) -> String {
    let gib = bytes as f64 / 1_073_741_824.0;
    let (v, u) = if gib >= 1024.0 { (gib / 1024.0, "ТиБ") } else { (gib, "ГиБ") };
    let txt = if v >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}") };
    format!("{} {u}", txt.replace('.', ","))
}

/// Человекочитаемый raw. `unit` — размер единицы атрибутов записи (233/241/242/249).
fn fmt_raw(a: &Attr, unit: u64) -> String {
    let n = a.raw;
    let b = n.to_le_bytes();
    match a.id {
        9 => format!("{} ч", thousands(n as i64)),
        // у SSD WDC/SanDisk: [температура, 0, мин, макс]
        190 | 194 if b[1] == 0 && b[2] > 0 && b[4] > 0 && b[2] <= b[0] && b[4] >= b[0] => {
            format!("{} °C (мин {}, макс {})", b[0], b[2], b[4])
        }
        190 | 194 => format!("{} °C", b[0]),
        169 if n <= 100 => format!("{n}% остатка"),
        230 => format!("{}% износа", a.value),
        233 | 241 | 242 | 249 => format!("{} (raw {})", fmt_bytes(n.saturating_mul(unit)), thousands(n as i64)),
        _ => thousands(n as i64),
    }
}

/// Размер единицы атрибутов записи (241/242) для данной модели, байт.
fn write_unit(attrs: &[Attr], model: &str, disk_size: u64) -> u64 {
    const GIB: u64 = 1 << 30;
    const MIB32: u64 = 32 << 20;
    let m = model.to_uppercase().replace(' ', "");
    if m.contains("WDS") || m.contains("SANDISK") || m.contains("SDSSD") {
        return GIB; // WD Blue / SanDisk: F1, F2, E9 — в ГиБ
    }
    // Phison и большинство старых SSD считают 32-МиБ единицами; если при 512 байтах
    // объём получается неправдоподобно малым для диска — это они
    match attrs.iter().find(|a| a.id == 241) {
        Some(a) if a.raw.saturating_mul(512) < disk_size / 100 => MIB32,
        _ => 512,
    }
}

/// Собрать DiskSmart по ATA-атрибутам.
fn build_ata(attrs: Vec<Attr>, thr: &HashMap<u8, u8>, temp_ioctl: Option<i64>, model: &str, disk_size: u64, source: &str) -> DiskSmart {
    let mut attrs = attrs;
    for a in attrs.iter_mut() {
        a.threshold = *thr.get(&a.id).unwrap_or(&0);
    }
    // критичные — первыми, дальше по возрастанию ID
    attrs.sort_by_key(|a| (if a.status() == "ok" { 1 } else { 0 }, a.id));
    let find = |id: u8| attrs.iter().find(|a| a.id == id).copied();
    let attr_temp = |id: u8| find(id).map(|a| (a.raw & 0xFF) as i64).filter(|t| (1..=120).contains(t));
    let temperature_c = temp_ioctl.or_else(|| attr_temp(194)).or_else(|| attr_temp(190));

    let below = attrs.iter().any(|a| a.threshold > 0 && a.threshold <= 100 && a.value <= a.threshold);
    let defects: u64 = attrs.iter().filter(|a| a.is_defect_kind()).map(|a| a.raw).sum();
    let healthy = Some(defects == 0 && !below);

    let unit = write_unit(&attrs, model, disk_size);
    let rows = attrs
        .iter()
        .map(|a| SmartDTO {
            attrId: a.id as i64,
            name: attr_name(a.id),
            value: a.value as i64,
            worst: a.worst as i64,
            threshold: a.threshold as i64,
            raw: fmt_raw(a, unit),
            status: a.status().to_string(),
        })
        .collect();

    // остаток ресурса: 169 (Phison, raw) → 230 (WD/SanDisk, 100-value) → 231 → 173
    let pct = |v: &i64| (0..=100).contains(v);
    let life_left = find(169)
        .filter(|a| a.raw <= 100)
        .map(|a| a.raw as i64)
        .or_else(|| find(230).map(|a| 100 - a.value as i64))
        .or_else(|| find(231).map(|a| a.value as i64))
        .or_else(|| find(173).map(|a| a.value as i64))
        .filter(|v| pct(v));
    let is_ssd = life_left.is_some();
    let spare = find(170).map(|a| a.value as i64).or_else(|| find(161).map(|a| a.raw as i64))
        .filter(|v| pct(v));
    let drive_life = DriveLifeDTO {
        sparePercent: spare,
        wearPercent: life_left.map(|l| 100 - l),
        lifeLeftPercent: life_left,
        tbwBytes: find(241).map(|a| (a.raw.saturating_mul(unit)) as i64),
        ratedTbwBytes: None,
        powerOnHours: find(9).map(|a| (a.raw & 0xFFFF) as i64),
        powerCycles: find(12).map(|a| a.raw as i64),
        unsafeShutdowns: find(174).map(|a| a.raw as i64),
    };
    let has_life = is_ssd || drive_life.powerOnHours.is_some() || drive_life.powerCycles.is_some();
    DiskSmart {
        serial: String::new(),
        temperature_c,
        smart_supported: true,
        healthy,
        attrs: rows,
        drive_life: if has_life { Some(drive_life) } else { None },
        source: source.to_string(),
        virtual_disk: false,
        unavailable_reason: None,
    }
}

// ─────────────────────────── NVMe ───────────────────────────

/// DiskSmart из NVMe health-лога (страница 0x02, 512 байт).
pub fn build_nvme(log: &[u8; 512], temp_ioctl: Option<i64>) -> DiskSmart {
    let u16le = |o: usize| u16::from_le_bytes([log[o], log[o + 1]]);
    let u128le = |o: usize| u128::from_le_bytes(log[o..o + 16].try_into().unwrap_or([0; 16]));
    let kelvin = u16le(1) as f64;
    let temperature_c = temp_ioctl.or_else(|| (200.0..500.0).contains(&kelvin).then(|| (kelvin - 273.15).round() as i64));
    let critical = log[0];
    let spare = log[3] as i64; // available spare, %
    let used = log[5] as i64; // percentage used, %
    let units = |o: usize| u128le(o).min(i64::MAX as u128) as i64;
    let written = u128le(48).saturating_mul(131_072).min(i64::MAX as u128) as i64;
    let read = u128le(32).saturating_mul(131_072).min(i64::MAX as u128) as i64;
    let life = DriveLifeDTO {
        sparePercent: Some(spare),
        wearPercent: Some(used),
        lifeLeftPercent: Some(100i64.saturating_sub(used).max(0)),
        tbwBytes: Some(written),
        ratedTbwBytes: None,
        powerOnHours: Some(units(128)),
        powerCycles: Some(units(112)),
        unsafeShutdowns: Some(units(144)),
    };
    let row = |id: i64, name: &str, raw: String, status: &str| SmartDTO {
        attrId: id,
        name: name.to_string(),
        value: 100,
        worst: 100,
        threshold: 0,
        raw,
        status: status.to_string(),
    };
    let ok = if critical == 0 { "ok" } else { "critical" };
    let attrs = vec![
        row(0, "Критические предупреждения", if critical == 0 { "нет".into() } else { format!("{critical:#04x}") }, ok),
        row(194, "Температура (composite)", format!("{} °C", temperature_c.map(|t| t.to_string()).unwrap_or_else(|| "—".into())), ok),
        row(170, "Доступный резерв", format!("{spare}% (порог {}%)", log[4]), if spare as u16 > log[4] as u16 { "ok" } else { "critical" }),
        row(231, "Остаток ресурса", format!("{}%", 100i64.saturating_sub(used).max(0)), if used < 100 { "ok" } else { "critical" }),
        row(241, "Всего записано", fmt_bytes(written as u64), "ok"),
        row(242, "Всего прочитано", fmt_bytes(read as u64), "ok"),
        row(9, "Наработка (часы)", format!("{} ч", thousands(life.powerOnHours.unwrap_or(0))), "ok"),
        row(12, "Циклы включения", thousands(life.powerCycles.unwrap_or(0)), "ok"),
        row(174, "Аварийные отключения", thousands(life.unsafeShutdowns.unwrap_or(0)), "ok"),
        row(199, "Ошибки носителя", thousands(units(176)), if units(176) == 0 { "ok" } else { "caution" }),
    ];
    DiskSmart {
        serial: String::new(),
        temperature_c,
        smart_supported: true,
        // «Ошибки носителя» (199) даёт caution, но раньше здоровье оставалось
        // healthy — из-за этого счётчик предупреждений в обзоре показывал 0.
        healthy: Some(critical == 0 && units(176) == 0),
        attrs,
        drive_life: Some(life),
        source: "nvme".into(),
        virtual_disk: false,
        unavailable_reason: None,
    }
}

// ─────────────────────────── низкоуровневое чтение ───────────────────────────

#[cfg(windows)]
struct DriveInfo {
    index: u32,
    model: String,
    pnp: String,
    size: u64,
}

#[cfg(windows)]
unsafe fn open_path(path: &str, access: u32) -> Option<HANDLE> {
    let w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let h = CreateFileW(
        PCWSTR(w.as_ptr()),
        access,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        None,
        OPEN_EXISTING,
        Default::default(),
        HANDLE::default(),
    )
    .ok()?;
    if h.is_invalid() {
        None
    } else {
        Some(h)
    }
}

/// Температура через StorageDeviceTemperatureProperty (NVMe/большинство SSD),
/// работает без прав администратора.
#[cfg(windows)]
fn temperature_ioctl(h: HANDLE) -> Option<i64> {
    unsafe {
        let q = STORAGE_PROPERTY_QUERY {
            PropertyId: windows::Win32::System::Ioctl::StorageDeviceTemperatureProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut out = [0u8; 1024];
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&q as *const _ as *const core::ffi::c_void),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(out.as_mut_ptr() as *mut core::ffi::c_void),
            out.len() as u32,
            Some(&mut ret as *mut u32),
            None,
        );
        if ok.is_err() || (ret as usize) < 24 {
            return None;
        }
        // STORAGE_TEMPERATURE_DATA_DESCRIPTOR: Version, Size, InfoCount, затем
        // записи по 12 байт: Index(u16), Temperature(i16, К), пороги.
        // раскладка дескриптора меняется между сборками Windows (записи начинаются
        // то с 12-го, то с 24-го байта), поэтому ищем первую запись по её признакам:
        // Index = 0, температура 1..=150, за ней порог (обычно 0x5A или флаг 0x8000)
        let i16le = |o: usize| i16::from_le_bytes([out[o], out[o + 1]]);
        for o in (8..=48).step_by(2) {
            let temp = i16le(o + 2);
            let next = u16::from_le_bytes([out[o + 4], out[o + 5]]);
            if i16le(o) == 0 && (1..=150).contains(&temp) && (next == 0x5A || next & 0x8000 != 0) {
                // драйвер отдаёт уже цельсии (сверено с CrystalDiskInfo)
                return Some(temp as i64);
            }
        }
        None
    }
}

/// Таблица ATA-атрибутов через IOCTL_STORAGE_PREDICT_FAILURE (нужен GENERIC_READ).
#[cfg(windows)]
fn smart_attrs_predict_failure(h: HANDLE) -> Option<Vec<Attr>> {
    unsafe {
        let mut pred = STORAGE_PREDICT_FAILURE::default();
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_PREDICT_FAILURE,
            None,
            0,
            Some(&mut pred as *mut STORAGE_PREDICT_FAILURE as *mut core::ffi::c_void),
            std::mem::size_of::<STORAGE_PREDICT_FAILURE>() as u32,
            Some(&mut ret as *mut u32),
            None,
        );
        if ok.is_err() {
            return None;
        }
        let attrs = parse_attrs(&pred.VendorSpecific);
        if attrs.is_empty() {
            None
        } else {
            Some(attrs)
        }
    }
}

/// NVMe Identify Controller (CNS 01) через StorageDeviceProtocolSpecificProperty —
/// здесь лежит настоящий серийный номер (WMI часто возвращает кривую форму).
#[cfg(windows)]
fn nvme_identify_ioctl(h: HANDLE) -> Option<[u8; 4096]> {
    unsafe {
        let pd = STORAGE_PROTOCOL_SPECIFIC_DATA {
            ProtocolType: ProtocolTypeNvme,
            DataType: NVMeDataTypeIdentify.0 as u32,
            ProtocolDataRequestValue: 1, // CNS 01 — Identify Controller
            ProtocolDataOffset: std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32,
            ProtocolDataLength: 4096,
            ..Default::default()
        };
        let hdr = 8;
        let q_sz = hdr + std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
        let mut qbuf = vec![0u8; q_sz];
        let q = STORAGE_PROPERTY_QUERY {
            PropertyId: windows::Win32::System::Ioctl::StorageDeviceProtocolSpecificProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        std::ptr::copy_nonoverlapping(&q as *const _ as *const u8, qbuf.as_mut_ptr(), hdr);
        std::ptr::copy_nonoverlapping(&pd as *const _ as *const u8, qbuf.as_mut_ptr().add(hdr), std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>());
        let desc = std::mem::size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>();
        let mut out = vec![0u8; desc + 4096];
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(qbuf.as_ptr() as *const core::ffi::c_void),
            q_sz as u32,
            Some(out.as_mut_ptr() as *mut core::ffi::c_void),
            out.len() as u32,
            Some(&mut ret as *mut u32),
            None,
        );
        if ok.is_err() {
            return None;
        }
        let resp = &*(out.as_ptr() as *const STORAGE_PROTOCOL_DATA_DESCRIPTOR);
        let off = (8 + resp.ProtocolSpecificData.ProtocolDataOffset as usize).max(desc);
        if off + 4096 > out.len() {
            return None;
        }
        let mut id = [0u8; 4096];
        id.copy_from_slice(&out[off..off + 4096]);
        (id.iter().any(|&b| b != 0)).then_some(id)
    }
}

/// Серийный номер из Identify Controller: байты 4..24, ASCII.
#[cfg(windows)]
fn nvme_serial(id: &[u8; 4096]) -> String {
    let raw = &id[4..24];
    let s: String = raw
        .iter()
        .map(|&b| if b == 0 { b' ' } else { b })
        .collect::<Vec<u8>>()
        .iter()
        .map(|&b| b as char)
        .collect();
    s.trim().trim_end_matches('.').trim().to_string()
}

/// NVMe health-log (страница 0x02) через StorageDeviceProtocolSpecificProperty.
#[cfg(windows)]
fn nvme_health_ioctl(h: HANDLE) -> Option<[u8; 512]> {
    unsafe {
        let pd = STORAGE_PROTOCOL_SPECIFIC_DATA {
            ProtocolType: ProtocolTypeNvme,
            DataType: NVMeDataTypeLogPage.0 as u32,
            ProtocolDataRequestValue: 0x02, // SMART / health information
            ProtocolDataOffset: std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32,
            ProtocolDataLength: 512,
            ..Default::default()
        };
        // вход: STORAGE_PROPERTY_QUERY (PropertyId, QueryType) + STORAGE_PROTOCOL_SPECIFIC_DATA
        let hdr = 8;
        let q_sz = hdr + std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
        let mut qbuf = vec![0u8; q_sz];
        let q = STORAGE_PROPERTY_QUERY {
            PropertyId: windows::Win32::System::Ioctl::StorageDeviceProtocolSpecificProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        std::ptr::copy_nonoverlapping(&q as *const _ as *const u8, qbuf.as_mut_ptr(), hdr);
        std::ptr::copy_nonoverlapping(&pd as *const _ as *const u8, qbuf.as_mut_ptr().add(hdr), std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>());
        let desc = std::mem::size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>();
        let mut out = vec![0u8; desc + 512];
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(qbuf.as_ptr() as *const core::ffi::c_void),
            q_sz as u32,
            Some(out.as_mut_ptr() as *mut core::ffi::c_void),
            out.len() as u32,
            Some(&mut ret as *mut u32),
            None,
        );
        if ok.is_err() {
            return None;
        }
        // смещение данных в ответе считается от начала STORAGE_PROTOCOL_SPECIFIC_DATA (8 байт)
        let resp = &*(out.as_ptr() as *const STORAGE_PROTOCOL_DATA_DESCRIPTOR);
        let off = (8 + resp.ProtocolSpecificData.ProtocolDataOffset as usize).max(desc);
        if off + 512 > out.len() {
            return None;
        }
        let mut log = [0u8; 512];
        log.copy_from_slice(&out[off..off + 512]);
        (log.iter().any(|&b| b != 0)).then_some(log)
    }
}

// ─────────────────────────── WMI ───────────────────────────

#[cfg(windows)]
#[derive(serde::Deserialize)]
#[allow(non_snake_case)]
struct PredictData {
    InstanceName: String,
    VendorSpecific: Vec<u8>,
}

#[cfg(windows)]
#[derive(serde::Deserialize)]
#[allow(non_snake_case)]
struct Drive {
    Index: u32,
    Model: String,
    PNPDeviceID: String,
    Size: u64,
}

/// InstanceName → атрибуты (WMI, root\wmi).
#[cfg(windows)]
fn wmi_attrs() -> Vec<(String, Vec<Attr>)> {
    let Ok(com) = wmi::COMLibrary::new() else { return vec![] };
    let Ok(wmi) = wmi::WMIConnection::with_namespace_path(r"ROOT\WMI", com) else { return vec![] };
    let rows: Vec<PredictData> = wmi
        .raw_query("SELECT InstanceName, VendorSpecific FROM MSStorageDriver_FailurePredictData")
        .unwrap_or_default();
    rows.into_iter()
        .map(|r| {
            let a = parse_attrs(&r.VendorSpecific);
            (r.InstanceName, a)
        })
        .filter(|(_, a)| !a.is_empty())
        .collect()
}

/// InstanceName → пороги (WMI, root\wmi).
#[cfg(windows)]
fn wmi_thresholds() -> HashMap<String, HashMap<u8, u8>> {
    let Ok(com) = wmi::COMLibrary::new() else { return HashMap::new() };
    let Ok(wmi) = wmi::WMIConnection::with_namespace_path(r"ROOT\WMI", com) else { return HashMap::new() };
    let rows: Vec<PredictData> = wmi
        .raw_query("SELECT InstanceName, VendorSpecific FROM MSStorageDriver_FailurePredictThresholds")
        .unwrap_or_default();
    rows.into_iter().map(|r| (r.InstanceName.clone(), parse_thresholds(&r.VendorSpecific))).collect()
}

/// WMI-запись привязывается к диску по PNPDeviceID: InstanceName совпадает с ним
/// без учёта регистра, но хвост обрезан, а в конце добавлен «_N».
#[cfg(windows)]
fn instance_matches(instance: &str, pnp: &str) -> bool {
    let base = instance.rsplit_once('_').map(|(b, _)| b).unwrap_or(instance).to_lowercase();
    let pnp = pnp.to_lowercase();
    base.len() >= 20 && (pnp.starts_with(&base) || base.starts_with(&pnp))
}

#[cfg(windows)]
fn win32_drives() -> Vec<DriveInfo> {
    let Ok(com) = wmi::COMLibrary::new() else { return vec![] };
    let Ok(wmi) = wmi::WMIConnection::new(com) else { return vec![] };
    let rows: Vec<Drive> = wmi
        .raw_query("SELECT Index, Model, PNPDeviceID, Size FROM Win32_DiskDrive")
        .unwrap_or_default();
    let mut v: Vec<DriveInfo> = rows
        .into_iter()
        .map(|d| DriveInfo { index: d.Index, model: d.Model.trim().to_string(), pnp: d.PNPDeviceID, size: d.Size })
        .collect();
    v.sort_by_key(|d| d.index);
    v
}

/// Номер физического диска по букве тома (IOCTL_STORAGE_GET_DEVICE_NUMBER).
#[cfg(windows)]
fn disk_number_for_letter(letter: char) -> Option<u32> {
    unsafe {
        let h = open_path(&format!(r"\\.\{letter}:"), FILE_READ_ATTRIBUTES)?;
        let mut out = [0u8; 12];
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            None,
            0,
            Some(out.as_mut_ptr() as *mut core::ffi::c_void),
            out.len() as u32,
            Some(&mut ret as *mut u32),
            None,
        );
        let _ = CloseHandle(h);
        if ok.is_err() || (ret as usize) < 8 {
            return None;
        }
        Some(u32::from_le_bytes([out[4], out[5], out[6], out[7]]))
    }
}

// ─────────────────────────── сборка снимка ───────────────────────────

/// Чтение SMART всех физических дисков + раскладка по буквам томов.
#[cfg(windows)]
pub fn read_all() -> HashMap<String, DiskSmart> {
    let mut drives = win32_drives();
    if drives.is_empty() {
        // WMI недоступен — перебираем индексы вручную
        drives = (0..16u32)
            .filter(|&n| unsafe { open_path(&format!(r"\\.\PhysicalDrive{n}"), FILE_READ_ATTRIBUTES).is_some() })
            .map(|n| DriveInfo { index: n, model: String::new(), pnp: String::new(), size: 0 })
            .collect();
    }
    let tables = wmi_attrs();
    let thresholds = wmi_thresholds();
    dbg(&format!("WMI: {} таблиц, {} наборов порогов", tables.len(), thresholds.len()));

    let mut phys: HashMap<u32, DiskSmart> = HashMap::new();
    for d in &drives {
        let virtual_disk = is_virtual_disk(&d.model, &d.pnp);
        // флешки и карты памяти SMART не отдают
        if d.pnp.to_uppercase().starts_with("USBSTOR") {
            phys.insert(d.index, unavailable_smart(virtual_disk, "removable"));
            continue;
        }
        unsafe {
            let Some(h) = open_path(&format!(r"\\.\PhysicalDrive{}", d.index), FILE_READ_ATTRIBUTES) else {
                dbg(&format!("PD{}: не открывается", d.index));
                let reason = if virtual_disk { "virtual_disk" } else { "driver" };
                phys.insert(d.index, unavailable_smart(virtual_disk, reason));
                continue;
            };
            let temp = temperature_ioctl(h);
            let mut result: Option<DiskSmart> = None;
            let mut source = "";

            // 0. NVMe health-log (работает без прав администратора)
            if let Some(log) = nvme_health_ioctl(h) {
                dbg(&format!("PD{}: NVMe health-log, temp={temp:?}", d.index));
                let mut res = build_nvme(&log, temp);
                // настоящий серийный номер из Identify Controller вместо кривой WMI-формы
                match nvme_identify_ioctl(h) {
                    Some(id) => {
                        let s = nvme_serial(&id);
                        if !s.is_empty() {
                            res.serial = s;
                        }
                    }
                    None => dbg(&format!("PD{}: Identify недоступен", d.index)),
                }
                result = Some(res);
                source = "nvme";
            }
            // 1. прямой опрос ATA-диска (нужны права администратора)
            if result.is_none() {
                if let Some(ha) = open_path(&format!(r"\\.\PhysicalDrive{}", d.index), GENERIC_READ) {
                    if let Some(attrs) = smart_attrs_predict_failure(ha) {
                        let thr = tables
                            .iter()
                            .find(|(inst, _)| instance_matches(inst, &d.pnp))
                            .and_then(|(inst, _)| thresholds.get(inst).cloned())
                            .unwrap_or_default();
                        dbg(&format!("PD{}: PREDICT_FAILURE, {} атрибутов, temp={temp:?}", d.index, attrs.len()));
                        result = Some(build_ata(attrs, &thr, temp, &d.model, d.size, "ata"));
                        source = "ata";
                    }
                    let _ = CloseHandle(ha);
                }
            }
            let _ = CloseHandle(h);

            // 2. WMI (работает без прав администратора)
            if result.is_none() {
                if let Some((inst, attrs)) = tables.iter().find(|(inst, _)| instance_matches(inst, &d.pnp)) {
                    let thr = thresholds.get(inst).cloned().unwrap_or_default();
                    dbg(&format!("PD{}: WMI [{}], {} атрибутов, {} порогов", d.index, inst, attrs.len(), thr.len()));
                    result = Some(build_ata(attrs.clone(), &thr, temp, &d.model, d.size, "wmi"));
                    source = "wmi";
                }
            }
            // 3. только температура
            if result.is_none() {
                if let Some(t) = temp {
                    dbg(&format!("PD{}: только температура {t}°C", d.index));
                    result = Some(DiskSmart {
                        serial: String::new(),
                        temperature_c: Some(t),
                        smart_supported: false,
                        healthy: None,
                        attrs: vec![],
                        drive_life: None,
                        source: "temperature".into(),
                        virtual_disk,
                        unavailable_reason: None,
                    });
                    source = "temperature";
                }
            }
            match result {
                Some(mut s) => {
                    // у WMI-таблицы нет температуры, если диск её не отдаёт атрибутом
                    if s.temperature_c.is_none() {
                        s.temperature_c = temp;
                    }
                    s.source = source.to_string();
                    s.virtual_disk = virtual_disk;
                    phys.insert(d.index, s);
                }
                None => {
                    dbg(&format!("PD{} ({}) [{}]: SMART недоступен", d.index, d.model, d.pnp));
                    let reason = if virtual_disk { "virtual_disk" } else { "driver" };
                    phys.insert(d.index, unavailable_smart(virtual_disk, reason));
                }
            }
        }
    }

    let mut out: HashMap<String, DiskSmart> = HashMap::new();
    for l in b'C'..=b'Z' {
        let letter = (l as char).to_string();
        if let Some(n) = disk_number_for_letter(l as char) {
            if let Some(s) = phys.get(&n) {
                out.insert(format!("{letter}:"), s.clone());
            }
        }
    }
    out
}

/// Снимок одного тома по букве ("C:" или "C").
#[cfg(windows)]
pub fn read_smart_for(letter: &str) -> Option<DiskSmart> {
    let l = letter.trim_end_matches(':').to_uppercase();
    read_all().get(&format!("{l}:")).cloned()
}

#[cfg(not(windows))]
pub fn read_all() -> HashMap<String, DiskSmart> {
    HashMap::new()
}

#[cfg(not(windows))]
pub fn read_smart_for(_letter: &str) -> Option<DiskSmart> {
    None
}

// ─────────────────────────── кэш ───────────────────────────

// кэш: буква тома → SMART (обновление раз в pollTempSec из настроек, по умолчанию 60 с)
static CACHE: Mutex<Option<(Instant, HashMap<String, DiskSmart>)>> = Mutex::new(None);
static TTL_SEC: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(60);

/// Период актуальности кэша SMART/температуры, с (настройка pollTempSec).
pub fn set_ttl(sec: u64) {
    TTL_SEC.store(sec.clamp(5, 600), std::sync::atomic::Ordering::SeqCst);
}

pub fn smart_for(letter: &str) -> DiskSmart {
    let letter = letter.trim_end_matches(':').to_uppercase();
    let ttl = TTL_SEC.load(std::sync::atomic::Ordering::SeqCst);
    let guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((t, m)) = &*guard {
        if t.elapsed().as_secs() < ttl {
            if let Some(s) = m.get(&format!("{letter}:")) {
                return s.clone();
            }
        }
    }
    drop(guard);
    let map = read_all();
    let s = map.get(&format!("{letter}:")).cloned().unwrap_or_else(|| DiskSmart {
        serial: String::new(),
        temperature_c: None,
        smart_supported: false,
        healthy: None,
        attrs: vec![],
        drive_life: None,
        source: "unavailable".into(),
        virtual_disk: false,
        unavailable_reason: Some("no_data".into()),
    });
    // пустой снимок не кэшируем: первые секунды после запуска WMI может быть не готов
    if !map.is_empty() {
        *CACHE.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), map));
    }
    s
}

/// Сбросить кэш (после установки/удаления службы).
pub fn invalidate() {
    *CACHE.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_virtual_disks() {
        assert!(is_virtual_disk("Msft Virtual Disk", "SCSI\\DISK&VEN_MSFT&PROD_VIRTUAL_DISK"));
        assert!(is_virtual_disk("VMware Virtual disk", "SCSI\\DISK&VEN_VMWARE"));
        assert!(is_virtual_disk("QEMU HARDDISK", "SCSI\\DISK&VEN_QEMU&PROD_HARDDISK"));
        assert!(is_virtual_disk("VBOX HARDDISK", ""));
        assert!(is_virtual_disk("Red Hat VirtIO", ""));
        assert!(is_virtual_disk("", "PCI\\VEN_15AD&DEV_07B0"));
        assert!(!is_virtual_disk("Samsung SSD 980 PRO", "SCSI\\DISK&VEN_NVME&PROD_SAMSUNG"));
        assert!(!is_virtual_disk("WDC WD10EZEX", "IDE\\DISK&VEN_WDC"));
    }

    #[test]
    fn parse_attrs_reads_records() {
        // заголовок (2 байта, игнорируется) + одна запись атрибутов
        let mut data = vec![0u8; 2 + 12];
        data[2] = 9; // id — Наработка (часы)
        data[5] = 50; // value
        data[6] = 40; // worst
        data[7..13].copy_from_slice(&1000u64.to_le_bytes()[..6]); // raw=1000
        let attrs = parse_attrs(&data);
        assert_eq!(attrs.len(), 1);
        let a = attrs[0];
        assert_eq!(a.id, 9);
        assert_eq!(a.value, 50);
        assert_eq!(a.worst, 40);
        assert_eq!(a.raw, 1000);
        assert_eq!(a.threshold, 0);
    }

    #[test]
    fn parse_attrs_skips_zero_id_and_short_data() {
        let mut data = vec![0u8; 2 + 12];
        data[2] = 0; // id=0 → пропускается
        assert!(parse_attrs(&data).is_empty());
        assert!(parse_attrs(&[0u8; 5]).is_empty()); // данные короче записи
        // две записи
        let mut d = vec![0u8; 2 + 24];
        d[2] = 5;
        d[5] = 100;
        d[6] = 100;
        d[14] = 197; // вторая запись (o=2+12=14)
        d[17] = 200;
        d[18] = 200;
        let attrs = parse_attrs(&d);
        assert_eq!(attrs.len(), 2);
        assert_eq!(attrs[0].id, 5);
        assert_eq!(attrs[1].id, 197);
    }

    #[test]
    fn parse_thresholds_maps_id_to_threshold() {
        let mut data = vec![0u8; 2 + 12];
        data[2] = 5; // id
        data[3] = 10; // порог
        let thr = parse_thresholds(&data);
        assert_eq!(thr.get(&5), Some(&10));
        let mut d2 = vec![0u8; 2 + 12];
        d2[2] = 0;
        d2[3] = 5;
        assert!(parse_thresholds(&d2).is_empty()); // id=0 пропускается
    }

    #[test]
    fn attr_name_known_and_fallback() {
        assert_eq!(attr_name(1), "Частота ошибок чтения");
        assert_eq!(attr_name(5), "Переназначенные секторы");
        assert_eq!(attr_name(9), "Наработка (часы)");
        assert_eq!(attr_name(194), "Температура");
        assert_eq!(attr_name(2), "Атрибут 0x02"); // неизвестный → fallback
        assert_eq!(attr_name(254), "Атрибут 0xFE");
    }

    #[test]
    fn attr_status_logic() {
        // порог > 0 и value <= порог → critical
        assert_eq!(Attr { id: 5, value: 5, worst: 5, threshold: 10, raw: 0 }.status(), "critical");
        // defect-kind (5/197/198/187) с raw>0 → caution
        assert_eq!(Attr { id: 197, value: 100, worst: 100, threshold: 0, raw: 3 }.status(), "caution");
        // обычный с raw>0, не defect, без порога → ok
        assert_eq!(Attr { id: 9, value: 100, worst: 100, threshold: 0, raw: 5 }.status(), "ok");
        // value接近порога, но не <= порога → caution
        assert_eq!(Attr { id: 5, value: 20, worst: 20, threshold: 10, raw: 0 }.status(), "caution");
    }

    #[test]
    fn is_defect_kind_ids() {
        for id in [5u8, 197, 198, 187] {
            assert!(Attr { id, value: 0, worst: 0, threshold: 0, raw: 0 }.is_defect_kind());
        }
        assert!(!Attr { id: 9, value: 0, worst: 0, threshold: 0, raw: 0 }.is_defect_kind());
    }

    #[test]
    fn thousands_formats_with_nbsp() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1\u{a0}000");
        assert_eq!(thousands(1_000_000), "1\u{a0}000\u{a0}000");
        assert_eq!(thousands(-1000), "-1\u{a0}000");
    }

    #[test]
    fn fmt_bytes_gib_tib() {
        assert_eq!(fmt_bytes(0), "0,0 ГиБ");
        assert_eq!(fmt_bytes(1_073_741_824), "1,0 ГиБ");
        assert_eq!(fmt_bytes(1024 * 1_073_741_824), "1,0 ТиБ");
        assert_eq!(fmt_bytes(200 * 1_073_741_824), "200 ГиБ"); // >=100 без десятичных
    }

    #[test]
    fn fmt_raw_variants() {
        let a9 = Attr { id: 9, value: 0, worst: 0, threshold: 0, raw: 1500 };
        assert_eq!(fmt_raw(&a9, 512), "1\u{a0}500 ч");
        // температура: b[0]=40, остальные 0 → «40 °C»
        let a190 = Attr { id: 190, value: 0, worst: 0, threshold: 0, raw: 40 };
        assert_eq!(fmt_raw(&a190, 512), "40 °C");
        assert_eq!(fmt_raw(&Attr { id: 169, value: 0, worst: 0, threshold: 0, raw: 80 }, 512), "80% остатка");
        assert_eq!(fmt_raw(&Attr { id: 230, value: 15, worst: 0, threshold: 0, raw: 0 }, 512), "15% износа");
        assert_eq!(fmt_raw(&Attr { id: 12, value: 0, worst: 0, threshold: 0, raw: 42 }, 512), "42");
    }

    #[test]
    fn write_unit_by_model() {
        assert_eq!(write_unit(&[], "WDS72PH1", 0), 1u64 << 30); // WD → ГиБ
        assert_eq!(write_unit(&[], "SANDISK X400", 0), 1u64 << 30);
        assert_eq!(write_unit(&[], "GENERIC SSD", 1u64 << 30), 512); // нет атрибута 241
        // атрибут 241: raw*512 < disk/100 → 32 МиБ единица
        let small = Attr { id: 241, value: 0, worst: 0, threshold: 0, raw: 100 };
        assert_eq!(write_unit(&[small], "PHISON SSD", 1u64 << 30), 32u64 << 20);
        let big = Attr { id: 241, value: 0, worst: 0, threshold: 0, raw: 1_000_000 };
        assert_eq!(write_unit(&[big], "PHISON SSD", 1u64 << 30), 512);
    }
}
