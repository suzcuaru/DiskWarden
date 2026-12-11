// Категории мусора: скан/очистка, правила очистки, умный поиск мусора на дисках.

use crate::db::{log_event, now_ms};
use crate::dto::RealDisk;
use rusqlite::{params, Connection as Conn};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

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
            if is_win_volume { v.push(PathBuf::from(&windir).join("Minidump")); }
            for p in &profiles {
                let l = local(p);
                v.push(l.join("CrashDumps"));
                v.push(l.join(r"Microsoft\Windows\WER\ReportArchive"));
                v.push(l.join(r"Microsoft\Windows\WER\ReportQueue"));
            }
            v
        }
        "downloads" => profiles.iter().map(|p| p.join("Downloads")).collect(),
        "net-temp" => vec![PathBuf::from(&disk.target).join("@tmp"), PathBuf::from(&disk.target).join(".tmp")],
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
    let mut samples: Vec<String> = Vec::new();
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
                if samples.len() < 10 {
                    samples.push(fname.clone());
                }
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
    let details = serde_json::to_string(&serde_json::json!({ "freedBytes": freed, "samples": samples })).unwrap_or_default();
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
                cleanup_progress_tick(job, walked, seen_bytes, &disk.code);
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
    map.insert(job.to_string(), CleanupProgress { step, total, files, bytes, label: label.to_string(), updated_at: now });
}

/// Обновить только счётчики/текущий элемент (внутри долгого обхода тома).
pub fn cleanup_progress_tick(job: &str, files: i64, bytes: i64, label: &str) {
    let now = now_ms();
    let mut m = CLEANUP_PROGRESS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(map) = m.as_mut() {
        if let Some(v) = map.get_mut(job) {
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
