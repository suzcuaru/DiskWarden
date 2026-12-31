// Категории мусора: скан/очистка, правила очистки, умный поиск мусора на дисках.

use crate::db::{log_event, now_ms};
use crate::dto::RealDisk;
use rusqlite::{params, Connection as Conn};
use std::fs;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;
use zip::write::FileOptions as ZipWriteOptions;
use zip::{CompressionMethod, ZipWriter};

use super::dups::scan_duplicates_many;
use super::{category, fmt_gb, gb_label, mtime_ms, MB};
/// Буква тома из пути RealDisk («C:\» → «C»).
fn disk_letter(target: &str) -> String {
    target.chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_default()
}

/// Том, где стоит Windows (WINDIR есть и в службе LocalSystem).
fn windows_drive() -> String {
    let w = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    w.chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_default()
}

/// Профили пользователей на этом томе. В службе (LocalSystem) переменные
/// LOCALAPPDATA/TEMP/USERPROFILE указывают в системный профиль — категории
/// строим по реестру HKLM\...\ProfileList, как и в остальном ядре.
#[cfg(windows)]
fn user_profile_roots(letter: &str) -> Vec<PathBuf> {
    crate::ops::profiles::list()
        .into_iter()
        .filter(|p| p.drive == letter)
        .map(|p| p.root)
        .collect()
}

#[cfg(not(windows))]
fn user_profile_roots(_letter: &str) -> Vec<PathBuf> {
    std::env::var("HOME").ok().map(PathBuf::from).into_iter().collect()
}

/// Реальные корневые каталоги категории НА КОНКРЕТНОМ диске. Системные каталоги
/// Windows и профили пользователей физически есть только на своих томах — на
/// остальных дисках возвращается пустой список (категории нечего сканировать).
fn category_roots(cat_id: &str, disk: &RealDisk) -> Vec<PathBuf> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let letter = disk_letter(&disk.target);
    let is_win_volume = !letter.is_empty() && letter == windows_drive();
    let profiles = user_profile_roots(&letter);
    let local = |p: &PathBuf| p.join(r"AppData\Local");
    let roaming = |p: &PathBuf| p.join(r"AppData\Roaming");
    match cat_id {
        "win-temp" => {
            if is_win_volume { vec![PathBuf::from(&windir).join("Temp")] } else { vec![] }
        }
        "user-temp" => profiles.iter().map(|p| local(p).join("Temp")).collect(),
        "browser-cache" => {
            let mut v = Vec::new();
            for p in &profiles {
                let l = local(p);
                v.push(l.join(r"Google\Chrome\User Data\Default\Cache"));
                v.push(l.join(r"Google\Chrome\User Data\Default\Code Cache"));
                v.push(l.join(r"Microsoft\Edge\User Data\Default\Cache"));
                if let Ok(rd) = fs::read_dir(l.join(r"Mozilla\Firefox\Profiles")) {
                    for e in rd.flatten() { v.push(e.path().join("cache2")); }
                }
            }
            v
        }
        "recycle-bin" => vec![PathBuf::from(&disk.target).join("$Recycle.Bin")],
        "thumbnails" => profiles.iter().map(|p| local(p).join(r"Microsoft\Windows\Explorer")).collect(),
        "updates" => {
            if is_win_volume {
                vec![PathBuf::from(&windir).join(r"SoftwareDistribution\Download"), PathBuf::from(&windir).join(r"WinSxS\Temp")]
            } else { vec![] }
        }
        "store-cache" => {
            let mut v = Vec::new();
            for p in &profiles {
                if let Ok(rd) = fs::read_dir(local(p).join("Packages")) {
                    for e in rd.flatten() {
                        let name = e.file_name().to_string_lossy().to_lowercase();
                        if name.contains("winstore") {
                            v.push(e.path().join(r"AC\INetCache"));
                            v.push(e.path().join("TempState"));
                        }
                    }
                }
            }
            v
        }
        "dump-logs" => {
            let mut v = Vec::new();
            if is_win_volume {
                v.push(PathBuf::from(&windir).join("Minidump"));
                let pd = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into());
                v.push(PathBuf::from(&pd).join(r"Microsoft\Windows\WER\ReportArchive"));
                v.push(PathBuf::from(&pd).join(r"Microsoft\Windows\WER\ReportQueue"));
            }
            for p in &profiles {
                let l = local(p);
                v.push(l.join("CrashDumps"));
                v.push(l.join(r"Microsoft\Windows\WER\ReportArchive"));
                v.push(l.join(r"Microsoft\Windows\WER\ReportQueue"));
            }
            v
        }
        "downloads" => profiles.iter().map(|p| p.join("Downloads")).collect(),
        "shader-cache" => {
            let mut v = Vec::new();
            for p in &profiles {
                let l = local(p);
                v.push(l.join("D3DSCache"));
                v.push(l.join(r"NVIDIA\DXCache"));
                v.push(l.join(r"NVIDIA\GLCache"));
                v.push(l.join(r"NVIDIA Corporation\NV_Cache"));
                v.push(l.join(r"AMD\DxCache"));
                v.push(l.join(r"AMD\GLCache"));
                v.push(l.join(r"AMD\VkCache"));
            }
            v
        }
        "app-cache" => {
            let mut v = Vec::new();
            for p in &profiles {
                let l = local(p);
                let r = roaming(p);
                for base in [&l, &r] {
                    v.push(base.join(r"Discord\Cache"));
                    v.push(base.join(r"Discord\Code Cache"));
                    v.push(base.join(r"Discord\GPUCache"));
                    v.push(base.join(r"Slack\Cache"));
                    v.push(base.join(r"Slack\Code Cache"));
                    v.push(base.join(r"Slack\GPUCache"));
                    v.push(base.join(r"Microsoft\Teams\Cache"));
                    v.push(base.join(r"Microsoft\Teams\Code Cache"));
                    v.push(base.join(r"Microsoft\Teams\GPUCache"));
                }
                v.push(l.join(r"Microsoft\Teams\Application Cache\Cache"));
                v.push(l.join(r"Spotify\Storage"));
            }
            v
        }
        "inet-cache" => profiles.iter().map(|p| local(p).join(r"Microsoft\Windows\INetCache")).collect(),
        "dev-caches" => {
            let mut v = Vec::new();
            for p in &profiles {
                let l = local(p);
                v.push(l.join("npm-cache"));
                v.push(l.join(r"Yarn\Cache"));
                v.push(l.join(r"pip\Cache"));
            }
            v
        }
        "windows-logs" => {
            if is_win_volume {
                vec![
                    PathBuf::from(&windir).join("Logs"),
                    PathBuf::from(&windir).join("LiveKernelReports"),
                ]
            } else { vec![] }
        }
        "net-temp" => vec![PathBuf::from(&disk.target).join("@tmp"), PathBuf::from(&disk.target).join(".tmp")],
        "net-cache" => vec![PathBuf::from(&disk.target).join("@eaDir")],
        _ => vec![],
    }
}

/// Почему категории нечего сканировать на выбранных дисках (для подсказки в UI).
fn skip_note(cat_id: &str) -> String {
    match cat_id {
        "win-temp" | "updates" | "windows-logs" => "Системные каталоги Windows есть только на системном диске".into(),
        "dump-logs" => "Каталоги отчётов Windows есть только на системном диске и диске профиля".into(),
        "user-temp" | "browser-cache" | "thumbnails" | "store-cache" | "shader-cache" | "app-cache" | "inet-cache" | "dev-caches" => {
            "Профиль пользователя находится на другом диске".into()
        }
        _ => "Каталог недоступен или пуст".into(),
    }
}

pub struct ScanResult {
    pub files_found: i64,
    pub bytes: i64,
    pub samples: Vec<String>,
    pub available: bool,
    /// Фактически просканированные корни — для честной подписи пути в UI.
    pub paths: Vec<String>,
    /// Причина, почему сканировать нечего (нет на этом томе / нет доступа).
    pub note: Option<String>,
}

/// Скан категории по списку дисков: суммарный результат по всем выбранным томам.
#[allow(dead_code)] // используется в тестах
pub fn scan_category(cat_id: &str, disks: &[RealDisk]) -> ScanResult {
    scan_category_progress(cat_id, disks, None, "")
}

/// Скан категории с живым прогрессом: tick обновляет процент внутри текущего шага.
pub fn scan_category_progress(cat_id: &str, disks: &[RealDisk], job: Option<&str>, label: &str) -> ScanResult {
    if cat_id == "downloads" {
        return scan_downloads_progress(disks, job, label);
    }
    let mut r = ScanResult { files_found: 0, bytes: 0, samples: Vec::new(), available: false, paths: Vec::new(), note: None };
    let filter: fn(&Path) -> bool = if cat_id == "thumbnails" { thumb_files } else { all_files };
    let max_files = if cat_id == "thumbnails" { 100_000 } else { 500_000 };
    let mut proposed = 0usize;
    for d in disks {
        let roots = category_roots(cat_id, d);
        proposed += roots.len();
        let part = scan_roots(&roots, filter, max_files, job, label);
        r.files_found += part.files_found;
        r.bytes += part.bytes;
        r.available |= part.available;
        for s in part.samples {
            if r.samples.len() < 3 {
                r.samples.push(s);
            }
        }
        r.paths.extend(part.paths);
    }
    if !r.available {
        // корни на этом томе есть, но каталоги не читаются — обычно не хватает прав
        r.note = Some(if proposed > 0 { "Нет доступа — нужны права администратора".into() } else { skip_note(cat_id) });
    }
    r
}

/// Скан по корням: реальный обход каталогов (глубина ограничена, ошибки доступа пропускаются).
fn scan_roots(roots: &[PathBuf], filter: fn(&Path) -> bool, max_files: i64, job: Option<&str>, label: &str) -> ScanResult {
    let mut r = ScanResult { files_found: 0, bytes: 0, samples: Vec::new(), available: false, paths: Vec::new(), note: None };
    let mut entries = 0u64;
    for root in roots {
        // is_dir() проходит даже при запрете доступа — проверяем именно чтением каталога
        if fs::read_dir(root).is_err() {
            continue;
        }
        r.available = true;
        r.paths.push(root.to_string_lossy().to_string());
        for e in WalkDir::new(root).max_depth(6).into_iter().filter_map(|e| e.ok()) {
            entries += 1;
            if entries % 256 == 0 {
                if let Some(job) = job {
                    let x = entries as f64 / 4000.0;
                    let frac = 0.92 * x / (1.0 + x);
                    cleanup_progress_tick(job, r.files_found, r.bytes, label, frac);
                }
            }
            if !e.file_type().is_file() {
                continue;
            }
            let p = e.path();
            if !filter(p) {
                continue;
            }
            if let Ok(md) = fs::metadata(p) {
                r.files_found += 1;
                r.bytes += md.len() as i64;
                if r.samples.len() < 3 {
                    r.samples.push(p.to_string_lossy().to_string());
                }
                if r.files_found >= max_files {
                    return r;
                }
            }
        }
    }
    r
}

fn all_files(_p: &Path) -> bool {
    true
}

fn thumb_files(p: &Path) -> bool {
    let n = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    n.starts_with("thumbcache_") || n.starts_with("iconcache_")
}

/// Сколько файлов и байт лежит под каталогом сейчас (для расчёта освобождённого при очистке корзины).
fn count_under(root: &Path) -> (i64, i64) {
    let mut files = 0i64;
    let mut bytes = 0i64;
    for e in WalkDir::new(root).max_depth(4).into_iter().filter_map(|e| e.ok()) {
        if !e.file_type().is_file() {
            continue;
        }
        if let Ok(md) = fs::metadata(e.path()) {
            files += 1;
            bytes += md.len() as i64;
        }
    }
    (files, bytes)
}

/// Удаление со снятием атрибута «только чтение»: без этого Windows такие файлы не отдаёт.
fn remove_file_retry(p: &Path) -> std::io::Result<()> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(_) => {
            let mut perms = fs::symlink_metadata(p)?.permissions();
            perms.set_readonly(false);
            fs::set_permissions(p, perms)?;
            fs::remove_file(p)
        }
    }
}

/// Рекурсивно удалить содержимое каталога (файлы; пустые каталоги после).
/// Возвращает (удалено файлов, байт, не удалось, примеры имён удалённых файлов).
fn clean_root(root: &Path, filter: fn(&Path) -> bool) -> (i64, i64, i64, Vec<String>) {
    let mut files = 0i64;
    let mut bytes = 0i64;
    let mut failed = 0i64;
    let mut samples: Vec<String> = Vec::new();
    for e in WalkDir::new(root).max_depth(6).into_iter().filter_map(|e| e.ok()) {
        if !e.file_type().is_file() {
            continue;
        }
        let p = e.path();
        if !filter(p) {
            continue;
        }
        if let Ok(md) = fs::metadata(p) {
            if remove_file_retry(p).is_ok() {
                files += 1;
                bytes += md.len() as i64;
                if samples.len() < 10 {
                    let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                    if !name.is_empty() && !samples.contains(&name) {
                        samples.push(name);
                    }
                }
            } else {
                failed += 1;
            }
        }
    }
    (files, bytes, failed, samples)
}

/// Дописать примеры файлов в общий список (уникальные, максимум 10).
fn add_samples(dst: &mut Vec<String>, src: Vec<String>) {
    for s in src {
        if dst.len() >= 10 {
            break;
        }
        if !dst.contains(&s) {
            dst.push(s);
        }
    }
}

/// Реально свободные байты тома. Shell-очистка корзины может освободить больше,
/// чем видно перебору файлов (защищённые пары $I/$R, чужие SID, ACL) — поэтому
/// для корзины берём разницу свободного места, а не только сумму размеров файлов.
#[cfg(windows)]
fn volume_free_bytes(target: &str) -> Option<i64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let mut total: u64 = 0;
    let mut free: u64 = 0;
    if unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), None, Some(&mut total), Some(&mut free)) }.is_ok() && total > 0 {
        Some(free as i64)
    } else {
        None
    }
}

#[cfg(not(windows))]
fn volume_free_bytes(_target: &str) -> Option<i64> {
    None
}

/// Штатная очистка корзины средствами shell: обновляет состояние Проводника и
/// корректно обрабатывает пары $I/$R. Очистка корзины на пустом томе возвращает
/// ошибку — это норма. true = shell справился сам.
#[cfg(windows)]
fn purge_recycle_bin(drive_target: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND};
    let wide: Vec<u16> = drive_target.encode_utf16().chain(std::iter::once(0)).collect();
    let res = unsafe { SHEmptyRecycleBinW(None, PCWSTR(wide.as_ptr()), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
    match res {
        Ok(()) => true,
        // ERROR_FILE_NOT_FOUND — корзина на томе уже пуста, это норма
        Err(e) => (e.code().0 & 0xFFFF) == 2,
    }
}

#[cfg(not(windows))]
fn purge_recycle_bin(_drive_target: &str) -> bool {
    false
}

// ───────────────────────── Очистка: scan/run/quick ─────────────────────────

/// Итог очистки категории: суммарные счётчики + разбивка по дискам + примеры файлов.
pub struct CleanOutcome {
    pub files: i64,
    pub bytes: i64,
    pub failed: i64,
    /// (код диска, target, файлы, байты, не удалось) — только тома, где была работа
    pub per_disk: Vec<(String, String, i64, i64, i64)>,
    /// примеры имён удалённых файлов (до 10, уникальные)
    pub samples: Vec<String>,
}

/// Очистить категорию на выбранных дисках. Корзина чистится штатно
/// средствами shell по каждому тому.
pub fn clean_category(cat_id: &str, disks: &[RealDisk]) -> CleanOutcome {
    let mut files = 0i64;
    let mut bytes = 0i64;
    let mut failed = 0i64;
    let mut per_disk: Vec<(String, String, i64, i64, i64)> = Vec::new();
    let mut samples: Vec<String> = Vec::new();
    for d in disks {
        let (mut df, mut db, mut dfl) = (0i64, 0i64, 0i64);
        let roots = category_roots(cat_id, d);
        for root in &roots {
            match cat_id {
                "recycle-bin" => {
                    // до очистки считаем содержимое, затем shell-очистка, остаток — прямым удалением
                    let free_before = volume_free_bytes(&d.target);
                    let before = count_under(root);
                    let shell_ok = purge_recycle_bin(&d.target);
                    let after = count_under(root);
                    df += (before.0 - after.0).max(0);
                    db += (before.1 - after.1).max(0);
                    // если shell очистил то, что перебор не смог прочитать,
                    // берём реальную разницу свободного места на томе
                    if shell_ok {
                        if let (Some(b), Some(a)) = (free_before, volume_free_bytes(&d.target)) {
                            let real = (b - a).max(0);
                            if real > db {
                                db = real;
                            }
                        }
                    }
                    if after.0 > 0 {
                        let (f, b, fl, smp) = clean_root(root, all_files);
                        df += f;
                        db += b;
                        dfl += fl;
                        add_samples(&mut samples, smp);
                    }
                }
                "thumbnails" => {
                    let (f, b, fl, smp) = clean_root(root, thumb_files);
                    df += f;
                    db += b;
                    dfl += fl;
                    add_samples(&mut samples, smp);
                }
                "downloads" => {
                    // удаляем только файлы старше 30 дней — свежие загрузки не трогаем
                    let cutoff = downloads_cutoff();
                    for e in WalkDir::new(root).max_depth(6).into_iter().filter_map(|e| e.ok()) {
                        if !e.file_type().is_file() {
                            continue;
                        }
                        let Ok(md) = e.metadata() else { continue };
                        if mtime_ms(&md) > cutoff {
                            continue;
                        }
                        if remove_file_retry(e.path()).is_ok() {
                            df += 1;
                            db += md.len() as i64;
                            if samples.len() < 10 {
                                let name = e.file_name().to_string_lossy().to_string();
                                if !name.is_empty() && !samples.contains(&name) {
                                    samples.push(name);
                                }
                            }
                        } else {
                            dfl += 1;
                        }
                    }
                }
                _ => {
                    let (f, b, fl, smp) = clean_root(root, all_files);
                    df += f;
                    db += b;
                    dfl += fl;
                    add_samples(&mut samples, smp);
                }
            }
        }
        if df > 0 || dfl > 0 {
            per_disk.push((d.code.clone(), d.target.clone(), df, db, dfl));
        }
        files += df;
        bytes += db;
        failed += dfl;
    }
    CleanOutcome { files, bytes, failed, per_disk, samples }
}

/// Быстрая очистка (из трея): корзина (все тома) + Windows Temp + кэш браузеров + эскизы.
pub fn quick_cleanup(conn: &Conn, sys_disk: Option<&RealDisk>) -> (i64, Vec<(String, i64)>) {
    let mut tasks = Vec::new();
    let mut freed = 0i64;
    let all_local: Vec<RealDisk> = crate::disks::enumerate().into_iter().filter(|d| d.kind == "local").collect();
    for cat in ["recycle-bin", "win-temp", "browser-cache", "thumbnails"] {
        // корзина общая по всем томам, остальные категории — на диске Windows/профиля
        let targets: Vec<RealDisk> = if cat == "recycle-bin" {
            all_local.clone()
        } else if cat == "win-temp" {
            sys_disk.map(|d| vec![d.clone()]).unwrap_or_default()
        } else {
            // профили могут быть на другом томе — category_roots отфильтрует по диску
            all_local.clone()
        };
        let out = clean_category(cat, &targets);
        let (files, bytes, failed) = (out.files, out.bytes, out.failed);
        let label = category(cat).map(|c| c.label).unwrap_or(cat).to_string();
        if bytes > 0 || failed > 0 {
            let extra = if failed > 0 { format!(", не удалось удалить {failed} (заняты или нет доступа)") } else { String::new() };
            // разбивка по томам: «C: 480 МБ (3), D: 12 МБ (9)»
            let by_disk = out
                .per_disk
                .iter()
                .map(|(code, _t, f, b, _fl)| format!("{code}: {} ({f})", gb_label(*b)))
                .collect::<Vec<_>>()
                .join(", ");
            let where_ = if by_disk.is_empty() { String::new() } else { format!(" — {by_disk}") };
            log_event(
                conn,
                "cleanup",
                "success",
                &format!("Быстрая очистка — {}: удалено {files} файлов, освобождено {}{}{}", label, fmt_gb(bytes), extra, where_),
                None,
            );
        }
        freed += bytes;
        tasks.push((label, bytes));
    }
    let (sev, summary) = if freed == 0 {
        ("info", "Быстрая очистка (из трея): нечего очищать — уже чисто".to_string())
    } else {
        ("success", format!("Быстрая очистка (из трея): освобождено {}", fmt_gb(freed)))
    };
    log_event(conn, "cleanup", sev, &summary, None);
    (freed, tasks)
}

// ───────────────────────── Правила очистки ─────────────────────────

pub(crate) fn match_ext(name: &str, patterns: &str) -> bool {
    if patterns.trim() == "*" || patterns.trim().is_empty() {
        return true;
    }
    let lower = name.to_lowercase();
    patterns
        .split(',')
        .filter_map(|p| {
            // допускаются формы «*.zip», «.zip» и «zip» (UI архивации шлёт без звёздочки и точки)
            let e = p.trim().strip_prefix("*.").unwrap_or(p.trim());
            let e = e.strip_prefix('.').unwrap_or(e).trim();
            if e.is_empty() { None } else { Some(e.to_lowercase()) }
        })
        .any(|e| lower.ends_with(&format!(".{e}")))
}

/// Реальное выполнение правила: обход path, фильтр по типу/возрасту, удаление.
/// Безопасный набор мусора для правил: без корзины (её очищают только явным выбором).
pub const SAFE_JUNK: &[&str] = &["win-temp", "user-temp", "browser-cache", "thumbnails", "updates", "store-cache", "dump-logs", "downloads", "shader-cache", "app-cache", "inet-cache", "dev-caches", "windows-logs"];

/// Диски правила из сохранённого JSON-списка ("*" или пусто — все локальные).
pub fn rule_disks(disk_ids: &str) -> Vec<RealDisk> {
    let all = crate::disks::enumerate();
    let ids: Vec<String> = serde_json::from_str(disk_ids).unwrap_or_default();
    if ids.is_empty() || ids.iter().any(|i| i == "*") {
        return all.into_iter().filter(|d| d.kind == "local").collect();
    }
    all.into_iter().filter(|d| ids.iter().any(|i| *i == d.id || *i == d.code)).collect()
}

/// Очистить выбранные категории мусора. Локальные категории выполняются на
/// каждом выбранном локальном диске (системные каталоги и профиль сами
/// фильтруются по букве тома), сетевые — на каждом сетевом.
pub fn clean_junk(conn: &Conn, cats: &[String], disks: &[RealDisk]) -> (i64, i64, i64) {
    let locals: Vec<&RealDisk> = disks.iter().filter(|d| d.kind == "local").collect();
    let nets: Vec<&RealDisk> = disks.iter().filter(|d| d.kind == "network").collect();
    let mut freed = 0i64;
    let mut files = 0i64;
    let mut failed = 0i64;
    for cat in cats {
        let Some(def) = category(cat) else { continue };
        let targets: Vec<&RealDisk> = if def.network_only { nets.clone() } else { locals.clone() };
        for d in targets {
            let out = clean_category(cat, std::slice::from_ref(d));
            let (f, b, fl) = (out.files, out.bytes, out.failed);
            freed += b;
            files += f;
            failed += fl;
            if b > 0 || fl > 0 {
                let extra = if fl > 0 { format!(", не удалось удалить {fl} (заняты или нет доступа)") } else { String::new() };
                let sev = if b > 0 { "success" } else { "warning" };
                // примеры удалённых файлов — в подробности записи
                let details = if out.samples.is_empty() {
                    None
                } else {
                    Some(serde_json::to_string(&serde_json::json!({ "samples": out.samples })).unwrap_or_default())
                };
                log_event(
                    conn,
                    "cleanup",
                    sev,
                    &format!("{}: удалено {f} файлов, освобождено {}{} — {}", def.label, gb_label(b), extra, d.target),
                    details.as_deref(),
                );
            }
        }
    }
    (freed, files, failed)
}

/// Безопасная часть имени файла архива из названия правила.
fn archive_name_part(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let s = s.trim_matches('-');
    if s.is_empty() { "cleanup".to_string() } else { s.chars().take(48).collect() }
}

/// Путь элемента внутри ZIP — относительный от корня правила, через `/`.
fn archive_rel_entry(p: &Path, root: &Path) -> String {
    let rel = p.strip_prefix(root).unwrap_or(p);
    rel.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

struct InternalArchive {
    enabled: bool,
    path: String,
    format: String,
    level: i64,
    /// сколько последних архивов хранить (0 — не удалять старые)
    keep: i64,
}

/// Оставляет `keep` самых свежих архивов с префиксом имени правила, старые удаляет.
/// `want_dir=false` — архивы-файлы `.zip`, `true` — папки-копии (без сжатия).
fn prune_internal_archives(dir: &Path, prefix: &str, keep: i64, want_dir: bool) -> usize {
    if keep <= 0 {
        return 0;
    }
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with(prefix) {
                continue;
            }
            let is_dir = p.is_dir();
            if is_dir != want_dir {
                continue;
            }
            if !is_dir && !name.to_ascii_lowercase().ends_with(".zip") {
                continue;
            }
            let ts = fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            found.push((ts, p));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut removed = 0;
    for (_, p) in found.into_iter().skip(keep as usize) {
        let ok = if p.is_dir() { fs::remove_dir_all(&p).is_ok() } else { fs::remove_file(&p).is_ok() };
        if ok {
            removed += 1;
        }
    }
    removed
}

/// Встроенная архивация удаляемых файлов: копия в папку или ZIP (уровень 0 — без сжатия).
/// Возвращает путь созданного архива/папки или Err — тогда очистка должна быть отменена.
fn archive_internal_files(root: &Path, name: &str, cfg: &InternalArchive, items: &[(PathBuf, String, u64)]) -> Result<Option<String>, String> {
    if items.is_empty() {
        return Ok(None);
    }
    let raw_path = cfg.path.trim();
    if raw_path.is_empty() {
        return Err("не указана папка архива".to_string());
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let base_name = archive_name_part(name);
    if cfg.format == "copy" {
        let dest_parent = PathBuf::from(raw_path);
        fs::create_dir_all(&dest_parent).map_err(|e| format!("не удалось создать папку {}: {e}", dest_parent.display()))?;
        // копия каждого запуска — в отдельной папке-архиве, чтобы работало хранение N архивов
        let mut dest_root = dest_parent.join(format!("{base_name}-{stamp}"));
        let mut n = 2;
        while dest_root.exists() {
            dest_root = dest_parent.join(format!("{base_name}-{stamp}-{n}"));
            n += 1;
        }
        fs::create_dir_all(&dest_root).map_err(|e| format!("не удалось создать папку {}: {e}", dest_root.display()))?;
        for (p, _fname, _len) in items {
            let rel = p
                .strip_prefix(root)
                .map(|r| r.to_path_buf())
                .unwrap_or_else(|_| PathBuf::from(p.file_name().unwrap_or_default()));
            let dest = dest_root.join(&rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("не удалось создать папку {}: {e}", parent.display()))?;
            }
            fs::copy(p, &dest).map_err(|e| format!("не удалось скопировать {} в {}: {e}", p.display(), dest.display()))?;
        }
        prune_internal_archives(&dest_parent, &base_name, cfg.keep, true);
        return Ok(Some(dest_root.to_string_lossy().to_string()));
    }

    // ZIP: путь может быть как папкой (тогда имя архива создаётся само), так и файлом *.zip
    let path_obj = PathBuf::from(raw_path);
    let is_file = raw_path.to_ascii_lowercase().ends_with(".zip");
    let target = if is_file {
        path_obj.clone()
    } else {
        fs::create_dir_all(&path_obj).map_err(|e| format!("не удалось создать папку {}: {e}", path_obj.display()))?;
        let mut candidate = path_obj.join(format!("{base_name}-{stamp}.zip"));
        let mut n = 2;
        while candidate.exists() {
            candidate = path_obj.join(format!("{base_name}-{stamp}-{n}.zip"));
            n += 1;
        }
        candidate
    };
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("не удалось создать папку {}: {e}", parent.display()))?;
        }
    }
    let tmp = target.with_extension(format!("zip.tmp-{}", now_ms()));
    let file = File::create(&tmp).map_err(|e| format!("не удалось создать архив {}: {e}", tmp.display()))?;
    let method = if cfg.level <= 0 { CompressionMethod::Stored } else { CompressionMethod::Deflated };
    let mut opt = ZipWriteOptions::default().compression_method(method);
    if cfg.level > 0 {
        opt = opt.compression_level(Some(cfg.level as i32));
    }
    let write_res = (|| -> Result<(), String> {
        let mut zw = ZipWriter::new(file);
        for (p, _fname, _len) in items {
            let entry = archive_rel_entry(p, root);
            if entry.is_empty() {
                continue;
            }
            zw.start_file(entry.as_str(), opt).map_err(|e| format!("не удалось начать файл {entry} в архиве: {e}"))?;
            let mut f = File::open(p).map_err(|e| format!("не удалось открыть {}: {e}", p.display()))?;
            io::copy(&mut f, &mut zw).map_err(|e| format!("не удалось записать {entry} в архив: {e}"))?;
        }
        zw.finish().map(|_| ()).map_err(|e| format!("не удалось завершить архив: {e}"))
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if target.exists() {
        let _ = fs::remove_file(&target);
    }
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("не удалось сохранить архив {}: {e}", target.display())
    })?;
    // если путь — папка, подчищаем старые архивы этого правила (если путь — конкретный *.zip, не трогаем чужое)
    if !is_file {
        prune_internal_archives(&path_obj, &base_name, cfg.keep, false);
    }
    Ok(Some(target.to_string_lossy().to_string()))
}

pub fn run_cleanup_rule(conn: &Conn, rule_id: &str, reason: &str) -> Option<(i64, i64)> {
    // правило может требовать АРХИВАЦИЮ перед очисткой (archiveRuleId → ArchiveRule):
    // сначала переносим файлы по архив-правилу, затем выполняем саму очистку
    let archive_id: Option<String> = conn
        .query_row("SELECT archiveRuleId FROM CleanupRule WHERE id=?1", [rule_id], |r| r.get::<_, String>(0))
        .ok()
        .filter(|s: &String| !s.is_empty());
    if let Some(archive_id) = archive_id {
        let exists: bool = conn
            .query_row("SELECT COUNT(*) FROM ArchiveRule WHERE id=?1", [&archive_id], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)
            .unwrap_or(false);
        if exists {
            let ok = crate::ops::archive_run(conn, &archive_id).is_some();
            crate::db::log_event(
                conn,
                "archive",
                if ok { "success" } else { "warning" },
                &format!("Архивация перед очисткой (правило {rule_id}, {reason}): {}", if ok { "выполнена" } else { "не выполнена" }),
                None,
            );
        } else {
            crate::db::log_event(conn, "cleanup", "warning", &format!("Архив-правило {archive_id} не найдено — очистка выполнена без архивации"), None);
        }
    }
    // виды правил, не связанные с одной папкой: мусор и отчёт о дубликатах
    let special: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT name, kind, diskIds, junkCategories FROM CleanupRule WHERE id=?1",
            [rule_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok();
    if let Some((name, kind, disk_ids, junk)) = special {
        if kind != "files" {
            let disks = rule_disks(&disk_ids);
            let outcome = if kind == "junk" {
                let mut cats: Vec<String> = serde_json::from_str(&junk).unwrap_or_default();
                if cats.is_empty() {
                    cats = SAFE_JUNK.iter().map(|s| s.to_string()).collect();
                }
                let (freed, files, failed) = clean_junk(conn, &cats, &disks);
                let extra = if failed > 0 { format!(", не удалось удалить {failed}") } else { String::new() };
                let (msg, sev) = if freed == 0 && files == 0 {
                    (format!("Правило «{name}» ({reason}): мусор не найден — уже чисто"), "info")
                } else {
                    (format!("Правило «{name}» ({reason}): мусор очищен — {} ({} файлов{})", gb_label(freed), files, extra), "success")
                };
                log_event(conn, "cleanup", sev, &msg, None);
                (freed, files)
            } else {
                let roots: Vec<PathBuf> = disks.iter().map(|d| PathBuf::from(&d.target)).collect();
                let (_, groups) = scan_duplicates_many(&roots, 10);
                let wasted: i64 = groups.iter().map(|g| g.wasted).sum();
                let msg = format!("Правило «{name}» ({reason}): найдено {} групп дубликатов, можно освободить {}", groups.len(), gb_label(wasted));
                log_event(conn, "duplicates", "info", &msg, None);
                (0, 0)
            };
            let _ = conn.execute(
                "UPDATE CleanupRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
                params![now_ms(), format!("выполнено ({reason})"), rule_id],
            );
            return Some(outcome);
        }
    }

    let rule: (String, String, String, Option<i64>, bool, bool) = conn
        .query_row(
            "SELECT name, path, fileTypes, olderThanDays, includeSubfolders, deleteEmptyFolders FROM CleanupRule WHERE id=?1",
            [rule_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .ok()?;
    let (name, path, file_types, older_days, include_sub, del_empty) = rule;

    let resolved = crate::disks::resolve_net_path(&path);
    let root = PathBuf::from(&resolved);
    if !root.is_dir() {
        let msg = format!("Правило «{name}»: каталог {path} недоступен");
        log_event(conn, "cleanup", "error", &msg, None);
        let _ = conn.execute(
            "UPDATE CleanupRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
            params![now_ms(), msg, rule_id],
        );
        return Some((0, 0));
    }

    let depth = if include_sub { 32 } else { 1 };
    let cutoff = older_days.map(|d| now_ms() - d * 86_400_000);
    let (archive_enabled, archive_path, archive_format, archive_level, archive_keep): (bool, String, String, i64, i64) = conn
        .query_row(
            "SELECT archiveEnabled, archivePath, archiveFormat, archiveLevel, archiveKeep FROM CleanupRule WHERE id=?1",
            [rule_id],
            |r| {
                Ok((
                    r.get::<_, Option<bool>>(0)?.unwrap_or(false),
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(2)?.unwrap_or_else(|| "zip".into()),
                    r.get::<_, Option<i64>>(3)?.unwrap_or(6),
                    r.get::<_, Option<i64>>(4)?.unwrap_or(5),
                ))
            },
        )
        .unwrap_or((false, String::new(), "zip".to_string(), 6, 5));
    let internal_archive = InternalArchive {
        enabled: archive_enabled,
        path: archive_path,
        format: if archive_format == "copy" { "copy".to_string() } else { "zip".to_string() },
        level: archive_level.clamp(0, 9),
        keep: archive_keep.max(0),
    };
    let cancel_with = |err: &str| -> Option<(i64, i64)> {
        let msg = format!("Правило «{name}» ({reason}): архивация не выполнена — {err}. Очистка отменена, файлы не удалены");
        log_event(conn, "cleanup", "error", &msg, None);
        let _ = conn.execute(
            "UPDATE CleanupRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
            params![now_ms(), msg, rule_id],
        );
        Some((0, 0))
    };
    if internal_archive.enabled && internal_archive.path.trim().is_empty() {
        return cancel_with("не указана папка для архивации");
    }

    // собираем кандидатов до архивации (чтобы архив не попал под удаление при вложенной папке)
    let mut candidates: Vec<(PathBuf, String, u64)> = Vec::new();
    for e in WalkDir::new(&root)
        .max_depth(depth)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !e.file_type().is_file() {
            continue;
        }
        let p = e.path();
        let fname = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        if !match_ext(&fname, &file_types) {
            continue;
        }
        if let Ok(md) = fs::metadata(p) {
            if let Some(c) = cutoff {
                if mtime_ms(&md) > c {
                    continue;
                }
            }
            candidates.push((p.to_path_buf(), fname, md.len()));
        }
    }

    let mut archived_note = String::new();
    if internal_archive.enabled && !candidates.is_empty() {
        match archive_internal_files(&root, &name, &internal_archive, &candidates) {
            Ok(Some(dest)) => {
                archived_note = format!(", архивировано файлов: {} → {dest}", candidates.len());
                log_event(
                    conn,
                    "archive",
                    "success",
                    &format!("Правило «{name}» ({reason}): перед очисткой архивировано {} файлов → {dest}", candidates.len()),
                    None,
                );
            }
            Ok(None) => {}
            Err(e) => return cancel_with(&e),
        }
    }

    let mut freed = 0i64;
    let mut files = 0i64;
    let mut deleted: Vec<(String, i64)> = Vec::new();
    let mut deleted_truncated = false;
    for (p, fname, len) in &candidates {
        if fs::remove_file(p).is_ok() {
            freed += *len as i64;
            files += 1;
            if deleted.len() < 200 {
                deleted.push((fname.clone(), *len as i64));
            } else {
                deleted_truncated = true;
            }
        }
    }

    if del_empty {
        // собрать опустевшие подкаталоги (снизу вверх)
        let mut dirs: Vec<PathBuf> = WalkDir::new(&root)
            .max_depth(depth)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_dir() && e.path() != root)
            .map(|e| e.path().to_path_buf())
            .collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for d in dirs {
            if fs::read_dir(&d).map(|mut it| it.next().is_none()).unwrap_or(false) {
                let _ = fs::remove_dir(&d);
            }
        }
    }

    let msg = if files == 0 {
        format!("Правило «{name}» ({reason}): нечего удалять — папка уже чиста{archived_note}")
    } else {
        format!("Правило «{name}» ({reason}): удалено {files} файлов, освобождено {}{archived_note}", fmt_gb(freed))
    };
    // Детали: полный список удалённых файлов с размерами (до 200 шт.) — журнал рисует
    // по нему таблицу «Имя файла / Размер» со строкой «Итого». samples оставлен для
    // совместимости со старыми записями журнала.
    let mut details = serde_json::json!({ "freedBytes": freed, "files": files });
    if !deleted.is_empty() {
        details["deletedFiles"] = serde_json::json!(
            deleted.iter().map(|(n, s)| serde_json::json!({ "name": n, "size": s })).collect::<Vec<_>>()
        );
        if deleted_truncated {
            details["deletedTruncated"] = serde_json::json!(true);
        }
    }
    let details = serde_json::to_string(&details).unwrap_or_default();
    log_event(conn, "cleanup", if files == 0 { "info" } else { "success" }, &msg, Some(&details));
    let _ = conn.execute(
        "UPDATE CleanupRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
        params![now_ms(), msg, rule_id],
    );
    Some((freed, files))
}
/// Старые загрузки: файлы в Downloads, к которым не обращались 30+ дней.
fn downloads_cutoff() -> i64 {
    now_ms() - 30 * 86_400_000
}

fn scan_downloads_progress(disks: &[RealDisk], job: Option<&str>, label: &str) -> ScanResult {
    let mut r = ScanResult { files_found: 0, bytes: 0, samples: Vec::new(), available: false, paths: Vec::new(), note: None };
    let cutoff = downloads_cutoff();
    let mut entries = 0u64;
    for d in disks {
        let roots = category_roots("downloads", d);
        for root in roots {
            if fs::read_dir(&root).is_err() {
                continue;
            }
            r.available = true;
            r.paths.push(root.to_string_lossy().to_string());
            for e in WalkDir::new(&root).max_depth(6).into_iter().filter_map(|e| e.ok()) {
                entries += 1;
                if entries % 256 == 0 {
                    if let Some(job) = job {
                        let x = entries as f64 / 4000.0;
                        let frac = 0.92 * x / (1.0 + x);
                        cleanup_progress_tick(job, r.files_found, r.bytes, label, frac);
                    }
                }
                if !e.file_type().is_file() {
                    continue;
                }
                let Ok(md) = e.metadata() else { continue };
                let mtime = mtime_ms(&md);
                if mtime > cutoff {
                    continue; // свежие загрузки не мусор
                }
                r.files_found += 1;
                r.bytes += md.len() as i64;
                if r.samples.len() < 3 {
                    r.samples.push(e.path().to_string_lossy().to_string());
                }
            }
        }
    }
    if !r.available {
        r.note = Some("Папка загрузок находится на другом диске".into());
    }
    r
}
// ───────────── Умный поиск мусора НА ДИСКАХ (крупное / старое / известное) ─────────────

#[derive(Clone, serde::Serialize)]
pub struct JunkFile {
    pub p: String,
    pub s: i64,
    pub m: i64,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")] // фронт ждёт diskId/bigBytes/oldBytes/knownBytes
pub struct DiskJunk {
    pub disk_id: String,
    pub code: String,
    pub target: String,
    /// крупные файлы (>= 100 МБ)
    pub big: Vec<JunkFile>,
    pub big_bytes: i64,
    /// старые файлы (180+ дней без изменений, >= 10 МБ)
    pub old: Vec<JunkFile>,
    pub old_bytes: i64,
    /// известный мусор по шаблонам (tmp/temp/dmp/old, Thumbs.db, cache/tmp-папки и логи 30+ дней)
    pub known: Vec<JunkFile>,
    pub known_bytes: i64,
    pub scanned_at: i64,
    pub duration_ms: i64,
}

/// Папки, которые никогда не считаются мусорными: система и игры с зависимостями.
/// Сравнение по имени сегмента пути, без учёта регистра.
fn protected_segment(n: &str) -> bool {
    let l = n.to_lowercase();
    // скрытые каталоги в профиле (.lmstudio, .zcode, .cargo, .rustup, .gradle, …) —
    // это данные инструментов и моделей, а не мусор
    if l.starts_with('.') {
        return true;
    }
    matches!(
        l.as_str(),
        "windows"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "games"
            | "steam"
            | "steamlibrary"
            | "steamapps"
            | "epic games"
            | "gog games"
            | "battle.net"
            | "xboxgames"
            | "riot games"
            | "rockstar games"
            | "appdata"
            | "programmes"
            | "tools"
            | "sdk"
            | "vulkansdk"
            | "cuda"
            | "nvidia"
            | "amd"
            | "intel"
            | "imstudio"
            | "ghidra"
            | "models"
            | "node_modules"
            | "venv"
            | "site-packages"
            | "blender"
            | "unity"
            | "unrealengine"
            | "winsxs"
            | "windowsapps"
            | "driver"
            | "drivers"
            | "$recycle.bin"
            | "system volume information"
    )
}

/// Файлы, которые сами по себе не мусор даже если крупные и старые:
/// компоненты ПО, библиотеки, символы, модели ИИ и памяти дампов.
fn tool_file(name: &str) -> bool {
    let l = name.to_lowercase();
    [".dll", ".pdb", ".lib", ".a", ".so", ".dylib", ".sys", ".exe", ".msi", ".gguf", ".safetensors", ".onnx", ".pt", ".pth", ".ckpt", ".bin"].iter().any(|e| l.ends_with(e))
}

const OLD_FILE_AGE_DAYS: i64 = 180; // старые файлы: без изменений 180+ дней
const OLD_FILE_MIN: i64 = 10 * MB; // и не меньше 10 МБ
const BIG_FILE_MIN: i64 = 100 * MB; // крупные: от 100 МБ
const KNOWN_AGE_DAYS: i64 = 30; // кэш-папки и логи: мусор после 30 дней
const JUNK_BUCKET_CAP: usize = 400; // максимум записей в списке (сумма считается по всем)

/// Проверить, лежит ли путь под защищённой папкой (система/игры — файлы не трогаем).
fn in_protected(path: &str) -> bool {
    path.split('\\').any(|seg| protected_segment(&seg.to_lowercase()))
}

/// Умный поиск мусора на томе: три корзины (крупное/старое/известное).
/// Игры, система и Program Files исключаются целиком — большие файлы игр не мусор.
pub fn scan_disk_junk(disk: &RealDisk, job: Option<&str>) -> DiskJunk {
    let t0 = std::time::Instant::now();
    let root = PathBuf::from(&disk.target);
    let now = now_ms();
    let mut walked = 0i64;
    let mut seen_bytes = 0i64;
    let mut big: Vec<JunkFile> = Vec::new();
    let mut old: Vec<JunkFile> = Vec::new();
    let mut known: Vec<JunkFile> = Vec::new();
    let (mut big_bytes, mut old_bytes, mut known_bytes) = (0i64, 0i64, 0i64);
    let skip = |e: &walkdir::DirEntry| -> bool {
        if e.file_type().is_dir() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            protected_segment(&n)
        } else {
            false
        }
    };
    for e in WalkDir::new(&root)
        .into_iter()
        .filter_entry(|e| !skip(e))
        .filter_map(|e| e.ok())
    {
        if !e.file_type().is_file() {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let sz = md.len() as i64;
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let path = e.path().to_string_lossy().to_string();
        let name = e.file_name().to_string_lossy().to_lowercase();
        let tool = tool_file(&name);
        let age_days = (now - mtime) / 86_400_000;
        // живой прогресс: счётчики обхода обновляются в реестре каждые 256 файлов
        walked += 1;
        seen_bytes += sz;
        if let Some(job) = job {
            if walked % 256 == 0 {
                let total_b = disk.total_bytes.max(1) as f64;
                let x = walked as f64 / 15_000.0 + seen_bytes as f64 / (total_b * 0.35).max(1.0);
                let frac = 0.9 * x / (1.0 + x);
                cleanup_progress_tick(job, walked, seen_bytes, &disk.code, frac);
            }
        }
        if !tool && sz >= BIG_FILE_MIN {
            big_bytes += sz;
            if big.len() < JUNK_BUCKET_CAP {
                big.push(JunkFile { p: path.clone(), s: sz, m: mtime });
            }
        }
        if !tool && sz >= OLD_FILE_MIN && age_days >= OLD_FILE_AGE_DAYS {
            old_bytes += sz;
            if old.len() < JUNK_BUCKET_CAP {
                old.push(JunkFile { p: path.clone(), s: sz, m: mtime });
            }
        }
        let junk_ext = name.ends_with(".tmp") || name.ends_with(".temp") || name.ends_with(".dmp") || name.ends_with(".old") || name == "thumbs.db";
        let in_cache_dir = e.path().components().any(|c| {
            let s = c.as_os_str().to_string_lossy().to_lowercase();
            s == "cache" || s == "cache2" || s == "temp" || s == "tmp"
        });
        let aged = age_days >= KNOWN_AGE_DAYS;
        if !tool && (junk_ext || (in_cache_dir && aged) || (name.ends_with(".log") && aged)) && !in_protected(&path) {
            known_bytes += sz;
            if known.len() < JUNK_BUCKET_CAP {
                known.push(JunkFile { p: path.clone(), s: sz, m: mtime });
            }
        }
    }
    big.sort_by(|a, b| b.s.cmp(&a.s));
    old.sort_by(|a, b| b.s.cmp(&a.s));
    known.sort_by(|a, b| b.s.cmp(&a.s));
    DiskJunk {
        disk_id: disk.id.clone(),
        code: disk.code.clone(),
        target: disk.target.clone(),
        big,
        big_bytes,
        old,
        old_bytes,
        known,
        known_bytes,
        scanned_at: now,
        duration_ms: t0.elapsed().as_millis() as i64,
    }
}

// ───────────── Прогресс проверки/очистки (опрос GET /api/cleanup/progress) ─────────────

/// Живой прогресс фоновой проверки/очистки: процент = done/total,
/// files/bytes — накопленные счётчики, label — что обрабатывается сейчас.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupProgress {
    /// готовые шаги (диски/категории) из total
    pub step: i64,
    pub total: i64,
    /// общий процент выполнения 0..100 с учётом дробной части текущего шага
    pub percent: f64,
    pub files: i64,
    pub bytes: i64,
    pub label: String,
    pub updated_at: i64,
}

static CLEANUP_PROGRESS: Mutex<Option<std::collections::HashMap<String, CleanupProgress>>> = Mutex::new(None);

/// Отметить шаг (диск/категория готов) и передать накопленные счётчики.
/// Записи старше 10 минут чистятся автоматически.
pub fn cleanup_progress_set(job: &str, step: i64, total: i64, files: i64, bytes: i64, label: &str) {
    let now = now_ms();
    let mut m = CLEANUP_PROGRESS.lock().unwrap_or_else(|p| p.into_inner());
    let map = m.get_or_insert_with(std::collections::HashMap::new);
    map.retain(|_, v| now.saturating_sub(v.updated_at) < 600_000);
    let percent = if total > 0 { (step as f64 / total as f64 * 100.0).clamp(0.0, 100.0) } else { 0.0 };
    map.insert(job.to_string(), CleanupProgress { step, total, percent, files, bytes, label: label.to_string(), updated_at: now });
}

/// Обновить счётчики и дробную часть текущего шага (0..1) — процент растёт
/// монотонно внутри долгого обхода тома/категории и никогда не откатывается назад.
pub fn cleanup_progress_tick(job: &str, files: i64, bytes: i64, label: &str, frac: f64) {
    let now = now_ms();
    let mut m = CLEANUP_PROGRESS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(map) = m.as_mut() {
        if let Some(v) = map.get_mut(job) {
            if v.total > 0 {
                let sub = frac.clamp(0.0, 0.99);
                let p = ((v.step as f64 + sub) / v.total as f64 * 100.0).clamp(0.0, 100.0);
                v.percent = v.percent.max(p);
            }
            v.files = files;
            v.bytes = bytes;
            v.label = label.to_string();
            v.updated_at = now;
        }
    }
}

/// Текущий прогресс по id задачи; None — задача не найдена или устарела.
pub fn cleanup_progress_get(job: &str) -> Option<CleanupProgress> {
    CLEANUP_PROGRESS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|m| m.get(job))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;
    use rusqlite::Connection;
    use std::io::Write;

    const DAY_MS: i64 = 86_400_000;
    const MB1: i64 = 1_048_576;

    /// Написать файл заданного размера (кратно МБ)
    fn write_bytes(p: &Path, bytes: usize) {
        let mut f = fs::File::create(p).unwrap();
        let mut w = std::io::BufWriter::new(f);
        let buf = vec![0u8; 1024 * 1024];
        for _ in 0..(bytes + MB1 as usize - 1) / MB1 as usize {
            w.write_all(&buf).unwrap();
        }
        w.flush().unwrap();
    }

    fn cleanup_schema(conn: &Connection) {
        conn.execute_batch(
            "CREATE TABLE CleanupRule (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, diskId TEXT, path TEXT NOT NULL,
                fileTypes TEXT NOT NULL DEFAULT '*', olderThanDays INTEGER, triggerType TEXT NOT NULL DEFAULT 'schedule',
                intervalHours INTEGER, usagePercent INTEGER, freeSpaceMb INTEGER,
                includeSubfolders INTEGER NOT NULL DEFAULT 1, deleteEmptyFolders INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 1, lastRunAt INTEGER, lastRunResult TEXT, createdAt INTEGER NOT NULL,
                scheduleDays TEXT NOT NULL DEFAULT '[]', scheduleTime TEXT,
                kind TEXT NOT NULL DEFAULT 'files', diskIds TEXT NOT NULL DEFAULT '[]', junkCategories TEXT NOT NULL DEFAULT '[]'
            );
            CREATE TABLE EventLog (id TEXT PRIMARY KEY, category TEXT NOT NULL, severity TEXT NOT NULL, message TEXT NOT NULL, details TEXT, createdAt INTEGER NOT NULL);
            CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .unwrap();
    }

    // ───────────── category_roots ─────────────

    #[test]
    fn category_roots_network_deterministic() {
        let disk = testkit::fake_disk("d1", "D:", r"D:\", "network");
        assert_eq!(category_roots("recycle-bin", &disk), vec![PathBuf::from(r"D:\$Recycle.Bin")]);
        assert_eq!(
            category_roots("net-temp", &disk),
            vec![PathBuf::from(r"D:\@tmp"), PathBuf::from(r"D:\.tmp")]
        );
        assert_eq!(category_roots("net-cache", &disk), vec![PathBuf::from(r"D:\@eaDir")]);
        assert!(category_roots("no-such-category", &disk).is_empty());
    }

    #[test]
    fn category_roots_windows_gated() {
        // системные категории существуют только на томе с Windows
        let win = testkit::tmp_dir("win-gate");
        let windir = win.join("Windows");
        std::fs::create_dir_all(&windir).unwrap();
        let win_letter = windir.to_string_lossy().chars().next().unwrap().to_ascii_uppercase().to_string();
        let other = if win_letter == "C" { "D" } else { "C" };
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        testkit::with_env("WINDIR", &windir.to_string_lossy(), || {
            let on_win = testkit::fake_disk("w", &win_letter, &format!("{win_letter}:\\"), "local");
            let off_win = testkit::fake_disk("o", other, &format!("{other}:\\"), "local");
            // win-temp
            assert_eq!(category_roots("win-temp", &on_win), vec![windir.join("Temp")]);
            assert!(category_roots("win-temp", &off_win).is_empty());
            // updates
            assert_eq!(
                category_roots("updates", &on_win),
                vec![windir.join(r"SoftwareDistribution\Download"), windir.join(r"WinSxS\Temp")]
            );
            assert!(category_roots("updates", &off_win).is_empty());
            // dump-logs: Minidump только на томе Windows
            let dl = category_roots("dump-logs", &on_win);
            assert!(dl.contains(&windir.join("Minidump")));
            let dl2 = category_roots("dump-logs", &off_win);
            assert!(!dl2.iter().any(|p| p.starts_with(&windir)));
        });
        let _ = std::fs::remove_dir_all(&win);
    }

    #[test]
    fn category_roots_profile_based_structural() {
        // профильные категории строятся по профилям этого тома — структура, а не состав
        let disk = testkit::fake_disk("p", "C:", r"C:\", "local");
        let profiles = crate::ops::profiles::list();
        let on_c = profiles.iter().filter(|p| p.drive == "C").count();
        let ut = category_roots("user-temp", &disk);
        assert_eq!(ut.len(), on_c);
        for p in &ut {
            assert!(p.to_string_lossy().ends_with(r"AppData\Local\Temp"));
        }
        let dl = category_roots("downloads", &disk);
        assert_eq!(dl.len(), on_c);
        for p in &dl {
            assert!(p.to_string_lossy().ends_with("Downloads"));
        }
        let th = category_roots("thumbnails", &disk);
        assert_eq!(th.len(), on_c);
        // browser-cache: минимум 3 каталога на профиль (Chrome Cache/Code Cache + Edge Cache)
        let bc = category_roots("browser-cache", &disk);
        assert!(bc.len() >= 3 * on_c);
        // store-cache: корни только внутри Packages
        let sc = category_roots("store-cache", &disk);
        assert!(sc.iter().all(|p| p.to_string_lossy().contains("Packages")));
    }

    // ───────────── skip_note ─────────────

    #[test]
    fn skip_note_mapping() {
        assert_eq!(skip_note("win-temp"), "Системные каталоги Windows есть только на системном диске");
        assert_eq!(skip_note("updates"), "Системные каталоги Windows есть только на системном диске");
        assert_eq!(skip_note("dump-logs"), "Каталоги отчётов Windows есть только на системном диске и диске профиля");
        assert_eq!(skip_note("user-temp"), "Профиль пользователя находится на другом диске");
        assert_eq!(skip_note("browser-cache"), "Профиль пользователя находится на другом диске");
        assert_eq!(skip_note("thumbnails"), "Профиль пользователя находится на другом диске");
        assert_eq!(skip_note("store-cache"), "Профиль пользователя находится на другом диске");
        assert_eq!(skip_note("recycle-bin"), "Каталог недоступен или пуст");
        assert_eq!(skip_note("whatever"), "Каталог недоступен или пуст");
    }

    // ───────────── scan_category / clean_category (безопасные категории) ─────────────

    #[test]
    fn scan_and_clean_category_net_temp() {
        // сетевые категории на временном каталоге — безопасно для реальной системы
        let tree = testkit::tmp_dir("clean-net-temp");
        std::fs::create_dir_all(tree.join("@tmp")).unwrap();
        std::fs::create_dir_all(tree.join(".tmp")).unwrap();
        std::fs::write(tree.join("@tmp").join("a.tmp"), vec![1u8; 10]).unwrap();
        std::fs::write(tree.join(".tmp").join("b.log"), vec![2u8; 7]).unwrap();
        let disk = testkit::fake_disk("n1", "N:", &tree.to_string_lossy(), "network");

        let r = scan_category("net-temp", &[disk.clone()]);
        assert!(r.available);
        assert_eq!(r.files_found, 2);
        assert_eq!(r.bytes, 17);
        assert_eq!(r.paths.len(), 2);
        assert!(r.note.is_none());
        assert!(r.samples.len() <= 3);

        let out = clean_category("net-temp", &[disk.clone()]);
        assert_eq!(out.files, 2);
        assert_eq!(out.bytes, 17);
        assert_eq!(out.failed, 0);
        assert!(!tree.join("@tmp").join("a.tmp").exists());
        assert!(!tree.join(".tmp").join("b.log").exists());
        assert_eq!(out.per_disk.len(), 1);
        assert_eq!(out.per_disk[0].0, "N:");
        assert_eq!(out.per_disk[0].1, tree.to_string_lossy().to_string());

        // повторный скан: каталоги остались, файлов нет
        let r2 = scan_category("net-temp", &[disk]);
        assert!(r2.available);
        assert_eq!(r2.files_found, 0);
        assert!(r2.note.is_none());
    }

    #[test]
    fn scan_category_recycle_bin_readonly() {
        // только скан (штатная shell-очистка корзины трогала бы реальную корзину)
        let tree = testkit::tmp_dir("clean-recycle");
        let bin = tree.join("$Recycle.Bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("r.dat"), vec![3u8; 10]).unwrap();
        let disk = testkit::fake_disk("r1", "R:", &tree.to_string_lossy(), "local");
        let r = scan_category("recycle-bin", &[disk]);
        assert!(r.available);
        assert_eq!(r.files_found, 1);
        assert_eq!(r.bytes, 10);
        assert!(r.note.is_none());
    }

    #[test]
    fn scan_category_unknown_gives_note() {
        let disk = testkit::fake_disk("u", "U:", r"U:\", "local");
        let r = scan_category("no-such-category", &[disk]);
        assert!(!r.available);
        assert_eq!(r.note.as_deref(), Some("Каталог недоступен или пуст"));
    }

    #[test]
    fn scan_category_downloads_no_panic() {
        // профильная категория: скан только читает, реальные загрузки не трогаются
        let disk = testkit::fake_disk("dl", "C:", r"C:\", "local");
        let r = scan_category("downloads", &[disk]);
        if !r.available {
            assert_eq!(r.note.as_deref(), Some("Папка загрузок находится на другом диске"));
        }
    }

    // ───────────── scan_disk_junk (умный поиск) ─────────────

    #[test]
    fn scan_disk_junk_smart_buckets() {
        let tree = testkit::tmp_dir("junk-smart");
        // крупный файл: >= 100 МБ, не инструментальный
        write_bytes(&tree.join("big.dat"), 100 * MB1 as usize);
        // старый файл: >= 10 МБ и без изменений 180+ дней
        write_bytes(&tree.join("old.dat"), 10 * MB1 as usize);
        testkit::set_mtime(&tree.join("old.dat"), crate::db::now_ms() - 200 * DAY_MS);
        // инструментальный файл (.dll) исключается даже если крупный
        write_bytes(&tree.join("game.dll"), 100 * MB1 as usize);
        // мусор по расширению — но дерево под AppData (защищённый сегмент) → корзина known пуста
        std::fs::write(tree.join("fresh.tmp"), vec![4u8; 5]).unwrap();
        std::fs::write(tree.join("Thumbs.db"), vec![5u8; 5]).unwrap();

        let disk = testkit::fake_disk("j1", "J:", &tree.to_string_lossy(), "local");
        let j = scan_disk_junk(&disk, None);
        assert_eq!(j.disk_id, "j1");
        assert_eq!(j.target, tree.to_string_lossy().to_string());
        // крупные
        assert_eq!(j.big.len(), 1);
        assert_eq!(j.big[0].p, tree.join("big.dat").to_string_lossy().to_string());
        assert_eq!(j.big_bytes, 100 * MB1);
        // старые
        assert_eq!(j.old.len(), 1);
        assert_eq!(j.old[0].p, tree.join("old.dat").to_string_lossy().to_string());
        assert_eq!(j.old_bytes, 10 * MB1);
        // инструментальный файл не попал ни в одну корзину
        assert!(!j.big.iter().any(|f| f.p.ends_with("game.dll")));
        assert!(!j.old.iter().any(|f| f.p.ends_with("game.dll")));
        assert!(!j.known.iter().any(|f| f.p.ends_with("game.dll")));
        // инвариант: в known не бывает защищённых путей
        assert!(j.known.iter().all(|f| !in_protected(&f.p)));
        let tree_protected = in_protected(&tree.to_string_lossy().to_string());
        if tree_protected {
            assert!(j.known.is_empty());
            assert_eq!(j.known_bytes, 0);
        } else {
            assert_eq!(j.known.len(), 2);
            assert!(j.known.iter().any(|f| f.p.ends_with("fresh.tmp")));
            assert!(j.known.iter().any(|f| f.p.ends_with("Thumbs.db")));
        }
        assert!(j.scanned_at > 0);
        assert!(j.duration_ms >= 0);
    }

    #[test]
    fn scan_disk_junk_protected_dirs_skipped() {
        // каталог с защищённым сегментом («Windows») не обходится вовсе
        let tree = testkit::tmp_dir("junk-protected");
        std::fs::create_dir_all(tree.join("Windows")).unwrap();
        write_bytes(&tree.join("Windows").join("big.dat"), 100 * MB1 as usize);
        let disk = testkit::fake_disk("j2", "J2:", &tree.to_string_lossy(), "local");
        let j = scan_disk_junk(&disk, None);
        assert!(j.big.iter().all(|f| !f.p.contains("Windows")));
        assert!(j.old.iter().all(|f| !f.p.contains("Windows")));
        assert!(j.known.iter().all(|f| !f.p.contains("Windows")));
    }

    #[test]
    fn junk_classification_units() {
        // защищённые сегменты
        assert!(protected_segment("windows"));
        assert!(protected_segment("Program Files"));
        assert!(protected_segment("appdata"));
        assert!(protected_segment(".cargo"));
        assert!(protected_segment(".lmstudio"));
        assert!(protected_segment("$recycle.bin"));
        assert!(!protected_segment("games2"));
        assert!(!protected_segment("downloads"));
        assert!(!protected_segment("temp"));
        // инструментальные файлы
        assert!(tool_file("game.dll"));
        assert!(tool_file("lib.PDB"));
        assert!(tool_file("model.gguf"));
        assert!(tool_file("driver.sys"));
        assert!(!tool_file("notes.txt"));
        // in_protected: любой сегмент пути
        assert!(in_protected(r"C:\Windows\System32\drivers\etc\hosts"));
        assert!(in_protected(r"C:\Users\me\AppData\Local\Temp\x.tmp"));
        assert!(in_protected(r"C:\.cargo\bin\cache"));
        assert!(!in_protected(r"C:\Users\me\Documents\report.txt"));
        assert!(!in_protected(r"D:\cache\old.log"));
        // фильтр эскизов
        assert!(thumb_files(Path::new(r"C:\x\thumbcache_96.db")));
        assert!(thumb_files(Path::new(r"C:\x\iconcache_big.db")));
        assert!(!thumb_files(Path::new(r"C:\x\notes.txt")));
    }

    #[test]
    fn match_ext_units() {
        assert!(match_ext("a.tmp", "*"));
        assert!(match_ext("anything", ""));
        assert!(match_ext("anything", "  "));
        assert!(match_ext("a.tmp", "*.tmp"));
        assert!(match_ext("a.tmp", ".tmp")); // с точкой
        assert!(match_ext("a.tmp", "tmp")); // голое расширение (UI архивации)
        assert!(match_ext("A.TMP", "*.tmp")); // регистронезависимо
        assert!(match_ext("a.tmp", "*.tmp, *.log"));
        assert!(match_ext("a.tmp", "tmp, log")); // список голых расширений
        assert!(match_ext("a.tmp", " *.tmp "));
        assert!(!match_ext("a.txt", "*.tmp"));
        assert!(!match_ext("a.tmpx", "*.tmp"));
        assert!(!match_ext("a.log", "*.tmp"));
    }

    // ───────────── clean_root / remove_file_retry / add_samples / count_under ─────────────

    #[test]
    fn clean_root_and_filters() {
        let tree = testkit::tmp_dir("clean-root-unit");
        std::fs::write(tree.join("a.tmp"), vec![1u8; 10]).unwrap();
        std::fs::write(tree.join("b.tmp"), vec![2u8; 20]).unwrap();
        std::fs::write(tree.join("c.txt"), vec![3u8; 30]).unwrap();
        let (f, b, fl, smp) = clean_root(&tree, all_files);
        assert_eq!(f, 3);
        assert_eq!(b, 60);
        assert_eq!(fl, 0);
        assert_eq!(smp.len(), 3);
        assert!(!tree.join("a.tmp").exists());

        // фильтр эскизов: удаляются только thumbcache_*
        let tree2 = testkit::tmp_dir("clean-root-thumb");
        std::fs::write(tree2.join("thumbcache_1.db"), vec![1u8; 5]).unwrap();
        std::fs::write(tree2.join("notes.txt"), vec![2u8; 5]).unwrap();
        let (f2, _, _, _) = clean_root(&tree2, thumb_files);
        assert_eq!(f2, 1);
        assert!(!tree2.join("thumbcache_1.db").exists());
        assert!(tree2.join("notes.txt").exists());
    }

    #[test]
    fn remove_file_retry_handles_readonly() {
        let tree = testkit::tmp_dir("remove-retry");
        // обычный файл
        let plain = tree.join("plain.txt");
        std::fs::write(&plain, vec![1u8; 5]).unwrap();
        assert!(remove_file_retry(&plain).is_ok());
        assert!(!plain.exists());
        // файл «только чтение»: прямое удаление не проходит, retry снимает атрибут
        let ro = tree.join("ro.txt");
        std::fs::write(&ro, vec![2u8; 5]).unwrap();
        let mut perms = fs::symlink_metadata(&ro).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro, perms).unwrap();
        assert!(remove_file_retry(&ro).is_ok());
        assert!(!ro.exists());
    }

    #[test]
    fn add_samples_dedup_and_cap() {
        let mut dst = vec!["a".to_string()];
        add_samples(&mut dst, vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        assert_eq!(dst, vec!["a", "b", "c"]);
        let mut dst2: Vec<String> = Vec::new();
        for i in 0..15 {
            add_samples(&mut dst2, vec![format!("s{i}")]);
        }
        assert_eq!(dst2.len(), 10); // максимум 10
    }

    #[test]
    fn count_under_counts_recursive() {
        let tree = testkit::tmp_dir("count-under");
        std::fs::write(tree.join("a"), vec![1u8; 7]).unwrap();
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::write(tree.join("sub").join("b"), vec![2u8; 8]).unwrap();
        let (f, b) = count_under(&tree);
        assert_eq!(f, 2);
        assert_eq!(b, 15);
    }

    #[test]
    fn downloads_cutoff_is_30_days() {
        let cutoff = downloads_cutoff();
        let expected = crate::db::now_ms() - 30 * DAY_MS;
        assert!((cutoff - expected).abs() < 2_000);
    }

    // ───────────── clean_junk (сетевые категории — безопасно) ─────────────

    #[test]
    fn clean_junk_network_only() {
        let conn = Connection::open_in_memory().unwrap();
        cleanup_schema(&conn);
        let tree = testkit::tmp_dir("clean-junk-net");
        std::fs::create_dir_all(tree.join("@tmp")).unwrap();
        std::fs::write(tree.join("@tmp").join("junk.tmp"), vec![1u8; 10]).unwrap();
        let net = testkit::fake_disk("net1", "N1:", &tree.to_string_lossy(), "network");
        let (freed, files, failed) = clean_junk(&conn, &["net-temp".to_string()], &[net.clone()]);
        assert_eq!(freed, 10);
        assert_eq!(files, 1);
        assert_eq!(failed, 0);
        // событие в журнале (успех, с примерами)
        let (sev, msg, details): (String, String, Option<String>) = conn
            .query_row("SELECT severity, message, details FROM EventLog", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!(sev, "success");
        assert!(msg.contains("Временные папки ресурса"));
        assert!(details.as_deref().map(|d| d.contains("samples")).unwrap_or(false));
        // неизвестная категория пропускается
        let (f2, b2, fl2) = clean_junk(&conn, &["no-such".to_string()], &[net.clone()]);
        assert_eq!((f2, b2, fl2), (0, 0, 0));
    }

    // ───────────── run_cleanup_rule ─────────────

    #[test]
    fn run_cleanup_rule_files_with_age_and_empty_dirs() {
        let conn = Connection::open_in_memory().unwrap();
        cleanup_schema(&conn);
        let tree = testkit::tmp_dir("rule-files");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        // старый .tmp (40 дней) — удалится по olderThanDays=30
        std::fs::write(tree.join("sub").join("old.tmp"), vec![1u8; 10]).unwrap();
        testkit::set_mtime(&tree.join("sub").join("old.tmp"), crate::db::now_ms() - 40 * DAY_MS);
        // свежий .txt — не подходит по расширению
        std::fs::write(tree.join("fresh.txt"), vec![2u8; 20]).unwrap();

        conn.execute(
            "INSERT INTO CleanupRule(id,name,diskId,path,fileTypes,olderThanDays,triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,deleteEmptyFolders,enabled,lastRunAt,lastRunResult,createdAt,scheduleDays,scheduleTime,kind,diskIds,junkCategories)
             VALUES ('r1','правило',NULL,?1,'*.tmp',30,'schedule',NULL,NULL,NULL,1,1,1,NULL,NULL,?2,'[]',NULL,'files','[]','[]')",
            rusqlite::params![tree.to_string_lossy(), crate::db::now_ms()],
        )
        .unwrap();

        let res = run_cleanup_rule(&conn, "r1", "тест").unwrap();
        assert_eq!(res.1, 1); // 1 файл
        assert_eq!(res.0, 10); // 10 байт
        assert!(!tree.join("sub").join("old.tmp").exists());
        assert!(tree.join("fresh.txt").exists());
        assert!(!tree.join("sub").exists()); // опустевший каталог удалён
        // lastRunResult обновлён
        let result: String = conn
            .query_row("SELECT lastRunResult FROM CleanupRule WHERE id='r1'", [], |r| r.get(0))
            .unwrap();
        assert!(result.contains("удалено 1 файлов"));
        // событие в журнале с подробностиJSON
        let (sev, details): (String, Option<String>) = conn
            .query_row("SELECT severity, details FROM EventLog WHERE category='cleanup'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(sev, "success");
        assert!(details.as_deref().map(|d| d.contains("freedBytes")).unwrap_or(false));
    }

    #[test]
    fn run_cleanup_rule_missing_dir() {
        let conn = Connection::open_in_memory().unwrap();
        cleanup_schema(&conn);
        conn.execute(
            "INSERT INTO CleanupRule(id,name,diskId,path,fileTypes,olderThanDays,triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,deleteEmptyFolders,enabled,lastRunAt,lastRunResult,createdAt,scheduleDays,scheduleTime,kind,diskIds,junkCategories)
             VALUES ('r2','правило',NULL,?1,'*',NULL,'schedule',NULL,NULL,NULL,1,0,1,NULL,NULL,?2,'[]',NULL,'files','[]','[]')",
            rusqlite::params![r"Z:\no-such-dir-xyz", crate::db::now_ms()],
        )
        .unwrap();
        let res = run_cleanup_rule(&conn, "r2", "тест").unwrap();
        assert_eq!(res, (0, 0));
        let (sev, msg): (String, String) = conn
            .query_row("SELECT severity, message FROM EventLog", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(sev, "error");
        assert!(msg.contains("недоступен"));
    }

    #[test]
    fn run_cleanup_rule_unknown_id() {
        let conn = Connection::open_in_memory().unwrap();
        cleanup_schema(&conn);
        assert!(run_cleanup_rule(&conn, "no-such-rule", "тест").is_none());
    }

    // ───────────── cleanup_progress set/tick/get ─────────────

    #[test]
    fn cleanup_progress_set_tick_get() {
        let job = format!("job-{}", std::process::id());
        assert!(cleanup_progress_get(&job).is_none());
        cleanup_progress_set(&job, 1, 3, 10, 100, "каталог A");
        let p = cleanup_progress_get(&job).unwrap();
        assert_eq!(p.step, 1);
        assert_eq!(p.total, 3);
        assert_eq!(p.files, 10);
        assert_eq!(p.bytes, 100);
        assert_eq!(p.label, "каталог A");
        assert!((p.percent - 33.333).abs() < 0.1);
        // tick обновляет счётчики, label и дробную часть текущего шага
        cleanup_progress_tick(&job, 25, 250, "каталог B", 0.5);
        let p2 = cleanup_progress_get(&job).unwrap();
        assert_eq!(p2.step, 1);
        assert_eq!(p2.total, 3);
        assert!((p2.percent - 50.0).abs() < 0.1);
        assert_eq!(p2.files, 25);
        assert_eq!(p2.bytes, 250);
        assert_eq!(p2.label, "каталог B");
        // tick по неизвестной задаче — без паники, запись не появляется
        cleanup_progress_tick("no-such-job", 1, 1, "x", 0.5);
        assert!(cleanup_progress_get("no-such-job").is_none());
    }

    #[test]
    fn scan_disk_junk_ticks_progress() {
        // обход тома с job каждые 256 файлов обновляет прогресс
        let tree = testkit::tmp_dir("junk-progress");
        for i in 0..300 {
            std::fs::write(tree.join(format!("f{i:03}.dat")), vec![0u8; 8]).unwrap();
        }
        let job = format!("jobtick-{}", std::process::id());
        cleanup_progress_set(&job, 0, 1, 0, 0, "старт");
        let disk = testkit::fake_disk("jp", "JP:", &tree.to_string_lossy(), "local");
        let _ = scan_disk_junk(&disk, Some(&job));
        let p = cleanup_progress_get(&job).unwrap();
        assert_eq!(p.files, 256); // тик сработал ровно на 256-м файле
        assert!(p.bytes > 0);
    }
}
