// Портативные устройства (MTP: телефоны, плееры) в пользовательской сессии.
//
// Служба DiskWarden работает под LocalSystem в сессии 0 и не видит MTP-устройства,
// у которых нет буквы диска. Здесь мы напрямую запрашиваем оболочку Windows
// (Shell.Application COM, «Этот компьютер») из клиентского процесса и передаём
// результат службе по IPC — точно так же, как это уже делается для сетевых дисков.
//
// Никаких внешних процессов (PowerShell/cmd) не запускается: всё через COM.
// Модуль нужен только клиенту с окном: в headless-сборке COM-код мёртв.
#![cfg_attr(not(feature = "gui"), allow(dead_code))]

use crate::dto::RealDisk;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::core::{BSTR, GUID, Interface, VARIANT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{Folder, FolderItem, FolderItems, IShellDispatch};

/// GUID интерфейса WPD, по которому «Этот компьютер» показывает телефон.
const WPD_MARKER: &str = "#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";

/// CLSID Shell.Application.
const CLSID_SHELL_APPLICATION: GUID = GUID::from_u128(0x13709620_C279_11CE_A49E_444553540000);

/// COM живёт только пока есть этот guard; в końce вызывает CoUninitialize.
struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() && hr.0 != 1 {
            return Err(format!("CoInitializeEx: {hr:?}"));
        }
        Ok(Self { initialized: hr.0 != 1 })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

/// Создать Shell.Application в STA текущего потока.
fn shell(_com: &ComGuard) -> Result<IShellDispatch, String> {
    let dispatch: IShellDispatch = unsafe { CoCreateInstance(&CLSID_SHELL_APPLICATION, None, CLSCTX_ALL) }
        .map_err(|e| format!("CoCreateInstance(Shell.Application): {e}"))?;
    Ok(dispatch)
}

/// Простой glob без внешних крейтов: '*' → любые символы, '?' → один.
fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let n: Vec<char> = name.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ni;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn matches_any(patterns: &[String], name: &str) -> bool {
    patterns.is_empty() || patterns.iter().any(|p| glob_match(p, name))
}

/// Пункт «Этот компьютер» (17) — корень MTP-устройств.
fn computer_items(sh: &IShellDispatch) -> Result<FolderItems, String> {
    let folder = unsafe { sh.NameSpace(&VARIANT::from(17i32)) }.map_err(|e| e.to_string())?;
    unsafe { folder.Items() }.map_err(|e| e.to_string())
}

fn item_path(item: &FolderItem) -> String {
    unsafe { item.Path() }.map(|s| s.to_string()).unwrap_or_default()
}

fn item_name(item: &FolderItem) -> String {
    unsafe { item.Name() }.map(|s| s.to_string()).unwrap_or_default()
}

fn is_folder(item: &FolderItem) -> bool {
    unsafe { item.IsFolder() }.map(|v| v.0 != 0).unwrap_or(false)
}

fn item_folder(item: &FolderItem) -> Result<Folder, String> {
    let disp = unsafe { item.GetFolder() }.map_err(|e| e.to_string())?;
    disp.cast::<Folder>().map_err(|e| e.to_string())
}

/// Найти устройство по его shell-пути (обрабатывает обрезку '\SID-...').
fn resolve_device(sh: &IShellDispatch, target: &str) -> Result<Option<FolderItem>, String> {
    let mut dp = target.to_string();
    if let Some(i) = dp.find("\\SID-") {
        if i > 0 {
            dp.truncate(i);
        }
    }
    let items = computer_items(sh)?;
    let count = unsafe { items.Count() }.unwrap_or(0);
    for i in 0..count {
        let item = unsafe { items.Item(&VARIANT::from(i)) }.map_err(|e| e.to_string())?;
        if item_path(&item).eq_ignore_ascii_case(&dp) {
            return Ok(Some(item));
        }
    }
    Ok(None)
}

/// Первая папка внутри устройства — его хранилище.
fn resolve_storage(device: &FolderItem) -> Result<Option<Folder>, String> {
    let items = unsafe { item_folder(device)?.Items() }.map_err(|e| e.to_string())?;
    let count = unsafe { items.Count() }.unwrap_or(0);
    for i in 0..count {
        let item = unsafe { items.Item(&VARIANT::from(i)) }.map_err(|e| e.to_string())?;
        if is_folder(&item) {
            return Ok(Some(item_folder(&item)?));
        }
    }
    Ok(None)
}

/// Разрешить папку по устройству и относительному пути.
fn resolve_folder(device: &FolderItem, relative: &str) -> Result<Option<Folder>, String> {
    let Some(mut folder) = resolve_storage(device)? else { return Ok(None) };
    let rel = relative.replace('/', "\\");
    for part in rel.split('\\').filter(|s| !s.is_empty()) {
        let child = unsafe { folder.ParseName(&BSTR::from(part)) }.map_err(|e| e.to_string())?;
        if !is_folder(&child) {
            return Ok(None);
        }
        folder = item_folder(&child)?;
    }
    Ok(Some(folder))
}

/// Один файл, скопированный с MTP-устройства в staging.
#[derive(Clone, Deserialize, Serialize)]
pub struct StagedFile {
    /// имя файла на устройстве (для удаления original)
    pub name: String,
    pub size: i64,
    #[serde(rename = "shellPath")]
    pub shell_path: String,
    #[serde(rename = "parentPath")]
    pub parent_path: String,
    #[serde(rename = "parentRelative")]
    pub parent_relative: String,
    #[serde(rename = "stagedName")]
    pub staged_name: String,
}

fn hash(s: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for b in s.encode_utf16() {
        h = h.wrapping_mul(16777619) ^ b as u32;
    }
    h
}

/// Устройства из «Этот компьютер», доступные по MTP.
pub fn enumerate() -> Vec<RealDisk> {
    let com = match ComGuard::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[mtp] COM: {e}");
            return Vec::new();
        }
    };
    let sh = match shell(&com) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[mtp] Shell.Application: {e}");
            return Vec::new();
        }
    };
    let items = match computer_items(&sh) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("[mtp] «Этот компьютер»: {e}");
            return Vec::new();
        }
    };
    let count = unsafe { items.Count() }.unwrap_or(0);
    let mut out = Vec::new();
    for i in 0..count {
        let item = match unsafe { items.Item(&VARIANT::from(i)) } {
            Ok(v) => v,
            Err(_) => continue,
        };
        let device_path = item_path(&item);
        let lp = device_path.to_ascii_lowercase();
        // буквы дисков и сетевые тома — это не MTP-устройства
        let bytes = lp.as_bytes();
        let is_drive_root = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && !lp.starts_with("::{");
        if lp.is_empty() || is_drive_root {
            continue;
        }
        // разные прошивки/драйверы представляют телефон по-разному: WPD-маркер,
        // USB VID/PID, MTP/PTP, Android/iPhone — узнаём по любому из признаков
        let looks_portable = lp.contains(WPD_MARKER)
            || lp.contains("wpd")
            || lp.contains("usb#")
            || lp.contains("vid_")
            || lp.contains("mtp")
            || lp.contains("ptp")
            || lp.contains("android")
            || lp.contains("iphone")
            || lp.contains("apple");
        if !looks_portable {
            continue;
        }
        let name = item_name(&item);
        let mut target = device_path.clone();
        if let Ok(storage_items) = item_folder(&item).and_then(|f| unsafe { f.Items() }.map_err(|e| e.to_string())) {
            let n = unsafe { storage_items.Count() }.unwrap_or(0);
            for j in 0..n {
                if let Ok(child) = unsafe { storage_items.Item(&VARIANT::from(j)) } {
                    if is_folder(&child) {
                        target = item_path(&child);
                        break;
                    }
                }
            }
        }
        let key = format!("mtp-{:08x}", hash(&device_path));
        let serial = device_path
            .split('#')
            .find(|p| p.to_ascii_lowercase().starts_with("vid_"))
            .unwrap_or("")
            .to_string();
        out.push(RealDisk {
            id: key.clone(),
            code: key,
            name: name.clone(),
            target,
            kind: "portable".into(),
            protocol: Some("MTP".into()),
            drive_type: "mtp".into(),
            model: name,
            serial,
            file_system: "MTP".into(),
            total_bytes: 0,
            free_bytes: 0,
            is_system: false,
            temperature_c: None,
            smart_supported: false,
            smart_source: "unavailable".into(),
            smart_unavailable_reason: Some("mtp".into()),
            virtual_disk: false,
            hidden: false,
            health: "unknown".into(),
            health_cause: None,
            latency_ms: 0.0,
            drive_life: None,
            fingerprint: String::new(),
        });
    }
    out
}

/// Папка staging для одного запуска правила.
pub fn staging_dir(rule_id: &str) -> PathBuf {
    let base = std::env::var("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("DiskWarden")
        .join("staging")
        .join(rule_id.replace(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_', "_"));
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    base.join(stamp)
}

fn unique_name(staging: &Path, name: &str) -> String {
    if !staging.join(name).exists() {
        return name.to_string();
    }
    let path = Path::new(name);
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let base = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    for n in 1..10_000 {
        let candidate = format!("{base} ({n}){ext}");
        if !staging.join(&candidate).exists() {
            return candidate;
        }
    }
    name.to_string()
}

#[allow(clippy::too_many_arguments)]
fn walk(
    folder: &Folder,
    depth: i32,
    relative: &str,
    patterns: &[String],
    staging: &Path,
    dest: &Folder,
    out: &mut Vec<StagedFile>,
) -> Result<(), String> {
    if depth > 4 {
        return Ok(());
    }
    let items = unsafe { folder.Items() }.map_err(|e| e.to_string())?;
    let count = unsafe { items.Count() }.unwrap_or(0);
    for i in 0..count {
        let item = unsafe { items.Item(&VARIANT::from(i)) }.map_err(|e| e.to_string())?;
        if is_folder(&item) {
            if depth < 4 {
                let name = item_name(&item);
                let child_rel = if relative.is_empty() {
                    format!("{name}\\")
                } else {
                    format!("{relative}{name}\\")
                };
                walk(&item_folder(&item)?, depth + 1, &child_rel, patterns, staging, dest, out)?;
            }
            continue;
        }
        let name = item_name(&item);
        if !matches_any(patterns, &name) {
            continue;
        }
        let staged_name = unique_name(staging, &name);
        let item_variant: VARIANT = item.cast::<windows::core::IUnknown>()
            .map_err(|e| e.to_string())?
            .into();
        unsafe { dest.CopyHere(&item_variant, &VARIANT::from(16i32)) }.map_err(|e| e.to_string())?;
        let dest_file = staging.join(&staged_name);
        for _ in 0..200 {
            if dest_file.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Ok(md) = std::fs::metadata(&dest_file) {
            out.push(StagedFile {
                name,
                size: md.len() as i64,
                shell_path: item_path(&item),
                parent_path: relative.trim_end_matches('\\').to_string(),
                parent_relative: relative.trim_end_matches('\\').to_string(),
                staged_name,
            });
        }
    }
    Ok(())
}

/// Скопировать подходящие файлы с устройства в staging (оригиналы не трогаются).
pub fn collect(target: &str, relative: &str, file_types: &str, staging: &Path) -> Result<Vec<StagedFile>, String> {
    std::fs::create_dir_all(staging).map_err(|e| e.to_string())?;
    let _com = ComGuard::new()?;
    let sh = shell(&_com)?;
    let Some(device) = resolve_device(&sh, target)? else { return Ok(Vec::new()) };
    let Some(folder) = resolve_folder(&device, relative)? else { return Ok(Vec::new()) };
    let dest = unsafe { sh.NameSpace(&VARIANT::from(staging.to_string_lossy().as_ref())) }.map_err(|e| e.to_string())?;
    let patterns: Vec<String> = file_types
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = Vec::new();
    walk(&folder, 0, "", &patterns, staging, &dest, &mut out)?;
    Ok(out)
}

/// Удалить исходные файлы на устройстве после успешной архивации.
pub fn delete_originals(device_target: &str, files: &[StagedFile]) -> Result<usize, String> {
    if files.is_empty() {
        return Ok(0);
    }
    let _com = ComGuard::new()?;
    let sh = shell(&_com)?;
    let Some(device) = resolve_device(&sh, device_target)? else { return Ok(0) };
    let mut cache: HashMap<String, Option<Folder>> = HashMap::new();
    let mut count = 0usize;
    for entry in files {
        let rel = entry.parent_relative.clone();
        if !cache.contains_key(&rel) {
            cache.insert(rel.clone(), resolve_folder(&device, &rel)?);
        }
        let Some(folder) = cache.get(&rel).and_then(|f| f.as_ref()) else { continue };
        if let Ok(item) = unsafe { folder.ParseName(&BSTR::from(entry.name.as_str())) } {
            if unsafe { item.InvokeVerb(&VARIANT::from("delete")) }.is_ok() {
                count += 1;
            }
        }
    }
    Ok(count)
}
