// Реальные операции с файловой системой: скан/удаление мусора, дубликаты
// (sha256), индексация (walkdir), архивация с index.MD.
use crate::db::{log_event, new_id, now_ms};
use crate::dto::{ArchiveMovedFile, RealDisk};
use rusqlite::{params, Connection as Conn};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

pub const MB: i64 = 1024 * 1024;
pub const GB: i64 = 1024 * 1024 * 1024;

fn mtime_ms(md: &fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn fmt_gb(b: i64) -> String {
    // адаптивные единицы: «212 Б» / «14.5 КБ» / «3.2 МБ» / «1.4 ГБ» / «2.1 ТБ» —
    // иначе даже мегабайты печатались «0.0 ГБ» и журнал выглядел сломанным
    let v = b as f64;
    if v >= GB as f64 * 1024.0 {
        format!("{:.1} ТБ", v / (GB as f64 * 1024.0))
    } else if v >= GB as f64 {
        format!("{:.1} ГБ", v / GB as f64)
    } else if v >= MB as f64 {
        format!("{:.1} МБ", v / MB as f64)
    } else if v >= 1024.0 {
        format!("{:.1} КБ", v / 1024.0)
    } else {
        format!("{b} Б")
    }
}

/// Публичный форматтер «N.N ГБ» для сообщений журнала.
pub fn gb_label(b: i64) -> String {
    fmt_gb(b)
}

// ───────────────────────── Категории мусора ─────────────────────────

pub struct CategoryDef {
    pub id: &'static str,
    pub label: &'static str,
    pub network_only: bool,
    pub path_label: &'static str,
}

pub const CATEGORIES: &[CategoryDef] = &[
    CategoryDef { id: "win-temp", label: "Временные файлы Windows", network_only: false, path_label: r"C:\Windows\Temp" },
    CategoryDef { id: "user-temp", label: "Временные файлы пользователя", network_only: false, path_label: "%TEMP% · AppData\\Local\\Temp" },
    CategoryDef { id: "browser-cache", label: "Кэш браузеров", network_only: false, path_label: "Chrome · Edge · Firefox Cache" },
    CategoryDef { id: "recycle-bin", label: "Корзина", network_only: false, path_label: r"$Recycle.Bin (выбранные диски)" },
    CategoryDef { id: "thumbnails", label: "Кэш эскизов проводника", network_only: false, path_label: r"%LOCALAPPDATA%\Microsoft\Windows\Explorer" },
    CategoryDef { id: "updates", label: "Остатки обновлений Windows", network_only: false, path_label: r"SoftwareDistribution\Download · WinSxS\Temp" },
    CategoryDef { id: "store-cache", label: "Кэш Microsoft Store", network_only: false, path_label: r"%LOCALAPPDATA%\Packages\WinStore" },
    CategoryDef { id: "dump-logs", label: "Дампы памяти и отчёты", network_only: false, path_label: r"C:\Windows\Minidump · WER" },
    CategoryDef { id: "downloads", label: "Старые загрузки (30+ дней)", network_only: false, path_label: "%USERPROFILE%\\Downloads (старше 30 дней)" },
    CategoryDef { id: "net-temp", label: "Временные папки ресурса", network_only: true, path_label: r"{target}\@tmp · {target}\.tmp" },
    CategoryDef { id: "net-cache", label: "Кэш превью NAS", network_only: true, path_label: r"{target}\@eaDir" },
];

pub fn category(id: &str) -> Option<&'static CategoryDef> {
    CATEGORIES.iter().find(|c| c.id == id)
}

pub fn categories_for(kind: &str) -> Vec<&'static CategoryDef> {
    CATEGORIES
        .iter()
        .filter(|c| if kind == "local" { !c.network_only } else { c.network_only })
        .collect()
}

/// Буква тома из пути RealDisk («C:\» → «C»).
fn disk_letter(target: &str) -> String {
    target.chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_default()
}

/// Том, где стоит Windows (SYSTEMDRIVE).
fn windows_drive() -> String {
    let w = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    w.chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_default()
}

/// Том профиля пользователя (где живут %LOCALAPPDATA%/%TEMP%).
fn profile_drive() -> String {
    let p = std::env::var("LOCALAPPDATA").unwrap_or_default();
    p.chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_default()
}

/// Реальные корневые каталоги категории НА КОНКРЕТНОМ диске. Системные каталоги
/// Windows и профиль пользователя физически есть только на своих томах — на
/// остальных дисках возвращается пустой список (категории нечего сканировать).
fn category_roots(cat_id: &str, disk: &RealDisk) -> Vec<PathBuf> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let temp = std::env::var("TEMP").unwrap_or_default();
    let letter = disk_letter(&disk.target);
    let is_win_volume = !letter.is_empty() && letter == windows_drive();
    let is_profile_volume = !letter.is_empty() && letter == profile_drive();
    match cat_id {
        "win-temp" => {
            if is_win_volume {
                vec![PathBuf::from(&windir).join("Temp")]
            } else {
                vec![]
            }
        }
        "user-temp" => {
            if is_profile_volume {
                vec![PathBuf::from(&temp)]
            } else {
                vec![]
            }
        }
        "browser-cache" => {
            if !is_profile_volume {
                return vec![];
            }
            let mut v = vec![
                PathBuf::from(&local).join(r"Google\Chrome\User Data\Default\Cache"),
                PathBuf::from(&local).join(r"Google\Chrome\User Data\Default\Code Cache"),
                PathBuf::from(&local).join(r"Microsoft\Edge\User Data\Default\Cache"),
            ];
            // профили Firefox: %LOCALAPPDATA%\Mozilla\Firefox\Profiles\*\cache2
            if let Ok(rd) = fs::read_dir(PathBuf::from(&local).join(r"Mozilla\Firefox\Profiles")) {
                for p in rd.flatten() {
                    v.push(p.path().join("cache2"));
                }
            }
            v
        }
        "recycle-bin" => {
            // корзина индивидуальна для каждого тома
            vec![PathBuf::from(&disk.target).join("$Recycle.Bin")]
        }
        "thumbnails" => {
            if is_profile_volume {
                vec![PathBuf::from(&local).join(r"Microsoft\Windows\Explorer")]
            } else {
                vec![]
            }
        }
        "updates" => {
            if is_win_volume {
                vec![
                    PathBuf::from(&windir).join(r"SoftwareDistribution\Download"),
                    PathBuf::from(&windir).join(r"WinSxS\Temp"),
                ]
            } else {
                vec![]
            }
        }
        "store-cache" => {
            if !is_profile_volume {
                return vec![];
            }
            let mut v = Vec::new();
            if let Ok(rd) = fs::read_dir(PathBuf::from(&local).join("Packages")) {
                for p in rd.flatten() {
                    let name = p.file_name().to_string_lossy().to_lowercase();
                    if name.contains("winstore") {
                        v.push(p.path().join(r"AC\INetCache"));
                        v.push(p.path().join("TempState"));
                    }
                }
            }
            v
        }
        "dump-logs" => {
            // Minidump — том Windows, WER/CrashDumps — том профиля
            let mut v = Vec::new();
            if is_win_volume {
                v.push(PathBuf::from(&windir).join("Minidump"));
            }
            if is_profile_volume {
                v.push(PathBuf::from(&local).join("CrashDumps"));
                v.push(PathBuf::from(&local).join(r"Microsoft\Windows\WER\ReportArchive"));
                v.push(PathBuf::from(&local).join(r"Microsoft\Windows\WER\ReportQueue"));
            }
            v
        }
        "downloads" => {
            // загрузки живут в профиле пользователя
            if is_profile_volume {
                let up = std::env::var("USERPROFILE").unwrap_or_default();
                if up.is_empty() {
                    vec![]
                } else {
                    vec![PathBuf::from(up).join("Downloads")]
                }
            } else {
                vec![]
            }
        }
        "net-temp" => vec![
            PathBuf::from(&disk.target).join("@tmp"),
            PathBuf::from(&disk.target).join(".tmp"),
        ],
        "net-cache" => vec![PathBuf::from(&disk.target).join("@eaDir")],
        _ => vec![],
    }
}

/// Почему категории нечего сканировать на выбранных дисках (для подсказки в UI).
fn skip_note(cat_id: &str) -> String {
    match cat_id {
        "win-temp" | "updates" => "Системные каталоги Windows есть только на системном диске".into(),
        "dump-logs" => "Каталоги отчётов Windows есть только на системном диске и диске профиля".into(),
        "user-temp" | "browser-cache" | "thumbnails" | "store-cache" => {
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
pub fn scan_category(cat_id: &str, disks: &[RealDisk]) -> ScanResult {
    if cat_id == "downloads" {
        return scan_downloads(disks);
    }
    let mut r = ScanResult { files_found: 0, bytes: 0, samples: Vec::new(), available: false, paths: Vec::new(), note: None };
    let filter: fn(&Path) -> bool = if cat_id == "thumbnails" { thumb_files } else { all_files };
    let max_files = if cat_id == "thumbnails" { 100_000 } else { 500_000 };
    let mut proposed = 0usize;
    for d in disks {
        let roots = category_roots(cat_id, d);
        proposed += roots.len();
        let part = scan_roots(&roots, filter, max_files);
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
fn scan_roots(roots: &[PathBuf], filter: fn(&Path) -> bool, max_files: i64) -> ScanResult {
    let mut r = ScanResult { files_found: 0, bytes: 0, samples: Vec::new(), available: false, paths: Vec::new(), note: None };
    for root in roots {
        // is_dir() проходит даже при запрете доступа — проверяем именно чтением каталога
        if fs::read_dir(root).is_err() {
            continue;
        }
        r.available = true;
        r.paths.push(root.to_string_lossy().to_string());
        for e in WalkDir::new(root).max_depth(6).into_iter().filter_map(|e| e.ok()) {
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
/// Возвращает (удалено файлов, байт, не удалось — заняты или нет доступа).
fn clean_root(root: &Path, filter: fn(&Path) -> bool) -> (i64, i64, i64) {
    let mut files = 0i64;
    let mut bytes = 0i64;
    let mut failed = 0i64;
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
            } else {
                failed += 1;
            }
        }
    }
    (files, bytes, failed)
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

/// Очистить категорию на выбранных дисках: (удалено файлов, байт, не удалось).
/// Корзина чистится штатно средствами shell по каждому тома.
pub fn clean_category(cat_id: &str, disks: &[RealDisk]) -> (i64, i64, i64) {
    let mut files = 0i64;
    let mut bytes = 0i64;
    let mut failed = 0i64;
    for d in disks {
        let roots = category_roots(cat_id, d);
        for root in &roots {
            match cat_id {
                "recycle-bin" => {
                    // до очистки считаем содержимое, затем shell-очистка, остаток — прямым удалением
                    let before = count_under(root);
                    purge_recycle_bin(&d.target);
                    let after = count_under(root);
                    files += (before.0 - after.0).max(0);
                    bytes += (before.1 - after.1).max(0);
                    if after.0 > 0 {
                        let (f, b, fl) = clean_root(root, all_files);
                        files += f;
                        bytes += b;
                        failed += fl;
                    }
                }
                "thumbnails" => {
                    let (f, b, fl) = clean_root(root, thumb_files);
                    files += f;
                    bytes += b;
                    failed += fl;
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
                            files += 1;
                            bytes += md.len() as i64;
                        } else {
                            failed += 1;
                        }
                    }
                }
                _ => {
                    let (f, b, fl) = clean_root(root, all_files);
                    files += f;
                    bytes += b;
                    failed += fl;
                }
            }
        }
    }
    (files, bytes, failed)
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
        } else {
            sys_disk.map(|d| vec![d.clone()]).unwrap_or_default()
        };
        let (files, bytes, failed) = clean_category(cat, &targets);
        let label = category(cat).map(|c| c.label).unwrap_or(cat).to_string();
        if bytes > 0 || failed > 0 {
            let extra = if failed > 0 { format!(", не удалось удалить {failed} (заняты или нет доступа)") } else { String::new() };
            log_event(
                conn,
                "cleanup",
                "success",
                &format!("Быстрая очистка — {}: удалено {files} файлов, освобождено {}{}", label, fmt_gb(bytes), extra),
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

fn match_ext(name: &str, patterns: &str) -> bool {
    if patterns.trim() == "*" || patterns.trim().is_empty() {
        return true;
    }
    let lower = name.to_lowercase();
    patterns
        .split(',')
        .filter_map(|p| p.trim().strip_prefix("*."))
        .any(|e| lower.ends_with(&format!(".{}", e.to_lowercase())))
}

/// Реальное выполнение правила: обход path, фильтр по типу/возрасту, удаление.
/// Безопасный набор мусора для правил: без корзины (её очищают только явным выбором).
pub const SAFE_JUNK: &[&str] = &["win-temp", "user-temp", "browser-cache", "thumbnails", "updates", "store-cache", "dump-logs", "downloads"];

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
            let (f, b, fl) = clean_category(cat, std::slice::from_ref(d));
            freed += b;
            files += f;
            failed += fl;
            if b > 0 || fl > 0 {
                let extra = if fl > 0 { format!(", не удалось удалить {fl} (заняты или нет доступа)") } else { String::new() };
                let sev = if b > 0 { "success" } else { "warning" };
                log_event(
                    conn,
                    "cleanup",
                    sev,
                    &format!("{}: удалено {f} файлов, освобождено {}{} — {}", def.label, gb_label(b), extra, d.target),
                    None,
                );
            }
        }
    }
    (freed, files, failed)
}

pub fn run_cleanup_rule(conn: &Conn, rule_id: &str, reason: &str) -> Option<(i64, i64)> {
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

    let root = PathBuf::from(&path);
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
    let mut freed = 0i64;
    let mut files = 0i64;
    let mut empty_dirs: Vec<PathBuf> = Vec::new();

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
            if fs::remove_file(p).is_ok() {
                freed += md.len() as i64;
                files += 1;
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
        let _ = &mut empty_dirs;
    }

    let msg = if files == 0 {
        format!("Правило «{name}» ({reason}): нечего удалять — папка уже чиста")
    } else {
        format!("Правило «{name}» ({reason}): удалено {files} файлов, освобождено {}", fmt_gb(freed))
    };
    log_event(conn, "cleanup", if files == 0 { "info" } else { "success" }, &msg, Some(&format!(r#"{{"freedBytes":{}}}"#, freed)));
    let _ = conn.execute(
        "UPDATE CleanupRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
        params![now_ms(), msg, rule_id],
    );
    Some((freed, files))
}

// ───────────────────────── Дубликаты ─────────────────────────

fn sha256_file(p: &Path) -> Option<String> {
    let mut h = Sha256::new();
    let mut f = fs::File::open(p).ok()?;
    let mut buf = vec![0u8; 1024 * 1024];
    use std::io::Read;
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(format!("{:x}", h.finalize()))
}

pub struct DupGroupOut {
    pub id: String,
    pub hash: String,
    pub file_name: String,
    pub files: Vec<(String, i64, i64)>, // path, size, modifiedAt
    pub wasted: i64,
}

/// Реальный поиск дубликатов: группировка по размеру → sha256.
pub fn scan_duplicates(root: &Path, min_size_mb: i64) -> (i64, Vec<DupGroupOut>) {
    scan_duplicates_many(&[root.to_path_buf()], min_size_mb)
}

/// Поиск дубликатов сразу по нескольким корням: одинаковые файлы на разных дисках
/// попадают в одну группу.
pub fn scan_duplicates_many(roots: &[PathBuf], min_size_mb: i64) -> (i64, Vec<DupGroupOut>) {
    let min_size = min_size_mb.max(1) * MB;
    let mut scanned = 0i64;
    let mut by_size: std::collections::HashMap<i64, Vec<(PathBuf, i64)>> = std::collections::HashMap::new();

    let roots: Vec<PathBuf> = if roots.is_empty() { vec![PathBuf::from(".")] } else { roots.to_vec() };
    for e in roots
        .iter()
        .flat_map(|r| WalkDir::new(r).into_iter().filter_map(|e| e.ok()))
        .collect::<Vec<_>>()
    {
        if !e.file_type().is_file() {
            continue;
        }
        scanned += 1;
        if let Ok(md) = fs::metadata(e.path()) {
            let sz = md.len() as i64;
            if sz >= min_size {
                by_size.entry(sz).or_default().push((e.path().to_path_buf(), mtime_ms(&md)));
            }
        }
    }

    let mut groups = Vec::new();
    for (sz, files) in by_size {
        if files.len() < 2 {
            continue;
        }
        // полный sha256 внутри групп одинакового размера
        let mut by_hash: std::collections::HashMap<String, Vec<(PathBuf, i64)>> = std::collections::HashMap::new();
        for (p, m) in &files {
            if let Some(h) = sha256_file(p) {
                by_hash.entry(h).or_default().push((p.clone(), *m));
            }
        }
        for (h, mut fl) in by_hash {
            if fl.len() < 2 {
                continue;
            }
            fl.sort_by_key(|(p, _)| p.to_string_lossy().to_string());
            let name = fl[0]
                .0
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            groups.push(DupGroupOut {
                id: format!("dup-{}", new_id()),
                hash: format!("sha256:{}…{}", &h[..12.min(h.len())], &h[h.len().saturating_sub(4)..]),
                file_name: name,
                wasted: sz * (fl.len() as i64 - 1),
                files: fl
                    .iter()
                    .map(|(p, m)| (p.to_string_lossy().to_string(), sz, *m))
                    .collect(),
            });
        }
    }
    groups.sort_by(|a, b| b.wasted.cmp(&a.wasted));
    (scanned, groups)
}

// ───────────────────────── Анализ пространства (как WinDirStat) ─────────────────────────

#[derive(Clone, serde::Serialize)]
pub struct DirStat {
    /// полный путь папки («C:\Users\x»)
    pub p: String,
    /// суммарный размер содержимого, байт
    pub s: i64,
    /// файлов внутри (рекурсивно)
    pub f: i64,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")] // фронтенд ждёт diskId/totalBytes/freeBytes/…
pub struct SpaceScan {
    pub disk_id: String,
    pub target: String,
    /// все папки тома, отсортированы по пути (корень тома — «C:\»)
    pub dirs: Vec<DirStat>,
    /// файлов на всём томе
    pub files: i64,
    pub total_bytes: i64,
    pub free_bytes: i64,
    pub duration_ms: i64,
    pub scanned_at: i64,
    /// скан остановлен кнопкой «Отменить» — результат частичный
    pub cancelled: bool,
}

/// Живой прогресс анализа тома (прогресс-бар с процентами и кнопка «Отменить»).
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceProgress {
    /// обработано файлов
    pub files: i64,
    /// учтено байт
    pub bytes: i64,
    /// занято на томе (знаменатель процента)
    pub used_bytes: i64,
    /// 0–99 во время обхода, 100 когда готово
    pub percent: f64,
    /// папка, которую обходим прямо сейчас
    pub path: String,
    pub done: bool,
    pub cancelled: bool,
}

static SPACE_PROGRESS: Mutex<Option<std::collections::HashMap<String, SpaceProgress>>> = Mutex::new(None); // ключ: target тома
static SPACE_CANCEL: Mutex<Option<std::collections::HashMap<String, std::sync::Arc<AtomicBool>>>> = Mutex::new(None);

/// Прогресс анализа по target тома; None — анализ не идёт.
pub fn space_progress_get(target: &str) -> Option<SpaceProgress> {
    SPACE_PROGRESS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|m| m.get(target))
        .cloned()
}

/// Попросить текущий анализ тома остановиться (кнопка «Отменить»).
pub fn space_cancel(target: &str) {
    let m = SPACE_CANCEL.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(f) = m.as_ref().and_then(|m| m.get(target)) {
        f.store(true, Ordering::Relaxed);
    }
}

fn space_progress_clear(target: &str) {
    SPACE_PROGRESS.lock().unwrap_or_else(|p| p.into_inner()).as_mut().map(|m| m.remove(target));
    SPACE_CANCEL.lock().unwrap_or_else(|p| p.into_inner()).as_mut().map(|m| m.remove(target));
}

/// Полный обход тома: агрегирует размер и число файлов по каждой папке
/// (включая промежуточных предков). Служебные каталоги Windows пропускаются.
/// Ход обхода публикуется в SPACE_PROGRESS (~каждые 150 мс), отмена — через
/// SPACE_CANCEL: остановка возвращает частичный результат с cancelled=true.
pub fn scan_space(disk: &RealDisk) -> SpaceScan {
    let t0 = std::time::Instant::now();
    let root = PathBuf::from(&disk.target);
    let mut agg: std::collections::HashMap<String, (i64, i64)> = std::collections::HashMap::new();
    let mut files = 0i64;
    let mut scanned_bytes = 0i64;
    let used = (disk.total_bytes - disk.free_bytes).max(1);
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    {
        let mut m = SPACE_CANCEL.lock().unwrap_or_else(|p| p.into_inner());
        m.get_or_insert_with(std::collections::HashMap::new).insert(disk.target.clone(), cancel.clone());
    }
    {
        let mut m = SPACE_PROGRESS.lock().unwrap_or_else(|p| p.into_inner());
        m.get_or_insert_with(std::collections::HashMap::new).insert(
            disk.target.clone(),
            SpaceProgress { files: 0, bytes: 0, used_bytes: used, percent: 0.0, path: disk.target.clone(), done: false, cancelled: false },
        );
    }
    let skip_name = |e: &walkdir::DirEntry| -> bool {
        if e.file_type().is_dir() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n == "$recycle.bin" || n == "system volume information"
        } else {
            false
        }
    };
    let mut cancelled = false;
    let mut last_tick = std::time::Instant::now();
    for e in WalkDir::new(&root)
        .into_iter()
        .filter_entry(|e| !skip_name(e))
        .filter_map(|e| e.ok())
    {
        if !e.file_type().is_file() {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let sz = md.len() as i64;
        files += 1;
        scanned_bytes += sz;
        // начисляем размер папке самого файла и всем предкам вплоть до корня тома
        let mut cur = e.path().to_path_buf();
        loop {
            let Some(par) = cur.parent() else { break };
            let ps = par.to_string_lossy().to_string();
            if ps.len() < 3 {
                break; // ниже корня тома не бывает
            }
            let ent = agg.entry(ps).or_insert((0, 0));
            ent.0 += sz;
            ent.1 += 1;
            if par == root {
                break;
            }
            cur = par.to_path_buf();
        }
        // прогресс/отмена — не чаще раза в 150 мс, чтобы не молотить мьютекс
        if last_tick.elapsed().as_millis() >= 150 {
            last_tick = std::time::Instant::now();
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            let cur_path = e.path().parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            let mut m = SPACE_PROGRESS.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(p) = m.get_or_insert_with(std::collections::HashMap::new).get_mut(&disk.target) {
                p.files = files;
                p.bytes = scanned_bytes;
                p.path = cur_path;
                // по байтам относительно занятого объёма; пока не готово — не выше 99
                p.percent = (scanned_bytes as f64 * 100.0 / used as f64).min(99.0);
            }
        }
    }
    {
        let mut m = SPACE_PROGRESS.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(p) = m.get_or_insert_with(std::collections::HashMap::new).get_mut(&disk.target) {
            p.files = files;
            p.bytes = scanned_bytes;
            p.percent = 100.0;
            p.done = true;
            p.cancelled = cancelled;
            p.path = disk.target.clone();
        }
    }
    space_progress_clear(&disk.target);
    let mut dirs: Vec<DirStat> = agg
        .into_iter()
        .map(|(p, (s, f))| DirStat { p, s, f })
        .collect();
    dirs.sort_by(|a, b| a.p.cmp(&b.p));
    SpaceScan {
        disk_id: disk.id.clone(),
        target: disk.target.clone(),
        dirs,
        files,
        total_bytes: disk.total_bytes,
        free_bytes: disk.free_bytes,
        duration_ms: t0.elapsed().as_millis() as i64,
        scanned_at: now_ms(),
        cancelled,
    }
}

/// Старые загрузки: файлы в Downloads, к которым не обращались 30+ дней.
fn downloads_cutoff() -> i64 {
    now_ms() - 30 * 86_400_000
}

fn scan_downloads(disks: &[RealDisk]) -> ScanResult {
    let mut r = ScanResult { files_found: 0, bytes: 0, samples: Vec::new(), available: false, paths: Vec::new(), note: None };
    let cutoff = downloads_cutoff();
    for d in disks {
        let roots = category_roots("downloads", d);
        for root in roots {
            if fs::read_dir(&root).is_err() {
                continue;
            }
            r.available = true;
            r.paths.push(root.to_string_lossy().to_string());
            for e in WalkDir::new(&root).max_depth(6).into_iter().filter_map(|e| e.ok()) {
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

/// Непосредственные дети папки из кэша анализа (только папки; файлы отдаёт list).
pub fn space_children(scan: &SpaceScan, path: &str) -> Vec<DirStat> {
    scan.dirs
        .iter()
        .filter(|d| parent_of(&d.p).as_deref() == Some(path))
        .cloned()
        .collect()
}

/// Родительский путь windows-строки: «C:\a\b» → «C:\a», «C:\a» → «C:\», корень → None.
pub fn parent_of(p: &str) -> Option<String> {
    if p.len() <= 3 {
        return None; // «C:\» — корень тома
    }
    let idx = p.rfind('\\')?;
    if idx < 2 {
        return None;
    }
    if idx == 2 {
        Some(format!("{}\\", &p[..2])) // «C:\a» → корень «C:\»
    } else {
        Some(p[..idx].to_string())
    }
}

/// Удалить в корзину средствами shell (FOF_ALLOWUNDO — восстановимо).
#[cfg(windows)]
pub fn recycle_paths(paths: &[String]) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    if paths.is_empty() {
        return false;
    }
    let mut from: Vec<u16> = Vec::new();
    for p in paths {
        from.extend(p.encode_utf16());
        from.push(0);
    }
    from.push(0); // список завершается двойным нулём
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        fAnyOperationsAborted: Default::default(),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    unsafe { SHFileOperationW(&mut op) == 0 }
}

#[cfg(not(windows))]
pub fn recycle_paths(_paths: &[String]) -> bool {
    false
}

/// Удаление навсегда: файлы — remove_file, папки — remove_dir_all.
/// Возвращает (успешно удалено, байт, список ошибок).
pub fn delete_paths_permanent(paths: &[String]) -> (i64, i64, Vec<String>) {
    let mut ok = 0i64;
    let mut freed = 0i64;
    let mut errs = Vec::new();
    for p in paths {
        let pb = PathBuf::from(p);
        let md = fs::metadata(&pb);
        let res = if pb.is_dir() { fs::remove_dir_all(&pb) } else { fs::remove_file(&pb) };
        match res {
            Ok(()) => {
                ok += 1;
                freed += md.map(|m| m.len() as i64).unwrap_or(0);
            }
            Err(_) => errs.push(p.clone()),
        }
    }
    (ok, freed, errs)
}

// ───────────── Умный поиск мусора НА ДИСКАХ (крупное / старое / известное) ─────────────

#[derive(Clone, serde::Serialize)]
pub struct JunkFile {
    pub p: String,
    pub s: i64,
    pub m: i64,
}

#[derive(Clone, serde::Serialize)]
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
    matches!(
        n,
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
            | "$recycle.bin"
            | "system volume information"
    )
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
pub fn scan_disk_junk(disk: &RealDisk) -> DiskJunk {
    let t0 = std::time::Instant::now();
    let root = PathBuf::from(&disk.target);
    let now = now_ms();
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
        let age_days = (now - mtime) / 86_400_000;
        if sz >= BIG_FILE_MIN {
            big_bytes += sz;
            if big.len() < JUNK_BUCKET_CAP {
                big.push(JunkFile { p: path.clone(), s: sz, m: mtime });
            }
        }
        if sz >= OLD_FILE_MIN && age_days >= OLD_FILE_AGE_DAYS {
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
        if (junk_ext || (in_cache_dir && aged) || (name.ends_with(".log") && aged)) && !in_protected(&path) {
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

pub fn delete_files(paths: &[String]) -> i64 {
    let mut freed = 0i64;
    for p in paths {
        let path = PathBuf::from(p);
        if let Ok(md) = fs::metadata(&path) {
            if fs::remove_file(&path).is_ok() {
                freed += md.len() as i64;
            }
        }
    }
    freed
}

// ───────────────────────── Индексация ─────────────────────────

pub struct IndexScanOut {
    pub files_count: i64,
    pub total_bytes: i64,
    pub duration_sec: f64,
}

/// Реальное сканирование тома в поисковый индекс.
/// ВАЖНО: обход выполняется БЕЗ блокировки общей БД (иначе API замирает на
/// минуты), запись — отдельным соединением в одной транзакции.
pub fn index_scan(disk: &RealDisk) -> IndexScanOut {
    let t0 = std::time::Instant::now();
    let root = PathBuf::from(&disk.target);
    let mut count = 0i64;
    let mut bytes = 0i64;

    // 1) обход — без БД
    struct Rec { id: String, path: String, name: String, ext: String, size: i64, mtime: i64 }
    let mut recs: Vec<Rec> = Vec::new();
        for e in WalkDir::new(&root)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let p = e.path();
            // системные каталоги пропускаем
            if e.file_type().is_dir() {
                let n = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
                if n == "$recycle.bin" || n == "system volume information" {
                    continue;
                }
            }
            if !e.file_type().is_file() {
                continue;
            }
            let Ok(md) = fs::metadata(p) else { continue };
            let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let parent = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
            recs.push(Rec { id: new_id(), path: parent, name, ext, size: md.len() as i64, mtime: mtime_ms(&md) });
            count += 1;
            bytes += md.len() as i64;
        }

    // 2) запись — отдельное соединение, одной транзакцией
    let mut conn = crate::db::open();
    let tx = conn.transaction().unwrap();
    tx.execute("DELETE FROM IndexedFile WHERE diskId=?1", [&disk.id]).unwrap();
    {
        let mut stmt = tx
            .prepare("INSERT INTO IndexedFile(id,diskId,path,name,ext,sizeBytes,modifiedAt) VALUES(?1,?2,?3,?4,?5,?6,?7)")
            .unwrap();
        for r in &recs {
            let _ = stmt.execute(params![r.id, disk.id, r.path, r.name, r.ext, r.size, r.mtime]);
        }
    }
    tx.commit().unwrap();

    IndexScanOut { files_count: count, total_bytes: bytes, duration_sec: t0.elapsed().as_secs_f64() }
}

// ───────────────────────── Архивация ─────────────────────────

struct ArchFile {
    name: String,
    size: i64,
    from: String,
    to: String,
    date_iso: String,
}

/// Файлы, попадающие под правило архивации (реальный листинг sourcePath).
fn archive_candidates(rule_id: &str, conn: &Conn) -> Option<(String, String, String, String, String)> {
    conn.query_row(
        "SELECT name, sourcePath, targetPath, fileTypes, dateSource FROM ArchiveRule WHERE id=?1",
        [rule_id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        },
    )
    .ok()
}

fn list_candidates(src: &Path, file_types: &str) -> Vec<(PathBuf, i64, i64)> {
    let mut out = Vec::new();
    for e in WalkDir::new(src).max_depth(4).into_iter().filter_map(|e| e.ok()) {
        if !e.file_type().is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if !match_ext(&name, file_types) {
            continue;
        }
        if let Ok(md) = fs::metadata(e.path()) {
            out.push((e.path().to_path_buf(), md.len() as i64, mtime_ms(&md)));
        }
    }
    out
}

fn iso_ms(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

fn fmt_md_size(n: i64) -> String {
    if n >= GB {
        format!("{:.1} ГБ", n as f64 / GB as f64)
    } else {
        format!("{} МБ", (n as f64 / MB as f64).round() as i64)
    }
}

const MONTHS_RU: [&str; 12] = [
    "Январь", "Февраль", "Март", "Апрель", "Май", "Июнь",
    "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь",
];

/// Превью архивации: какие реальные файлы будут перемещены + индексы index.MD.
pub fn archive_preview(conn: &Conn, rule_id: &str) -> Option<(String, String, i64, String, i64, Vec<ArchiveMovedFile>, String, String, String, String)> {
    let (name, src, dst, file_types, _date_source) = archive_candidates(rule_id, conn)?;
    let files = list_candidates(Path::new(&src), &file_types);

    let now = chrono::Local::now();
    let year = now.format("%Y").to_string();
    let month = now.format("%m").to_string();
    let day = now.format("%d").to_string();
    let day_n: i64 = day.parse().unwrap_or(1);

    let moved: Vec<ArchiveMovedFile> = files
        .iter()
        .map(|(p, sz, m)| ArchiveMovedFile {
            name: p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
            size: *sz,
            fromPath: p.to_string_lossy().to_string(),
            toPath: format!(r"{}\{}\{}\{}\{}", dst, year, month, day, p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()),
            date: iso_ms(*m),
        })
        .take(200)
        .collect();

    let total: i64 = moved.iter().map(|f| f.size).sum();
    let list_md = moved
        .iter()
        .map(|f| format!("- [[{}|{}]] — {}", f.toPath, f.name, fmt_md_size(f.size)))
        .collect::<Vec<_>>()
        .join("\n");

    let global_index = format!(
        "# DiskWarden · Глобальный архивный индекс\n\nКорень архива: `{dst}`\nПравило: **{name}** · фильтр: `{file_types}`\n\n## Годы\n\n- [[{dst}\\{year}\\index.MD|{year}]] — текущий год\n\n> Индексы обновляются движком DiskWarden после каждой архивации."
    );
    let month_idx: usize = now.format("%m").to_string().parse::<usize>().unwrap_or(1) - 1;
    let year_index = format!(
        "# Архив {year} · {dst}\n\n## Месяцы\n\n- [[{dst}\\{year}\\{month}\\index.MD|{}]]\n\n> Всего файлов за {year}: {} · объём: {}",
        MONTHS_RU[month_idx.min(11)],
        moved.len(),
        fmt_md_size(total)
    );
    let month_index = format!(
        "# {} {year}\n## Дни\n\n- [[{dst}\\{year}\\{month}\\{day}\\index.MD|{d} число — сегодня]]\n\n> Файлов за месяц: {}",
        MONTHS_RU[month_idx.min(11)],
        moved.len(),
        d = day_n
    );
    let day_index = format!(
        "# {day}.{month}.{year} · {dst}\\{year}\\{month}\\{day}\n\n## Файлы\n\n{list_md}\n\n---\n*Создано автоматически движком DiskWarden · {}*",
        now.format("%d.%m.%Y %H:%M")
    );

    Some((
        name,
        global_index,
        year.parse().unwrap_or(2026),
        month,
        day_n,
        moved,
        year_index,
        month_index,
        day_index,
        dst,
    ))
}

/// Реальная архивация: перемещение файлов в target\ГГГГ\ММ\ДД\ + index.MD.
pub fn archive_run(conn: &Conn, rule_id: &str) -> Option<(i64, i64, i64, Vec<ArchiveMovedFile>, Vec<String>)> {
    let t0 = std::time::Instant::now();
    let (name, src, dst, file_types, date_source) = archive_candidates(rule_id, conn)?;
    let files = list_candidates(Path::new(&src), &file_types);

    let now = chrono::Local::now();
    let year = now.format("%Y").to_string();
    let month = now.format("%m").to_string();
    let day = now.format("%d").to_string();
    let day_dir = format!(r"{}\{}\{}\{}", dst, year, month, day);
    let _ = fs::create_dir_all(&day_dir);

    let mut moved: Vec<ArchiveMovedFile> = Vec::new();
    let mut moved_bytes = 0i64;

    for (p, sz, m) in &files {
        let fname = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let to = PathBuf::from(&day_dir).join(&fname);
        let ok = if fs::rename(p, &to).is_ok() {
            true
        } else {
            // между томами rename не работает — копируем + удаляем
            fs::copy(p, &to).map(|_| ()).and_then(|_| fs::remove_file(p)).is_ok()
        };
        if ok {
            moved_bytes += sz;
            let date = if date_source == "moved" { iso_ms(now_ms()) } else { iso_ms(*m) };
            moved.push(ArchiveMovedFile {
                name: fname.clone(),
                size: *sz,
                fromPath: p.to_string_lossy().to_string(),
                toPath: to.to_string_lossy().to_string(),
                date,
            });
        }
    }

    // index.MD на всех уровнях
    let list_md = moved
        .iter()
        .map(|f| format!("- [[{}|{}]] — {}", f.toPath, f.name, fmt_md_size(f.size)))
        .collect::<Vec<_>>()
        .join("\n");
    let day_index = format!(
        "# {day}.{month}.{year} · {dst}\\{year}\\{month}\\{day}\n\n## Файлы\n\n{list_md}\n\n---\n*Создано автоматически движком DiskWarden · {}*",
        now.format("%d.%m.%Y %H:%M")
    );
    let indexes = [
        format!(r"{}\index.MD", dst),
        format!(r"{}\{}\index.MD", dst, year),
        format!(r"{}\{}\{}\index.MD", dst, year, month),
        format!(r"{}\{}\{}\{}\index.MD", dst, year, month, day),
    ];
    for (i, path) in indexes.iter().enumerate() {
        if i == 3 {
            let _ = fs::write(path, &day_index);
        } else if !Path::new(path).exists() {
            let _ = fs::write(path, "");
        }
    }

    let result_text = format!(
        "Перемещено {} файлов ({}), создано 4 индексов index.MD",
        moved.len(),
        fmt_md_size(moved_bytes)
    );
    let _ = conn.execute(
        "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
        params![now_ms(), result_text, rule_id],
    );
    log_event(
        conn,
        "archive",
        "success",
        &format!("Архивация «{name}»: {result_text}"),
        Some(&format!(r#"{{"source":"{src}","target":"{dst}","files":{},"movedBytes":{}}}"#, moved.len(), moved_bytes)),
    );

    Some((
        moved.len() as i64,
        moved_bytes,
        t0.elapsed().as_millis() as i64,
        moved,
        indexes.to_vec(),
    ))
}

// ───────────────────────── Экспорт журнала ─────────────────────────

pub fn logs_to_md(rows: &[(i64, String, String, String)]) -> String {
    let sev_ru = [("info", "инфо"), ("success", "успех"), ("warning", "внимание"), ("error", "ошибка")]
        .iter()
        .cloned()
        .collect::<std::collections::HashMap<_, _>>();
    let cat_ru = [
        ("cleanup", "очистка"),
        ("archive", "архив"),
        ("index", "индексация"),
        ("smart", "SMART"),
        ("system", "система"),
        ("trash", "корзина"),
        ("duplicates", "дубликаты"),
    ]
    .iter()
    .cloned()
    .collect::<std::collections::HashMap<_, _>>();

    let mut lines = vec![
        "# DiskWarden — журнал событий".to_string(),
        String::new(),
        format!("- Экспорт: {}", chrono::Local::now().format("%d.%m.%Y %H:%M:%S")),
        format!("- Записей: {}", rows.len()),
        String::new(),
        "| Время | Категория | Уровень | Событие |".to_string(),
        "|---|---|---|---|".to_string(),
    ];
    for (ts, cat, sev, msg) in rows {
        let t = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(*ts)
            .map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M:%S").to_string())
            .unwrap_or_default();
        lines.push(format!(
            "| {} | {} | {} | {} |",
            t,
            cat_ru.get(cat.as_str()).copied().unwrap_or(cat.as_str()),
            sev_ru.get(sev.as_str()).copied().unwrap_or(sev.as_str()),
            msg.replace('|', "\\|")
        ));
    }
    lines.push(String::new());
    lines.push("---".to_string());
    lines.push("*Экспортировано движком DiskWarden 2.0*".to_string());
    lines.join("\n")
}
