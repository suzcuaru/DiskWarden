// Портативные устройства (MTP: телефоны, плееры) в пользовательской сессии.
//
// Служба DiskWarden работает под LocalSystem в сессии 0 и не видит MTP-устройства,
// у которых нет буквы диска. Здесь мы спрашиваем оболочку Windows (Shell.Application,
// «Этот компьютер») из клиентского процесса и передаём результат службе по IPC —
// точно так же, как это уже делается для сетевых дисков пользователя.
//
// Shell.Application — COM-объект только пользовательской сессии, поэтому весь
// обмен идёт через небольшой PowerShell-скрипт: он перечисляет устройства,
// копирует файлы в локальный staging и удаляет оригиналы после архивации.
// Никаких новых внешних зависимостей и сетевых портов при этом не появляется.

use crate::dto::RealDisk;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

/// GUID интерфейса WPD, по которому «Этот компьютер» показывает телефон.
const WPD_MARKER: &str = "#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";

const HELPER: &str = r##"
param([string]$Mode = "list", [string]$Params = "", [string]$Out = "")
$ErrorActionPreference = "Stop"
$sh = New-Object -ComObject Shell.Application
function Read-Params {
    if ($Params -and (Test-Path -LiteralPath $Params)) {
        return Get-Content -LiteralPath $Params -Raw -Encoding UTF8 | ConvertFrom-Json
    }
    return @{}
}
function Write-Result($value) {
    $json = @($value) | ConvertTo-Json -Depth 8 -Compress
    [System.IO.File]::WriteAllText($Out, $json, [System.Text.Encoding]::UTF8)
}

if ($Mode -eq "list") {
    $found = @()
    foreach ($item in $sh.NameSpace(17).Items()) {
        $path = [string]$item.Path
        if ($path.IndexOf("#{6ac27878-a6fa-4155-ba85-f98f491d4f33}", [StringComparison]::OrdinalIgnoreCase) -lt 0) { continue }
        $target = $path
        try {
            $storage = @($item.GetFolder.Items() | Where-Object { $_.IsFolder }) | Select-Object -First 1
            if ($null -ne $storage) { $target = [string]$storage.Path }
        } catch { }
        $found += @{ name = [string]$item.Name; devicePath = $path; target = $target }
    }
    Write-Result $found
    exit 0
}

function Resolve-Device($target) {
    $dp = [string]$target
    $idx = $dp.IndexOf('\SID-')
    if ($idx -gt 0) { $dp = $dp.Substring(0, $idx) }
    foreach ($item in $sh.NameSpace(17).Items()) {
        if ([string]$item.Path -eq $dp) { return $item }
    }
    return $null
}
function Resolve-Storage($device) {
    $storage = @($device.GetFolder.Items() | Where-Object { $_.IsFolder }) | Select-Object -First 1
    if ($null -eq $storage) { return $null }
    return $storage.GetFolder
}
function Resolve-Folder($device, $relative) {
    $folder = Resolve-Storage $device
    if ($null -eq $folder) { return $null }
    $rel = [string]$relative
    if (-not $rel) { return $folder }
    foreach ($part in ($rel.Replace('/', '\').Split('\') | Where-Object { $_ })) {
        $child = $folder.ParseName($part)
        if ($null -eq $child -or -not $child.IsFolder) { return $null }
        $folder = $child.GetFolder
    }
    return $folder
}

if ($Mode -eq "collect") {
    $p = Read-Params
    $staging = [string]$p.staging
    [void][System.IO.Directory]::CreateDirectory($staging)
    $device = Resolve-Device ([string]$p.target)
    if ($null -eq $device) { Write-Result @(); exit 0 }
    $folder = Resolve-Folder $device ([string]$p.relative)
    if ($null -eq $folder) { Write-Result @(); exit 0 }
    $dest = $sh.NameSpace($staging)
    $patterns = @([string]$p.fileTypes -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    if ($patterns.Count -eq 0) { $patterns = @('*') }
    $expr = '^(' + (($patterns | ForEach-Object { [regex]::Escape($_).Replace('\*', '.*').Replace('\?', '.') }) -join '|') + ')$'
    $regex = [regex]::new($expr, [Text.RegularExpressions.RegexOptions]::IgnoreCase)
    $result = New-Object System.Collections.ArrayList

    function Walk-Folder($current, $depth, $relative) {
        if ($depth -gt 4 -or $null -eq $current) { return }
        foreach ($item in $current.Items()) {
            if ($item.IsFolder) {
                if ($depth -lt 4) { Walk-Folder $item.GetFolder ($depth + 1) ($relative + [string]$item.Name + '\') }
                continue
            }
            $name = [string]$item.Name
            if (-not $regex.IsMatch($name)) { continue }
            $destName = $name
            $n = 1
            while (Test-Path -LiteralPath (Join-Path $staging $destName)) {
                $ext = [IO.Path]::GetExtension($name)
                $base = [IO.Path]::GetFileNameWithoutExtension($name)
                $destName = "$base ($n)$ext"
                $n++
            }
            $dest.CopyHere($item, 16)
            $destFile = Join-Path $staging $destName
            for ($k = 0; $k -lt 200 -and -not (Test-Path -LiteralPath $destFile); $k++) { Start-Sleep -Milliseconds 50 }
            if (Test-Path -LiteralPath $destFile) {
                $fi = Get-Item -LiteralPath $destFile
                [void]$result.Add(@{
                    name = $name
                    size = [int64]$fi.Length
                    shellPath = [string]$item.Path
                    parentPath = [string]$current.Self.Path
                    parentRelative = ([string]$relative).TrimEnd('\')
                    stagedName = $destName
                })
            }
        }
    }
    Walk-Folder $folder 0 ''
    Write-Result @($result.ToArray())
    exit 0
}

if ($Mode -eq "delete") {
    $p = Read-Params
    $device = Resolve-Device ([string]$p.target)
    if ($null -eq $device) { Write-Result @{ deleted = 0 }; exit 0 }
    $count = 0
    $cache = @{}
    foreach ($entry in $p.files) {
        try {
            $rel = [string]$entry.parentRelative
            if (-not $cache.ContainsKey($rel)) { $cache[$rel] = Resolve-Folder $device $rel }
            $folder = $cache[$rel]
            if ($null -eq $folder) { continue }
            $item = $folder.ParseName([string]$entry.name)
            if ($null -ne $item) { $item.InvokeVerb("delete"); $count++ }
        } catch { }
    }
    Write-Result @{ deleted = $count }
    exit 0
}

Write-Result @{ error = "unknown mode" }
exit 1
"##;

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

fn helper_path() -> PathBuf {
    std::env::temp_dir().join("dw-mtp-helper.ps1")
}

fn work_dir() -> PathBuf {
    std::env::temp_dir().join(format!("dw-mtp-{}", std::process::id()))
}

/// Скрипт перезаписывается каждый вызов: так новая сборка сразу подхватывает правки.
fn ensure_helper() -> Result<PathBuf, String> {
    let p = helper_path();
    std::fs::write(&p, HELPER).map_err(|e| format!("не удалось записать dw-mtp-helper.ps1: {e}"))?;
    Ok(p)
}

/// Вызвать PowerShell-хелпер. Параметры и результат идут через файлы JSON,
/// чтобы не экранировать кавычки и кириллицу в аргументах командной строки.
fn call(mode: &str, params: Option<Value>) -> Result<Value, String> {
    let script = ensure_helper()?;
    let dir = work_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let in_file = dir.join("params.json");
    let out_file = dir.join("result.json");
    let _ = std::fs::remove_file(&out_file);
    std::fs::write(&in_file, serde_json::to_string(&params.unwrap_or_else(|| json!({}))).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script.to_string_lossy(),
            "-Mode",
            mode,
            "-Params",
            &in_file.to_string_lossy(),
            "-Out",
            &out_file.to_string_lossy(),
        ])
        .output()
        .map_err(|e| format!("powershell.exe: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() { "PowerShell завершился с ошибкой".into() } else { err });
    }
    let text = std::fs::read_to_string(&out_file).map_err(|e| format!("нет результата PowerShell: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("неверный результат PowerShell: {e} · {text}"))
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
    let value = match call("list", None) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[mtp] перечисление: {e}");
            return Vec::new();
        }
    };
    let Some(arr) = value.as_array() else { return Vec::new() };
    arr.iter()
        .filter_map(|v| {
            let name = v.get("name")?.as_str()?.to_string();
            let device_path = v.get("devicePath")?.as_str()?.to_string();
            let target = v.get("target").and_then(|x| x.as_str()).unwrap_or(&device_path).to_string();
            if !device_path.to_ascii_lowercase().contains(WPD_MARKER) {
                return None;
            }
            let key = format!("mtp-{:08x}", hash(&device_path));
            let serial = device_path
                .split('#')
                .find(|p| p.to_ascii_lowercase().starts_with("vid_"))
                .unwrap_or("")
                .to_string();
            Some(RealDisk {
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
                // ёмкость MTP через Shell unreliable — показываем как неизвестную
                total_bytes: 0,
                free_bytes: 0,
                is_system: false,
                temperature_c: None,
                smart_supported: false,
                health: "unknown".into(),
                latency_ms: 0.0,
                drive_life: None,
            })
        })
        .collect()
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

/// Скопировать подходящие файлы с устройства в staging (оригиналы не трогаются).
pub fn collect(target: &str, relative: &str, file_types: &str, staging: &Path) -> Result<Vec<StagedFile>, String> {
    let value = call(
        "collect",
        Some(json!({
            "target": target,
            "relative": relative,
            "fileTypes": file_types,
            "staging": staging.to_string_lossy(),
        })),
    )?;
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// Удалить исходные файлы на устройстве после успешной архивации.
pub fn delete_originals(device_target: &str, files: &[StagedFile]) -> Result<usize, String> {
    if files.is_empty() {
        return Ok(0);
    }
    let value = call(
        "delete",
        Some(json!({ "target": device_target, "files": files })),
    )?;
    Ok(value.get("deleted").and_then(|v| v.as_u64()).unwrap_or(0) as usize)
}
