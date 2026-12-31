// Реальные диски системы: логические тома через Win32 API, метаданные носителя
// (модель, тип SSD/HDD/NVMe) через WMI, температура — см. smart.rs.
use crate::dto::RealDisk;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

#[cfg(windows)]
use windows::Win32::Foundation::{ERROR_MORE_DATA, NO_ERROR};
#[cfg(windows)]
use windows::Win32::NetworkManagement::WNet::WNetGetConnectionW;
#[cfg(windows)]
use windows::core::PWSTR;
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    REG_SZ, REG_VALUE_TYPE,
};

// DRIVE_* из winbase.h: 2 = съёмный носитель, 3 = фиксированный диск, 4 = сетевой
#[cfg(windows)]
const DRIVE_REMOVABLE: u32 = 2;
#[cfg(windows)]
const DRIVE_FIXED: u32 = 3;
#[cfg(windows)]
const DRIVE_REMOTE: u32 = 4;

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

// ── WMI-кэш: метаданные носителей (обновляется раз в 30 с) ──

#[derive(Clone, Default)]
pub struct VolumeMeta {
    pub model: String,
    pub serial: String,
    pub media_type: String, // SSD | HDD | SCM | ""
    pub bus_type: Option<u16>, // шина из MSFT_PhysicalDisk (17 = NVMe)
    /// Скрытый раздел (MSFT_Partition.IsHidden или GPT-атрибут Hidden)
    pub hidden: bool,
}

static WMI_CACHE: Mutex<Option<(Instant, HashMap<String, VolumeMeta>)>> = Mutex::new(None);

// Сетевые тома, перечисленные КЛИЕНТОМ в пользовательской сессии.
// Служба работает под LocalSystem (сессия 0) и не видит `net use` пользователя —
// клиент передаёт их по IPC, а enumerate() добавляет к своему списку.
static CLIENT_DISKS: Mutex<Vec<RealDisk>> = Mutex::new(Vec::new());

/// Принять диски и устройства из клиентского процесса. Локальные тома
/// игнорируются: их надёжнее перечислять в службе (она видит все физические
/// диски). Сетевые `net use` и MTP-устройства доступны только в сессии пользователя.
pub fn set_client_disks(list: Vec<RealDisk>) {
    let remote: Vec<RealDisk> = list
        .into_iter()
        .filter(|d| d.kind == "network" || d.kind == "portable")
        .collect();
    *CLIENT_DISKS.lock().unwrap_or_else(|p| p.into_inner()) = remote;
}

fn wmi_volume_meta() -> HashMap<String, VolumeMeta> {
    if let Some((t, m)) = &*WMI_CACHE.lock().unwrap() {
        if t.elapsed().as_secs() < 30 {
            return m.clone();
        }
    }
    let map = query_wmi_meta().unwrap_or_default();
    // пустой результат (WMI ещё не готов сразу после запуска) не кэшируем
    if !map.is_empty() {
        *WMI_CACHE.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), map.clone()));
    }
    map
}

#[cfg(windows)]
fn query_wmi_meta() -> Option<HashMap<String, VolumeMeta>> {
    use serde::Deserialize;
    use wmi::{COMLibrary, WMIConnection};

    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct Assoc {
        Antecedent: String, // Win32_DiskPartition
        Dependent: String,  // Win32_LogicalDisk
    }
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct PartToDrive {
        Antecedent: String, // Win32_DiskDrive
        Dependent: String,  // Win32_DiskPartition
    }
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct DiskDrive {
        Index: Option<i64>,
        Model: Option<String>,
        SerialNumber: Option<String>,
    }
    #[derive(Deserialize)]
    #[allow(non_snake_case, dead_code)] // Model приходит из WMI, читается выборочно
    struct MsftDrive {
        DeviceId: String,
        // MediaType/BusType у MSFT_PhysicalDisk — uint16 (3 = HDD, 4 = SSD, 17 = NVMe)
        MediaType: Option<u16>,
        BusType: Option<u16>,
        Model: Option<String>,
    }
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct MsftPartition {
        AccessPaths: Option<Vec<String>>,
        DriveLetter: Option<String>,
        IsHidden: Option<bool>,
        GptAttributes: Option<u64>,
    }

    let com = COMLibrary::new().ok()?;
    let wmi = WMIConnection::new(com).ok()?;
    let storage = WMIConnection::with_namespace_path(
        r"\\.\root\Microsoft\Windows\Storage",
        COMLibrary::new().ok()?,
    )
    .ok()?;

    let drives: Vec<DiskDrive> = wmi
        .raw_query("SELECT Index, Model, SerialNumber FROM Win32_DiskDrive")
        .ok()?;
    let msft: Vec<MsftDrive> = storage
        .raw_query("SELECT DeviceId, MediaType, BusType, Model FROM MSFT_PhysicalDisk")
        .unwrap_or_default();
    let msft_by_index: HashMap<i64, MsftDrive> = msft
        .into_iter()
        .filter_map(|d| {
            let n: i64 = d.DeviceId.trim().parse().ok()?;
            Some((n, d))
        })
        .collect();

    // диск → модель/тип носителя
    let mut drive_meta: HashMap<i64, VolumeMeta> = HashMap::new();
    for d in &drives {
        let idx = d.Index.unwrap_or(-1);
        let model = d.Model.clone().unwrap_or_default();
        let m = msft_by_index.get(&idx);
        let media = match m.and_then(|x| x.MediaType) {
            Some(3) => "HDD".to_string(),
            Some(4) => "SSD".to_string(),
            _ => String::new(),
        };
        let serial = d.SerialNumber.clone().unwrap_or_default();
        let bus_type = m.and_then(|x| x.BusType);
        drive_meta.insert(idx, VolumeMeta { model, serial: serial.trim().to_string(), media_type: media, bus_type, hidden: false });
    }
    // Скрытые разделы (например, служебный/чужой раздел без буквы или с буквой):
    // IsHidden либо GPT-атрибут Hidden (бит 62 = 0x4000_0000_0000_0000).
    let parts: Vec<MsftPartition> = storage
        .raw_query("SELECT AccessPaths, DriveLetter, IsHidden, GptAttributes FROM MSFT_Partition")
        .unwrap_or_default();
    let mut hidden_letters: std::collections::HashSet<char> = std::collections::HashSet::new();
    for p in &parts {
        let gpt_hidden = p.GptAttributes.map(|a| a & 0x4000_0000_0000_0000 != 0).unwrap_or(false);
        if !(p.IsHidden.unwrap_or(false) || gpt_hidden) {
            continue;
        }
        for ap in p.AccessPaths.iter().flatten() {
            let b = ap.as_bytes();
            if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                hidden_letters.insert(b[0].to_ascii_uppercase() as char);
            }
        }
        if let Some(dl) = &p.DriveLetter {
            if let Some(c) = dl.chars().next().filter(|c| c.is_ascii_alphabetic()) {
                hidden_letters.insert(c.to_ascii_uppercase());
            }
        }
    }

    // том → раздел → физический диск
    let ld2part: Vec<Assoc> = wmi
        .raw_query("SELECT Antecedent, Dependent FROM Win32_LogicalDiskToPartition")
        .ok()?;
    let part2drive: Vec<PartToDrive> = wmi
        .raw_query("SELECT Antecedent, Dependent FROM Win32_DiskDriveToDiskPartition")
        .ok()?;

    // DeviceID раздела → индекс физического диска
    let mut part_to_idx: HashMap<String, i64> = HashMap::new();
    for p in &part2drive {
        // Antecedent вида "\\SUZUC\root\cimv2:Win32_DiskDrive.DeviceID="\\\\.\\PHYSICALDRIVE0""
        let ant = &p.Antecedent;
        let idx = if let Some(pos) = ant.find("PHYSICALDRIVE") {
            ant[pos + 13..]
                .trim_end_matches('"')
                .parse::<i64>()
                .unwrap_or(-1)
        } else {
            -1
        };
        if let Some(eq) = p.Dependent.find("DeviceID=") {
            part_to_idx.insert(p.Dependent[eq + 9..].trim_matches('"').to_string(), idx);
        }
    }

    let mut out: HashMap<String, VolumeMeta> = HashMap::new();
    for a in &ld2part {
        if let Some(eq) = a.Dependent.find("DeviceID=") {
            let letter = a.Dependent[eq + 9..].trim_matches('"').to_string();
            if let Some(eq2) = a.Antecedent.find("DeviceID=") {
                let part = a.Antecedent[eq2 + 9..].trim_matches('"').to_string();
                if let Some(&idx) = part_to_idx.get(&part) {
                    if let Some(m) = drive_meta.get(&idx) {
                        let mut mm = m.clone();
                        let lc = letter.chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or(' ');
                        mm.hidden = hidden_letters.contains(&lc);
                        out.insert(letter.to_uppercase(), mm);
                    }
                }
            }
        }
    }
    Some(out)
}

#[cfg(not(windows))]
fn query_wmi_meta() -> Option<HashMap<String, VolumeMeta>> {
    None
}

// ── перечисление томов ──

/// Определять съёмные носители (флешки, внешние USB) — настройка detectRemovable,
/// по умолчанию включена; задаётся на старте и при изменении в настройках.
static DETECT_REMOVABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_detect_removable(on: bool) {
    DETECT_REMOVABLE.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// Сопоставления сетевых дисков из HKCU\Network (буква → UNC RemotePath).
/// Повышенный процесс (другая сессия входа) не видит `net use` пользователя,
/// но записи реестра HKCU\Network остаются доступны — по ним восстанавливаем
/// подключённые сетевые диски и переводим пути вида `Z:\...` в UNC.
#[cfg(windows)]
pub fn registry_mapped_drives() -> HashMap<char, String> {
    let mut out = HashMap::new();
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(wide("Network").as_ptr()), 0, KEY_READ, &mut root) != windows::Win32::Foundation::ERROR_SUCCESS {
            return out;
        }
        let mut idx = 0u32;
        loop {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            let rc = RegEnumKeyExW(root, idx, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR(std::ptr::null_mut()), None, None);
            if rc != windows::Win32::Foundation::ERROR_SUCCESS {
                break;
            }
            idx += 1;
            let sub = from_wide(&name);
            let letter = match sub.chars().next() {
                Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase(),
                _ => continue,
            };
            let mut subkey = HKEY::default();
            if RegOpenKeyExW(root, PCWSTR(wide(&sub).as_ptr()), 0, KEY_READ, &mut subkey) != windows::Win32::Foundation::ERROR_SUCCESS {
                continue;
            }
            let mut rtype = REG_VALUE_TYPE::default();
            let mut buf = [0u16; 1024];
            let mut cb = (buf.len() * 2) as u32;
            let ok = RegQueryValueExW(
                subkey,
                PCWSTR(wide("RemotePath").as_ptr()),
                None,
                Some(&mut rtype),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut cb),
            ) == windows::Win32::Foundation::ERROR_SUCCESS;
            let _ = RegCloseKey(subkey);
            if ok && rtype == REG_SZ {
                let unc = from_wide(&buf);
                if !unc.is_empty() {
                    out.insert(letter, unc);
                }
            }
        }
        let _ = RegCloseKey(root);
    }
    out
}

#[cfg(not(windows))]
pub fn registry_mapped_drives() -> HashMap<char, String> {
    HashMap::new()
}

/// Перевести путь на отображаемом сетевом диске (`Z:\dir`) в UNC по HKCU\Network.
/// Пути без буквы диска и локальные буквы возвращаются как есть.
pub fn resolve_net_path(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let letter = bytes[0].to_ascii_uppercase() as char;
        let map = registry_mapped_drives();
        if let Some(unc) = map.get(&letter) {
            let rest = &path[2..];
            return format!("{}{}", unc.trim_end_matches('\\'), rest);
        }
    }
    path.to_string()
}

/// Сетевой ли путь: UNC (`\\server\share`) или буква сетевого диска.
pub fn is_network_path(path: &str) -> bool {
    let p = path.trim();
    if p.starts_with("\\\\") {
        return true;
    }
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let letter = bytes[0].to_ascii_uppercase() as char;
        if registry_mapped_drives().contains_key(&letter) {
            return true;
        }
        #[cfg(windows)]
        {
            let root = format!("{}:\\", letter);
            return unsafe { GetDriveTypeW(PCWSTR(wide(&root).as_ptr())) } == DRIVE_REMOTE;
        }
    }
    false
}

#[cfg(windows)]
/// Файл-маркер в корне носителя: уникальный ID переживает смену буквы,
/// имени тома и переустановку; скрытый + системный, чтобы не мешал.
pub const MARKER_FILE: &str = "DiskWarden.diskid";

fn ensure_marker(root: &str) -> Option<String> {
    if root.is_empty() || root.starts_with("\\\\") { return None; }
    let path = std::path::Path::new(root).join(MARKER_FILE);
    if let Ok(s) = std::fs::read_to_string(&path) {
        let t = s.trim();
        if (16..=64).contains(&t.len()) && t.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(t.to_string());
        }
    }
    let id = crate::webaccess::random_hex(16);
    if std::fs::write(&path, &id).is_ok() {
        #[cfg(windows)]
        {
            use windows::core::PCWSTR;
            use windows::Win32::Storage::FileSystem::{
                SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM,
            };
            let mut w: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
            w.push(0);
            unsafe {
                let _ = SetFileAttributesW(PCWSTR::from_raw(w.as_ptr()), FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM);
            }
        }
        return Some(id);
    }
    None
}

/// Стабильный отпечаток носителя: маркер > серийник > модель+ФС+объём > имя+объём.
/// Смена буквы или имени тома не создаёт «новое устройство».
pub fn disk_fingerprint(d: &crate::dto::RealDisk) -> String {
    if d.kind == "network" || d.kind == "portable" { return String::new(); }
    if let Some(m) = ensure_marker(&d.target) { return format!("M:{}", m); }
    let serial: String = d.serial.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
    if serial.len() >= 4 { return format!("S:{}", serial); }
    let gb = d.total_bytes / (1024 * 1024 * 1024);
    if !d.model.is_empty() {
        return format!("F:{}-{}-{}", d.model.to_ascii_uppercase(), d.file_system.to_ascii_uppercase(), gb);
    }
    format!("N:{}-{}", d.name.to_ascii_uppercase(), gb)
}

pub fn enumerate() -> Vec<RealDisk> {
    let mut out = Vec::new();
    let meta = wmi_volume_meta();
    let sys_drive = std::env::var("SYSTEMDRIVE").unwrap_or_else(|_| "C:".into());
    let sys_letter = sys_drive.chars().next().unwrap_or('C');

    let bits = unsafe { GetLogicalDrives() };
    let reg_map = registry_mapped_drives();

    for i in 0..26u32 {
        let letter = char::from(b'A' + i as u8);
        let mapped_unc = reg_map.get(&letter).cloned();
        let present = bits & (1 << i) != 0;
        if !present && mapped_unc.is_none() {
            continue;
        }
        let root = format!("{letter}:\\");
        let rootw = wide(&root);

        let dtype = if present { unsafe { GetDriveTypeW(PCWSTR(rootw.as_ptr())) } } else { DRIVE_REMOTE };
        let is_net = dtype == DRIVE_REMOTE;
        let is_fixed = dtype == DRIVE_FIXED;
        let is_removable = dtype == DRIVE_REMOVABLE;
        // CD-ROM и приводы не обслуживаем; съёмные носители — только при включённом
        // определении (настройка detectRemovable, по умолчанию включено)
        if !is_net && !is_fixed && !(is_removable && DETECT_REMOVABLE.load(std::sync::atomic::Ordering::SeqCst)) {
            continue;
        }

        // файловая система + метка тома
        let mut label_buf = [0u16; 64];
        let mut fs_buf = [0u16; 64];
        let _ = unsafe {
            GetVolumeInformationW(
                PCWSTR(rootw.as_ptr()),
                Some(&mut label_buf),
                None,
                None,
                None,
                Some(&mut fs_buf),
            )
        };
        let label = from_wide(&label_buf);
        let fs = from_wide(&fs_buf);

        // занятое место
        let mut total: u64 = 0;
        let mut free: u64 = 0;
        let t0 = Instant::now();
        let mut ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(rootw.as_ptr()),
                None,
                Some(&mut total),
                Some(&mut free),
            )
        };
        if ok.is_err() {
            if let Some(unc) = &mapped_unc {
                let unc_root = format!("{}\\", unc.trim_end_matches('\\'));
                let uw = wide(&unc_root);
                ok = unsafe { GetDiskFreeSpaceExW(PCWSTR(uw.as_ptr()), None, Some(&mut total), Some(&mut free)) };
            }
        }
        let latency = t0.elapsed().as_secs_f64() * 1000.0;
        let reachable = ok.is_ok() && total > 0;
        let mut total = total as i64;
        let mut free = free as i64;
        if !reachable {
            // отключённый сетевой ресурс/недоступный том не выбрасываем из списка
            total = 0;
            free = 0;
        }
        let used = (total - free).max(0);

        let letter_upper = format!("{letter}:");
        let vm = meta.get(&letter_upper);
        // Скрытые разделы (служебные/чужой ОС) не показываем в программе, кроме системного диска.
        let hidden = vm.map(|m| m.hidden).unwrap_or(false);
        if hidden && !letter.eq_ignore_ascii_case(&sys_letter) {
            continue;
        }
        let smart = crate::smart::smart_for(&letter_upper);

        let (target, protocol, code) = if is_net {
            // UNC сетевого диска
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let rc = unsafe { WNetGetConnectionW(PCWSTR(rootw.as_ptr()), PWSTR(buf.as_mut_ptr()), &mut len) };
            let unc = if rc == NO_ERROR || rc == ERROR_MORE_DATA {
                from_wide(&buf)
            } else {
                mapped_unc.clone().unwrap_or_else(|| root.clone())
            };
            let code = format!("net-{:08x}", simple_hash(&unc));
            (unc, Some("SMB".into()), code)
        } else {
            (root.clone(), None, letter.to_lowercase().to_string())
        };

        let model = vm.map(|m| m.model.clone()).unwrap_or_default();
        // настоящий серийник из NVMe Identify точнее формы WMI (у NVMe-дисков WMI
        // возвращает кривую «0000_0000_..._0222.»); хвостовые точки/пробелы срезаем
        let mut serial = if !smart.serial.is_empty() { smart.serial.clone() } else { vm.map(|m| m.serial.clone()).unwrap_or_default() };
        serial = serial.trim().trim_end_matches('.').trim().to_string();
        let media = vm.map(|m| m.media_type.clone()).unwrap_or_default();
        // тип шины из MSFT_PhysicalDisk: 17 = NVMe (точнее эвристики по имени модели)
        let bus = vm.and_then(|m| m.bus_type);
        let drive_type = if is_net {
            "share".to_string()
        } else if is_removable {
            // флешки и внешние USB: отдельный тип, SMART у них обычно нет
            "removable".to_string()
        } else if bus == Some(17) || model.to_uppercase().contains("NVME") {
            "nvme".to_string()
        } else if media.eq_ignore_ascii_case("HDD") {
            "hdd".to_string()
        } else {
            "ssd".to_string()
        };

        let temperature = if is_net { None } else { smart.temperature_c };
        let smart_supported = !is_net && smart.smart_supported;
        // Диагностика SMART: источник, признак виртуального диска и причина недоступности.
        let smart_source = if is_net { "unavailable".to_string() }
            else if smart.source.is_empty() { "unavailable".to_string() }
            else { smart.source.clone() };
        let smart_unavailable_reason = if is_net {
            Some("network".to_string())
        } else if is_removable && !smart.smart_supported {
            smart.unavailable_reason.clone().or_else(|| Some("removable".to_string()))
        } else if !smart.smart_supported && smart_source == "unavailable" {
            smart.unavailable_reason.clone().or_else(|| Some("driver".to_string()))
        } else {
            smart.unavailable_reason.clone()
        };
        let virtual_disk = smart.virtual_disk;

        let usage_pct = if total > 0 { used as f64 * 100.0 / total as f64 } else { 0.0 };
        let health = if is_net || !reachable {
            "unknown".to_string()
        } else if temperature.unwrap_or(0) >= 75 || usage_pct >= 98.0 {
            "critical".to_string()
        } else if temperature.unwrap_or(0) >= 65 || usage_pct >= 93.0 {
            "warning".to_string()
        } else if smart.healthy == Some(false) {
            "warning".to_string()
        } else {
            "healthy".to_string()
        };
        // причина статуса: имя показателя, который «испортил» здоровье, — показывается
        // в интерфейсе вместо слов «Внимание/Критично» (по просьбе пользователя)
        let health_cause = if health == "critical" || health == "warning" {
            let (t_lim, u_lim) = if health == "critical" { (75, 98.0) } else { (65, 93.0) };
            if temperature.unwrap_or(0) >= t_lim {
                Some("Температура".to_string())
            } else if usage_pct >= u_lim {
                Some("Занятость".to_string())
            } else {
                // SMART: сначала критичный атрибут, затем предупреждение
                smart
                    .attrs
                    .iter()
                    .find(|a| a.status == "critical")
                    .or_else(|| smart.attrs.iter().find(|a| a.status == "caution"))
                    .map(|a| a.name.clone())
            }
        } else {
            None
        };

        let name = if is_net {
            let short = target
                .trim_start_matches('\\')
                .split('\\')
                .last()
                .unwrap_or("Сетевой ресурс")
                .to_string();
            format!("Сеть: {short} ({letter}:)")
        } else if label.is_empty() {
            if is_removable {
                format!("Съёмный диск ({letter}:)")
            } else {
                format!("Локальный диск ({letter}:)")
            }
        } else {
            format!("{label} ({letter}:)")
        };

        let name = if !reachable {
            format!("{name} (недоступен)")
        } else {
            name
        };

        out.push(RealDisk {
            id: code.clone(),
            code,
            name,
            target,
            kind: if is_net { "network".into() } else { "local".into() },
            protocol,
            drive_type,
            model,
            serial,
            file_system: if fs.is_empty() { "NTFS".into() } else { fs },
            total_bytes: total,
            free_bytes: free,
            is_system: letter.eq_ignore_ascii_case(&sys_letter),
            temperature_c: temperature,
            smart_supported,
            smart_source,
            smart_unavailable_reason,
            virtual_disk,
            hidden,
            health,
            health_cause,
            latency_ms: (latency * 10.0).round() / 10.0,
            drive_life: if is_net { None } else { smart.drive_life },
            fingerprint: String::new(),
        });
    }

    // идентификация носителей (маркер/серийник) — до мержа клиентских
    for d in out.iter_mut() {
        d.fingerprint = disk_fingerprint(d);
    }
    // Служба не видит пользовательские `net use`: добавляем сетевые тома,
    // которые передал клиент из своей сессии (по IPC).
    let client = CLIENT_DISKS.lock().unwrap_or_else(|p| p.into_inner()).clone();
    for d in client {
        if !out.iter().any(|x| x.id == d.id) {
            out.push(d);
        }
    }
    out
}

/// Не-Windows (Linux и пр.): локальные ФС из /proc/mounts, размеры через
/// statvfs. SMART/температуры недоступны — «данных нет»; сетевые и служебные
/// монтирования пропускаются.
#[cfg(not(windows))]
pub fn enumerate() -> Vec<RealDisk> {
    const REAL_FS: &[&str] = &[
        "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "jfs", "reiserfs", "zfs",
        "ntfs", "ntfs3", "vfat", "exfat", "msdos", "fuseblk",
    ];
    let mut out = Vec::new();
    let Ok(mounts) = std::fs::read_to_string("/proc/mounts") else { return out };
    let mut seen = std::collections::HashSet::new();
    for line in mounts.lines() {
        let mut it = line.split_whitespace();
        let (Some(dev), Some(mnt), Some(fs)) = (it.next(), it.next(), it.next()) else { continue };
        // nodev-псевдофайлыё (proc/sys/tmpfs/…) и дублирующие бинды — мимо
        if dev.starts_with("nodev") || !REAL_FS.contains(&fs) || !seen.insert(mnt.to_string()) {
            continue;
        }
        let Ok(cpath) = std::ffi::CString::new(mnt.replace("\\040", " ").replace("\\134", "\\")) else { continue };
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        unsafe {
            if libc::statvfs(cpath.as_ptr(), &mut st) != 0 {
                continue;
            }
        }
        let frsize = st.f_frsize.max(st.f_bsize) as i64;
        let total = (st.f_blocks as i64) * frsize;
        let free = (st.f_bavail as i64) * frsize;
        if total <= 0 {
            continue;
        }
        let is_system = mnt == "/";
        let code = if is_system { "root".to_string() } else { mnt.trim_start_matches('/').replace('/', "-") };
        let id = format!("ln-{:08x}", simple_hash(&format!("{dev}|{mnt}")));
        // подпись: метки томов нет — путь монтирования; для корня — понятное «системный»
        let name = if is_system { "Системный диск (/)".to_string() } else { mnt.to_string() };
        out.push(RealDisk {
            id,
            code,
            name,
            target: mnt.to_string(),
            kind: "local".into(),
            protocol: None,
            drive_type: "hdd".into(),
            model: dev.to_string(),
            serial: String::new(),
            file_system: fs.to_string(),
            total_bytes: total,
            free_bytes: free,
            is_system,
            temperature_c: None,
            smart_supported: false,
            smart_source: "unavailable".into(),
            smart_unavailable_reason: Some("unsupported_os".into()),
            virtual_disk: false,
            hidden: false,
            health: "unknown".into(),
            health_cause: None,
            latency_ms: 0.0,
            drive_life: None,
            fingerprint: String::new(),
        });
    }
    for d in out.iter_mut() {
        d.fingerprint = disk_fingerprint(d);
    }
    out
}

fn simple_hash(s: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for b in s.encode_utf16() {
        h = h.wrapping_mul(16777619) ^ b as u32;
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_hash_empty_is_fnv_basis() {
        assert_eq!(simple_hash(""), 2166136261);
    }

    #[test]
    fn simple_hash_deterministic_and_distinct() {
        assert_eq!(simple_hash("abc"), simple_hash("abc"));
        assert_ne!(simple_hash("a"), simple_hash("b"));
        assert_ne!(simple_hash("C:"), simple_hash("D:"));
    }

    #[cfg(windows)]
    #[test]
    fn wide_appends_nul_terminator() {
        assert_eq!(wide("abc"), vec![97, 98, 99, 0]);
        assert_eq!(wide(""), vec![0]);
        assert_eq!(wide("я"), vec![0x044F, 0]); // UTF-16 код-юнит + NUL
    }

    #[cfg(windows)]
    #[test]
    fn from_wide_reads_until_first_nul() {
        assert_eq!(from_wide(&[97, 98, 99, 0]), "abc");
        assert_eq!(from_wide(&[97, 98, 99]), "abc"); // без NUL — весь буфер
        assert_eq!(from_wide(&[97, 0, 98]), "a"); // стоп на первом NUL
        assert_eq!(from_wide(&[]), "");
    }

    #[cfg(windows)]
    #[test]
    fn wide_from_wide_roundtrip() {
        for s in ["", "abc", "C:\\Users\\test", "привет", "\u{1F600}"] {
            assert_eq!(from_wide(&wide(s)), s);
        }
    }
}
