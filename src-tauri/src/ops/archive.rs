// Архивация по правилам: перенос/копирование файлов в приёмник по гибкой
// структуре (Год\Месяц\День — любая комбинация) или сжатие в zip-архив.
// index.MD не создаётся (индекс вырезан из архивации по решению владельца).
use crate::db::{log_event, now_ms};
use crate::dto::ArchiveMovedFile;
use rusqlite::{params, Connection as Conn};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zip::write::FileOptions as ZipWriteOptions;
use zip::{CompressionMethod, ZipWriter};
use super::cleanup::match_ext;
use super::{mtime_ms, GB, MB};

// ───────────────────────── Структура хранения ─────────────────────────

/// Структура хранения: упорядоченный набор уровней — y (год), m (месяц),
/// d (день), h (час). Порядок букв в строке = порядок вложенных папок.
/// Пусто — плоско (файлы прямо в приёмнике).
fn structure_chars(s: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for c in s.to_lowercase().chars() {
        if matches!(c, 'y' | 'm' | 'd' | 'h') && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Нормализовать строку структуры: только буквы y/m/d/h, без повторов,
/// порядок сохраняется как задал пользователь (любой).
pub(crate) fn normalize_structure(s: &str) -> String {
    structure_chars(s).into_iter().collect()
}

/// Папка приёмника по структуре: {dst}\ГГГГ\ММ\ДД\ЧЧ по включённым уровням
/// в заданном порядке.
pub(crate) fn structure_dir(dst: &Path, structure: &str, now: &chrono::DateTime<chrono::Local>) -> PathBuf {
    let mut p = dst.to_path_buf();
    for c in structure_chars(structure) {
        p.push(match c {
            'y' => now.format("%Y").to_string(),
            'm' => now.format("%m").to_string(),
            'd' => now.format("%d").to_string(),
            _ => now.format("%H").to_string(),
        });
    }
    p
}

/// Человекочитаемая структура: «Год\Месяц\День» / «без вложенных папок».
pub(crate) fn structure_label(structure: &str) -> String {
    let v: Vec<&str> = structure_chars(structure)
        .into_iter()
        .map(|c| match c {
            'y' => "Год",
            'm' => "Месяц",
            'd' => "День",
            _ => "Час",
        })
        .collect();
    if v.is_empty() {
        "без вложенных папок".into()
    } else {
        v.join("\\")
    }
}

/// Глубина структуры: сколько вложенных уровней создаётся под приёмником.
fn structure_depth(structure: &str) -> usize {
    structure_chars(structure).len()
}

// ───────────────────────── Движок сжатия RustyRar ─────────────────────────

/// Шаблон имени архива по умолчанию: имя файла/папки + дата и время + номер.
#[allow(dead_code)] // резерв: шаблон по умолчанию для будущих правил
pub(crate) const DEFAULT_ARCHIVE_TEMPLATE: &str = "{name} {date} {time} {n}";

/// Разворачивает шаблон имени архива: {name} — имя файла или папки источника,
/// {date} — ГГГГ-ММ-ДД, {time} — ЧЧ-ММ, {n} — порядковый номер (2 знака).
/// Неизвестные подстановки в фигурных скобках удаляются.
fn expand_archive_name(tpl: &str, source: &Path, now: &chrono::DateTime<chrono::Local>, seq: usize) -> String {
    let base = source
        .file_stem()
        .or_else(|| source.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "source".to_string());
    let s = tpl
        .replace("{name}", &base)
        .replace("{date}", &now.format("%Y-%m-%d").to_string())
        .replace("{time}", &now.format("%H-%M").to_string())
        .replace("{n}", &format!("{:02}", seq.max(1)));
    let cleaned: String = s.chars().filter(|c| *c != '{' && *c != '}').collect();
    safe_archive_name(&cleaned)
}

/// Префикс имён наших архивов (шаблон без {n}, в нижнем регистре) — для
/// подсчёта порядкового номера и удержания старых архивов.
fn archive_name_prefix(tpl: &str, source: &Path, now: &chrono::DateTime<chrono::Local>) -> String {
    let base = source
        .file_stem()
        .or_else(|| source.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "source".to_string());
    let s = tpl
        .replace("{name}", &base)
        .replace("{date}", &now.format("%Y-%m-%d").to_string())
        .replace("{time}", &now.format("%H-%M").to_string())
        .replace("{n}", "");
    s.chars().filter(|c| *c != '{' && *c != '}').collect::<String>().trim().to_lowercase()
}

/// Расширение файла по формату сжатия.
fn archive_ext(format: &str) -> &'static str {
    match format {
        "7z" => ".7z",
        "tar.gz" => ".tar.gz",
        "tar.zst" => ".tar.zst",
        _ => ".zip",
    }
}

const ARCHIVE_EXTS: [&str; 4] = [".zip", ".7z", ".tar.gz", ".tar.zst"];

/// Путь к rustyrar.exe: рядом с программой, в bin\ рядом, либо per-user установка RustyRAR.
pub(crate) fn rustyrar_exe() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [dir.join("rustyrar.exe"), dir.join("bin").join("rustyrar.exe")] {
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    if let Ok(appdata) = std::env::var("LOCALAPPDATA") {
        let cand = PathBuf::from(appdata).join("Programs").join("RustyRAR").join("rustyrar.exe");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Статус движка сжатия для интерфейса: (найден, путь, версия).
pub(crate) fn engine_status() -> (bool, Option<String>, Option<String>) {
    let Some(p) = rustyrar_exe() else { return (false, None, None) };
    let version = std::process::Command::new(&p)
        .arg("--version")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());
    (true, Some(p.to_string_lossy().to_string()), version)
}

// ───────────────────────── Правило и кандидаты ─────────────────────────

struct ArchRule {
    name: String,
    src: String,
    dst: String,
    file_types: String,
    date_source: String,
    action: String,
    /// "plain" — по файлам; "zip" — сжать в архив
    mode: String,
    structure: String,
    archive_name: String,
    zip_level: i64,
    retention_mode: String,
    retention_value: i64,
    /// формат сжатия: zip | 7z | tar.gz | tar.zst (движок RustyRar)
    compress_format: String,
    /// тихие часы: не запускать внутри окна «HH:MM»–«HH:MM» (пусто — не задано)
#[allow(dead_code)]
    quiet_start: String,
#[allow(dead_code)]
    quiet_end: String,
    /// минимальное свободное место на приёмнике, МБ (0 — не проверять)
    min_free_mb: i64,
    /// версионирование: копировать перезаписанные файлы в .dw-versions
    versioning: bool,
    version_keep_mode: String,
    version_keep_value: i64,
    /// версионирование-режим: наблюдаемая папка (пусто — обычное правило архивации)
    version_source: String,
    /// триггер версионирования: change (по изменению файлов) | schedule
#[allow(dead_code)]
    version_trigger: String,
}

fn load_rule(conn: &Conn, rule_id: &str) -> Option<ArchRule> {
    conn.query_row(
        "SELECT name, sourcePath, targetPath, fileTypes, dateSource, originalAction, \
         COALESCE(archiveMode,'plain'), COALESCE(structure,'ymd'), COALESCE(archiveName,''), \
         COALESCE(zipLevel,6), COALESCE(retentionMode,'none'), COALESCE(retentionValue,0), \
         COALESCE(compressFormat,'zip'), COALESCE(quietStart,''), COALESCE(quietEnd,''), \
         COALESCE(minFreeMB,0), COALESCE(versioning,0), COALESCE(versionKeepMode,'count'), \
         COALESCE(versionKeepValue,10), COALESCE(versionSource,''), COALESCE(versionTrigger,'schedule') \
         FROM ArchiveRule WHERE id=?1",
        [rule_id],
        |r| {
            Ok(ArchRule {
                name: r.get(0)?,
                src: r.get(1)?,
                dst: r.get(2)?,
                file_types: r.get(3)?,
                date_source: r.get(4)?,
                action: r.get(5)?,
                mode: r.get(6)?,
                structure: r.get(7)?,
                archive_name: r.get(8)?,
                zip_level: r.get(9)?,
                retention_mode: r.get(10)?,
                retention_value: r.get(11)?,
                compress_format: r.get(12)?,
                quiet_start: r.get(13)?,
                quiet_end: r.get(14)?,
                min_free_mb: r.get(15)?,
                versioning: r.get::<_, i64>(16)? != 0,
                version_keep_mode: r.get(17)?,
                version_keep_value: r.get(18)?,
                version_source: r.get(19)?,
                version_trigger: r.get(20)?,
            })
        },
    )
    .ok()
}

fn list_candidates(src: &Path, file_types: &str) -> Vec<(PathBuf, i64, i64)> {
    let mut out = Vec::new();
    for e in WalkDir::new(src).max_depth(16).into_iter().filter_map(|e| e.ok()) {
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


fn rel_forward(p: &Path, base: &Path) -> String {
    let rel = p.strip_prefix(base).unwrap_or(p);
    rel.components()
        .filter_map(|c| c.as_os_str().to_str().map(|x| x.to_string()))
        .collect::<Vec<_>>()
        .join("/")
}

fn local_from_ms(ms: i64) -> chrono::DateTime<chrono::Local> {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().unwrap_or_else(chrono::Local::now)
}

fn retention_base(tpl: &str, source: &Path) -> String {
    let t = if tpl.trim().is_empty() { DEFAULT_ARCHIVE_TEMPLATE } else { tpl.trim() };
    let head = t.split('{').next().unwrap_or("");
    let cleaned: String = head.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    let mut base = cleaned.trim().to_lowercase();
    if base.is_empty() {
        base = source.file_stem().or_else(|| source.file_name())
            .map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_else(|| "archive".to_string());
    }
    base
}

fn in_quiet_hours(start: &str, end: &str) -> bool {
    fn hm(s: &str) -> Option<(u32, u32)> {
        let mut it = s.trim().split(':');
        let h: u32 = it.next()?.trim().parse().ok()?;
        let m: u32 = it.next()?.trim().parse().ok()?;
        if h > 23 || m > 59 { None } else { Some((h, m)) }
    }
    let (Some((sh, sm)), Some((eh, em))) = (hm(start), hm(end)) else { return false };
    if start.trim() == end.trim() { return false; }
    let (a, b) = (sh * 60 + sm, eh * 60 + em);
    use chrono::Timelike;
    let now = chrono::Local::now();
    let c = now.hour() * 60 + now.minute();
    if a < b { c >= a && c < b } else { c >= a || c < b }
}

fn iso_ms(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

fn fmt_size(n: i64) -> String {
    if n >= GB {
        format!("{:.1} ГБ", n as f64 / GB as f64)
    } else {
        format!("{} МБ", (n as f64 / MB as f64).round() as i64)
    }
}

/// Имя zip-архива без запрещённых в Windows символов.
pub(crate) fn safe_archive_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if matches!(c, '\\'|'/'|':'|'*'|'?'|'"'|'<'|'>'|'|') { ' ' } else { c })
        .collect();
    let t = cleaned.trim();
    if t.is_empty() { "archive".into() } else { t.to_string() }
}

// ───────────────────────── Скан папки-источника (вкладка «Основное») ─────────────────────────

/// Быстрая прикидка источника: сколько файлов под фильтр лежит в папке.
/// Ограничения: глубина 3, до 2000 файлов — чтобы сетевые шары не висли.
pub fn source_preview(path: &str, file_types: &str) -> (i64, i64, Vec<String>, bool) {
    let src = crate::disks::resolve_net_path(path);
    let mut files = 0i64;
    let mut bytes = 0i64;
    let mut samples: Vec<String> = Vec::new();
    let mut truncated = false;
    for e in WalkDir::new(&src).max_depth(3).into_iter().filter_map(|e| e.ok()) {
        if !e.file_type().is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if !match_ext(&name, file_types) {
            continue;
        }
        files += 1;
        if let Ok(md) = fs::metadata(e.path()) {
            bytes += md.len() as i64;
        }
        if samples.len() < 30 {
            samples.push(name);
        } else {
            truncated = true;
        }
        if files >= 2000 {
            truncated = true;
            break;
        }
    }
    (files, bytes, samples, truncated)
}

// ───────────────────────── Превью ─────────────────────────

/// Превью архивации: какие файлы попадут под правило и куда лягут.
/// Возвращает (имя правила, источник, приёмник, режим, метка структуры, файлы).
pub fn archive_preview(conn: &Conn, rule_id: &str) -> Option<(String, String, String, String, String, Vec<ArchiveMovedFile>)> {
    let r = load_rule(conn, rule_id)?;
    let src = crate::disks::resolve_net_path(&r.src);
    let dst = crate::disks::resolve_net_path(&r.dst);
    let src_path = Path::new(&src);
    let dst_path = Path::new(&dst);
    let files = list_candidates(src_path, &r.file_types);
    let now = chrono::Local::now();
    let is_zip = r.mode == "zip";
    let tpl = if r.archive_name.trim().is_empty() { DEFAULT_ARCHIVE_TEMPLATE } else { r.archive_name.trim() };
    let zip_name = expand_archive_name(tpl, src_path, &now, 1);
    let zip_path = structure_dir(dst_path, &r.structure, &now).join(format!("{zip_name}.zip"));
    let list: Vec<ArchiveMovedFile> = files.iter().take(200).map(|(p, sz, m)| {
        let rel = p.strip_prefix(src_path).map(|x| x.to_path_buf()).unwrap_or_else(|_| p.file_name().map(PathBuf::from).unwrap_or_default());
        let to_path = if is_zip {
            zip_path.clone()
        } else {
            let dt = if r.date_source == "created" { local_from_ms(*m) } else { now };
            structure_dir(dst_path, &r.structure, &dt).join(&rel)
        };
        ArchiveMovedFile {
            name: p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(),
            size: *sz,
            fromPath: p.to_string_lossy().to_string(),
            toPath: to_path.to_string_lossy().to_string(),
            date: iso_ms(*m),
        }
    }).collect();
    Some((r.name, src, dst, r.mode, structure_label(&r.structure), list))
}

// ───────────────────────── Удержание архивов ─────────────────────────

/// Размер файла или папки (для журнала удержания).
fn unit_size(p: &Path) -> i64 {
    if p.is_file() {
        return fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0);
    }
    WalkDir::new(p)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| fs::metadata(e.path()).ok())
        .map(|m| m.len() as i64)
        .sum()
}

/// Единицы удержания: zip-архивы (режим zip) либо папки последнего уровня
/// структуры (например, дневные папки при «ymd»). Плоский режим без структуры
/// удержание пропускает — удалять чужие файлы в корне приёмника опасно.
fn retention_units(dst: &Path, structure: &str, mode: &str, archive_name: &str) -> Vec<(PathBuf, i64)> {
    let depth = structure_depth(structure);
    let mut out: Vec<(PathBuf, i64)> = Vec::new();
    if mode == "zip" {
        let base = archive_name.to_lowercase();
        if base.is_empty() || !dst.exists() {
            return out;
        }
        for e in WalkDir::new(dst).max_depth(depth + 1).into_iter().filter_map(|e| e.ok()) {
            if !e.file_type().is_file() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            let is_ours = name.starts_with(&base) && ARCHIVE_EXTS.iter().any(|ext| name.ends_with(ext));
            if is_ours {
                if let Ok(md) = fs::metadata(e.path()) {
                    out.push((e.path().to_path_buf(), mtime_ms(&md)));
                }
            }
        }
        return out;
    }
    if depth == 0 || !dst.exists() {
        return out;
    }
    fn walk_dirs(dir: &Path, level: usize, depth: usize, out: &mut Vec<(PathBuf, i64)>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            if level == depth {
                if let Ok(md) = fs::metadata(&p) {
                    out.push((p, mtime_ms(&md)));
                }
            } else {
                walk_dirs(&p, level + 1, depth, out);
            }
        }
    }
    walk_dirs(dst, 1, depth, &mut out);
    out
}

/// Удержание архивов: удалить старые единицы по дням или оставить последние N.
/// Возвращает (удалено единиц, освобождено байт).
fn apply_retention(
    conn: &Conn,
    rule_name: &str,
    dst: &Path,
    structure: &str,
    mode: &str,
    archive_name: &str,
    retention_mode: &str,
    retention_value: i64,
) -> (i64, i64) {
    if retention_mode == "none" || retention_value <= 0 {
        return (0, 0);
    }
    let mut units = retention_units(dst, structure, mode, archive_name);    if units.is_empty() {
        return (0, 0);
    }
    let mut doomed: Vec<PathBuf> = Vec::new();
    if retention_mode == "days" {
        let cutoff = now_ms() - retention_value.saturating_mul(86_400_000);
        for (p, ms) in &units {
            if *ms < cutoff {
                doomed.push(p.clone());
            }
        }
    } else if retention_mode == "count" {
        units.sort_by_key(|(_, ms)| -(*ms));
        for (p, _) in units.iter().skip(retention_value as usize) {
            doomed.push(p.clone());
        }
    }
    if doomed.is_empty() {
        return (0, 0);
    }
    let mut removed = 0i64;
    let mut freed = 0i64;
    for p in &doomed {
        freed += unit_size(p);
        let ok = if p.is_dir() { fs::remove_dir_all(p).is_ok() } else { fs::remove_file(p).is_ok() };
        if ok {
            removed += 1;
        }
    }
    if removed > 0 {
        log_event(
            conn,
            "archive",
            "info",
            &format!("Удержание архивов «{rule_name}»: удалено {removed} {}, освобождено {}", plural_units(removed), fmt_size(freed)),
            None,
        );
    }
    (removed, freed)
}

fn plural_units(n: i64) -> String {
    let m10 = n % 10;
    let m100 = n % 100;
    if m10 == 1 && m100 != 11 {
        "единицу".into()
    } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
        "единицы".into()
    } else {
        "единиц".into()
    }
}

// ───────────────────────── Выполнение ─────────────────────────

/// Реальная архивация. Возвращает (файлов, байт, мс, файлы, удалено удержанием).
// ───────────────────────── Прогресс и условия запуска ─────────────────────────

/// Живой прогресс выполнения правила (пишется в БД — переживает перезагрузку страницы).
fn set_run_state(conn: &Conn, rule_id: &str, state: &str, progress: i64) {
    let _ = conn.execute(
        "UPDATE ArchiveRule SET runState=?1, runProgress=?2 WHERE id=?3",
        params![state, progress, rule_id],
    );
}

/// Свободное место на диске с указанным путём, МБ.
#[cfg(windows)]
fn free_space_mb(path: &Path) -> Option<i64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut s = path.to_string_lossy().to_string();
    if s.is_empty() {
        return None;
    }
    if !s.ends_with('\\') {
        s.push('\\');
    }
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    wide.push(0);
    let mut total: u64 = 0;
    let mut free: u64 = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), None, Some(&mut total), Some(&mut free)) };
    ok.ok().map(|_| (free / (1024 * 1024)) as i64)
}

#[cfg(not(windows))]
fn free_space_mb(_path: &Path) -> Option<i64> {
    None
}

// ───────────────────────── Версионирование («локальный git попроще») ─────────────────────────

/// Корень версий правила: {приёмник}\.dw-versions\{id правила}.
fn versions_root(dst: &Path, rule_id: &str) -> PathBuf {
    dst.join(".dw-versions").join(rule_id)
}

/// Сохранить текущую версию перезаписываемого файла в .dw-versions
/// ({ГГГГММДД-ЧЧММСС}_{имя}) и почистить лишние версии по настройке правила.
fn save_version(dst: &Path, rule_id: &str, to: &Path, keep_mode: &str, keep_value: i64) -> bool {
    let Ok(rel) = to.strip_prefix(dst) else { return false };
    let Some(orig) = rel.file_name().map(|x| x.to_string_lossy().to_string()) else { return false };
    let root = versions_root(dst, rule_id).join(rel.parent().unwrap_or_else(|| Path::new("")));
    if fs::create_dir_all(&root).is_err() {
        return false;
    }
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let mut target = root.join(format!("{ts}_{orig}"));
    let mut n = 2usize;
    while target.exists() {
        target = root.join(format!("{ts}-{n}_{orig}"));
        n += 1;
    }
    // Резервная копия: оригинал остаётся на месте (copy, не move).
    if fs::copy(to, &target).is_err() {
        return false;
    }
    prune_versions(dst, rule_id, rel, keep_mode, keep_value);
    true
}

/// Разбор имени версии: 15 символов «ГГГГММДД-ЧЧММСС», затем «_» и исходное имя.
fn split_version_name(name: &str) -> Option<(String, String)> {
    let b = name.as_bytes();
    if b.len() < 18 || b[8] != b'-' {
        return None;
    }
    let ts: String = name.get(..15)?.to_string();
    if !ts.chars().enumerate().all(|(i, c)| if i == 8 { c == '-' } else { c.is_ascii_digit() }) {
        return None;
    }
    let rest = &name[15..];
    let us = rest.find('_')?;
    let mid = &rest[..us];
    if !mid.is_empty() && !(mid.starts_with('-') && mid[1..].chars().all(|c| c.is_ascii_digit()) && mid.len() > 1) {
        return None;
    }
    Some((ts, rest[us + 1..].to_string()))
}

/// Удалить лишние версии файла: count — оставить N последних, days — удалить старше N дней.
fn prune_versions(dst: &Path, rule_id: &str, rel: &Path, keep_mode: &str, keep_value: i64) {
    let Some(orig) = rel.file_name().map(|x| x.to_string_lossy().to_string()) else { return };
    let dir = versions_root(dst, rule_id).join(rel.parent().unwrap_or_else(|| Path::new("")));
    let Ok(rd) = fs::read_dir(&dir) else { return };
    let mut items: Vec<(PathBuf, i64)> = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() { continue; }
        let Some(n) = p.file_name().map(|x| x.to_string_lossy().to_string()) else { continue };
        let Some((_, o)) = split_version_name(&n) else { continue };
        if !o.eq_ignore_ascii_case(&orig) { continue; }
        if let Ok(md) = fs::metadata(&p) {
            items.push((p, mtime_ms(&md)));
        }
    }
    if items.is_empty() { return; }
    match keep_mode {
        "days" if keep_value > 0 => {
            let cutoff = now_ms() - keep_value * 86_400_000;
            for (p, ms) in items {
                if ms < cutoff {
                    let _ = fs::remove_file(p);
                }
            }
        }
        "count" if keep_value > 0 => {
            let keep = keep_value.max(1) as usize;
            if items.len() > keep {
                items.sort_by_key(|(_, ms)| *ms);
                let excess = items.len() - keep;
                for (p, _) in items.into_iter().take(excess) {
                    let _ = fs::remove_file(p);
                }
            }
        }
        _ => {}
    }
}

/// Список файлов приёмника с сохранёнными версиями (для диалога «Версии»).
pub fn versions_list(dst: &str, rule_id: &str) -> Vec<crate::dto::ArchiveVersionsFile> {
    let dst = crate::disks::resolve_net_path(dst);
    let root = versions_root(Path::new(&dst), rule_id);
    let mut out: Vec<crate::dto::ArchiveVersionsFile> = Vec::new();
    if !root.is_dir() {
        return out;
    }
    for entry in WalkDir::new(&root).max_depth(6).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_string();
        if split_version_name(&fname).is_none() {
            continue;
        }
        let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
        let orig_path = rel.parent().unwrap_or(Path::new("")).join(split_version_name(&fname).unwrap().1);
        let cur = Path::new(&dst).join(&orig_path);
        let (csize, cmtime) = fs::metadata(&cur).map(|md| (md.len() as i64, mtime_ms(&md))).unwrap_or((0, 0));
        let (vsize, vmtime) = fs::metadata(entry.path()).map(|md| (md.len() as i64, mtime_ms(&md))).unwrap_or((0, 0));
        let dto = crate::dto::ArchiveVersionEntry { name: fname, size: vsize, mtime: vmtime };
        let path_str = orig_path.to_string_lossy().to_string();
        if let Some(f) = out.iter_mut().find(|f| f.path == path_str) {
            f.versions.push(dto);
        } else {
            out.push(crate::dto::ArchiveVersionsFile { path: path_str, size: csize, mtime: cmtime, versions: vec![dto] });
        }
    }
    for f in out.iter_mut() {
        f.versions.sort_by(|a, b| b.mtime.cmp(&a.mtime));
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Восстановить файл из выбранной версии: текущий файл (если есть) уходит
/// в версии, выбранная версия копируется на его место.
pub fn versions_restore(dst: &str, rule_id: &str, rel: &str, version: &str) -> Result<(), String> {
    if rel.is_empty() || rel.split(['/', '\\']).any(|c| c == "..") {
        return Err("Некорректный путь".into());
    }
    let dst = crate::disks::resolve_net_path(dst);
    let cur = Path::new(&dst).join(rel);
    let ver = versions_root(Path::new(&dst), rule_id).join(rel).join(version);
    if !ver.is_file() {
        return Err("Версия не найдена".into());
    }
    let fname = cur.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let orig = split_version_name(version).map(|(_, o)| o).unwrap_or_default();
    if orig != fname {
        return Err("Версия не соответствует файлу".into());
    }
    if cur.exists() {
        // текущее состояние тоже сохраняем как версию (без чистки)
        save_version(Path::new(&dst), rule_id, &cur, "count", i64::MAX);
    }
    fs::copy(&ver, &cur).map(|_| ()).map_err(|e| format!("Не удалось восстановить: {e}"))
}

pub fn archive_run(conn: &Conn, rule_id: &str) -> Option<(i64, i64, i64, Vec<ArchiveMovedFile>, i64)> {
    // версионирование-режим: правило с наблюдаемой папкой работает через version_pass
    let (versioning, vsrc): (i64, String) = conn
        .query_row(
            "SELECT COALESCE(versioning,0), COALESCE(versionSource,'') FROM ArchiveRule WHERE id=?1",
            [rule_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((0, String::new()));
    if versioning != 0 && !vsrc.trim().is_empty() {
        return version_pass(conn, rule_id);
    }
    archive_run_with(conn, rule_id, None, None)
}

/// Проход версионирования («локальный git попроще»): скан наблюдаемой папки,
/// сравнение с сохранённым состоянием (.state.json: rel → (mtime, size)),
/// новые/изменённые файлы → копия версии в .dw-versions\{rule}\, чистка лишних
/// версий, обновление состояния. Триггер «при изменении» опрашивается движком.
pub fn version_pass(conn: &Conn, rule_id: &str) -> Option<(i64, i64, i64, Vec<ArchiveMovedFile>, i64)> {
    let t0 = std::time::Instant::now();
    let r = load_rule(conn, rule_id)?;
    let src = crate::disks::resolve_net_path(&r.version_source);
    if src.trim().is_empty() {
        return None;
    }
    let root = PathBuf::from(&src);
    set_run_state(conn, rule_id, "running", 5);

    // 1) скан текущего состояния (файлы, кроме служебной .dw-versions)
    let mut current: Vec<(String, i64, i64)> = Vec::new(); // (rel, mtime, size)
    for e in WalkDir::new(&root).max_depth(4).into_iter().filter_map(|e| e.ok()) {
        if !e.file_type().is_file() {
            continue;
        }
        let rel_ok = e
            .path()
            .strip_prefix(&root)
            .map(|p| !p.components().any(|c| c.as_os_str().to_string_lossy() == ".dw-versions"))
            .unwrap_or(false);
        if !rel_ok {
            continue;
        }
        if let Ok(md) = fs::metadata(e.path()) {
            current.push((
                e.path().strip_prefix(&root).map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
                mtime_ms(&md),
                md.len() as i64,
            ));
        }
    }

    // 2) прошлое состояние
    let state_path = versions_root(&root, rule_id).join(".state.json");
    let prev: std::collections::HashMap<String, (i64, i64)> = fs::read_to_string(&state_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    // 3) сохранение новых/изменённых
    let mut saved = 0i64;
    let mut saved_bytes = 0i64;
    let mut v_failed = 0i64;
    let total = current.len().max(1);
    for (i, (rel, mt, sz)) in current.iter().enumerate() {
        let changed = match prev.get(rel) {
            None => true,
            Some((pmt, psz)) => *pmt != *mt || *psz != *sz,
        };
        if changed {
            if save_version(&root, rule_id, &root.join(rel), &r.version_keep_mode, r.version_keep_value) {
                saved += 1;
                saved_bytes += sz;
            } else {
                v_failed += 1;
            }
        }
        if i % 20 == 0 {
            set_run_state(conn, rule_id, "running", 10 + (i * 70 / total) as i64);
        }
    }

    // 4) новое состояние
    let _ = fs::create_dir_all(versions_root(&root, rule_id));
    let map: std::collections::HashMap<&String, (i64, i64)> = current.iter().map(|(a, b, c)| (a, (*b, *c))).collect();
    let _ = fs::write(&state_path, serde_json::to_string(&map).unwrap_or_else(|_| "{}".into()));

    let mut result_text = if saved > 0 {
        format!("Версии: сохранено {saved} копий ({})", fmt_size(saved_bytes))
    } else {
        "Версии: изменений нет".to_string()
    };
    if v_failed > 0 {
        result_text.push_str(&format!(" · не удалось сохранить {v_failed} версий (возможен отказ доступа — откройте папку в Проводнике и введите логин/пароль)"));
    }
    let _ = conn.execute(
        "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2, runState='idle', runProgress=0 WHERE id=?3",
        params![now_ms(), result_text, rule_id],
    );
    log_event(conn, "archive", "success", &format!("Версионирование «{}»: {result_text}", r.name), None);
    Some((saved, saved_bytes, t0.elapsed().as_millis() as i64, Vec::new(), 0))
}

/// То же, но с подменой источника/действия на один запуск (нужно для MTP:
/// клиент сначала копирует файлы телефона в локальный staging, затем архивирует
/// уже его; originals при этом обрабатывает клиент через Shell COM).
pub fn archive_run_with(
    conn: &Conn,
    rule_id: &str,
    source_override: Option<&str>,
    action_override: Option<&str>,
) -> Option<(i64, i64, i64, Vec<ArchiveMovedFile>, i64)> {
    let t0 = std::time::Instant::now();
    let r = load_rule(conn, rule_id)?;
    set_run_state(conn, rule_id, "running", 3);
    let src = crate::disks::resolve_net_path(source_override.filter(|s| !s.trim().is_empty()).unwrap_or(&r.src));
    let dst = crate::disks::resolve_net_path(&r.dst);
    let src_path = Path::new(&src);
    let dst_path = Path::new(&dst);
    let action = action_override.filter(|s| !s.trim().is_empty()).unwrap_or(&r.action);
    if r.min_free_mb > 0 {
        if let Some(free) = free_space_mb(dst_path) {
            if free < r.min_free_mb {
                let text = format!("Пропущено: на приёмнике свободно {free} МБ, требуется не меньше {} МБ", r.min_free_mb);
                let _ = conn.execute(
                    "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2, runState='idle', runProgress=0 WHERE id=?3",
                    params![now_ms(), text, rule_id],
                );
                log_event(conn, "archive", "warning", &format!("Архивация «{}»: {text}", r.name), None);
                return Some((0, 0, t0.elapsed().as_millis() as i64, Vec::new(), 0));
            }
        }
    }
    if in_quiet_hours(&r.quiet_start, &r.quiet_end) {
        let text = format!("Пропущено: тихие часы {}–{}", r.quiet_start, r.quiet_end);
        let _ = conn.execute(
            "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2, runState='idle', runProgress=0 WHERE id=?3",
            params![now_ms(), text, rule_id],
        );
        return Some((0, 0, t0.elapsed().as_millis() as i64, Vec::new(), 0));
    }
    let files = list_candidates(src_path, &r.file_types);
    if files.is_empty() {
        let text = "Нет подходящих файлов".to_string();
        let _ = conn.execute(
            "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2, runState='idle', runProgress=0 WHERE id=?3",
            params![now_ms(), text, rule_id],
        );
        return Some((0, 0, t0.elapsed().as_millis() as i64, Vec::new(), 0));
    }
    set_run_state(conn, rule_id, "running", 10);
    let now = chrono::Local::now();
    let is_zip = r.mode == "zip";
    let keep_originals = action == "keep";
    let tpl = if r.archive_name.trim().is_empty() { DEFAULT_ARCHIVE_TEMPLATE } else { r.archive_name.trim() };
    let mut moved: Vec<ArchiveMovedFile> = Vec::new();
    let mut moved_bytes: i64 = 0;
    let mut failed: usize = 0;
    let mut extra_note = String::new();
    let mut dir = structure_dir(dst_path, &r.structure, &now);
    let mut zip_rel = String::new();

    if is_zip {
        let _ = fs::create_dir_all(&dir);
        let prefix = archive_name_prefix(tpl, src_path, &now);
        let seq = fs::read_dir(&dir).ok().map(|rd| rd.flatten().filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with(&prefix) && ARCHIVE_EXTS.iter().any(|ext| n.ends_with(ext))
        }).count()).unwrap_or(0) + 1;
        let zip_name = expand_archive_name(tpl, src_path, &now, seq);
        let zip_path = dir.join(format!("{zip_name}.zip"));
        let tmp = dir.join(format!(".{zip_name}.tmp-{}", now_ms()));
        let level = r.zip_level.clamp(1, 9);
        set_run_state(conn, rule_id, "running", 30);
        let write_res: Result<(), String> = (|| -> Result<(), String> {
            let zf = File::create(&tmp).map_err(|e| format!("создать архив: {e}"))?;
            let mut zw = ZipWriter::new(zf);
            let opt = ZipWriteOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .compression_level(Some(level as i32));
            for (p, _, _) in &files {
                let rel = rel_forward(p, src_path);
                let mut f = File::open(p).map_err(|e| format!("открыть {}: {e}", p.display()))?;
                zw.start_file(rel, opt).map_err(|e| format!("запись в архив: {e}"))?;
                io::copy(&mut f, &mut zw).map_err(|e| format!("копирование в архив: {e}"))?;
            }
            zw.finish().map_err(|e| format!("финализация архива: {e}"))?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = fs::remove_file(&tmp);
            set_run_state(conn, rule_id, "idle", 0);
            let _ = conn.execute(
                "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
                params![now_ms(), format!("Ошибка: {err}"), rule_id],
            );
            log_event(conn, "archive", "error", &format!("Архивация «{}»: {err}", r.name), None);
            return Some((0, 0, t0.elapsed().as_millis() as i64, Vec::new(), 0));
        }
        if zip_path.exists() {
            let _ = fs::remove_file(&zip_path);
        }
        if let Err(e) = fs::rename(&tmp, &zip_path) {
            let _ = fs::remove_file(&tmp);
            set_run_state(conn, rule_id, "idle", 0);
            let _ = conn.execute(
                "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
                params![now_ms(), format!("Ошибка: сохранить архив: {e}"), rule_id],
            );
            return Some((0, 0, t0.elapsed().as_millis() as i64, Vec::new(), 0));
        }
        if !keep_originals {
            let mut del_failed = 0usize;
            for (p, _, _) in &files {
                if fs::remove_file(p).is_err() { del_failed += 1; }
            }
            if del_failed > 0 { extra_note = format!("; не удалено оригиналов: {del_failed}"); }
        }
        for (p, sz, m) in &files {
            moved_bytes += *sz;
            moved.push(ArchiveMovedFile {
                name: p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(),
                size: *sz,
                fromPath: p.to_string_lossy().to_string(),
                toPath: zip_path.to_string_lossy().to_string(),
                date: iso_ms(if r.date_source == "moved" { now.timestamp_millis() } else { *m }),
            });
        }
        zip_rel = zip_path.strip_prefix(dst_path).ok().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| zip_path.to_string_lossy().to_string());
        set_run_state(conn, rule_id, "running", 85);
    } else {
        let total = files.len().max(1);
        for (i, (p, sz, m)) in files.iter().enumerate() {
            if i % 20 == 0 {
                set_run_state(conn, rule_id, "running", 10 + (i as i64) * 70 / total as i64);
            }
            let rel = p.strip_prefix(src_path).map(|x| x.to_path_buf()).unwrap_or_else(|_| p.file_name().map(PathBuf::from).unwrap_or_default());
            let dt = if r.date_source == "created" { local_from_ms(*m) } else { now };
            let fdir = structure_dir(dst_path, &r.structure, &dt);
            dir = fdir.clone();
            let to = fdir.join(&rel);
            if let Some(parent) = to.parent() {
                if fs::create_dir_all(parent).is_err() { failed += 1; continue; }
            }
            if to.exists() {
                if r.versioning {
                    let _ = save_version(dst_path, rule_id, &to, &r.version_keep_mode, r.version_keep_value);
                } else {
                    let _ = fs::remove_file(&to);
                }
            }
            let ok = match action {
                "keep" => fs::copy(p, &to).is_ok(),
                "delete" => fs::copy(p, &to).is_ok() && fs::remove_file(p).is_ok(),
                _ => {
                    if fs::rename(p, &to).is_ok() {
                        true
                    } else {
                        fs::copy(p, &to).is_ok() && fs::remove_file(p).is_ok()
                    }
                }
            };
            if ok {
                moved_bytes += *sz;
                moved.push(ArchiveMovedFile {
                    name: p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(),
                    size: *sz,
                    fromPath: p.to_string_lossy().to_string(),
                    toPath: to.to_string_lossy().to_string(),
                    date: iso_ms(*m),
                });
            } else {
                failed += 1;
            }
        }
        if failed > 0 { extra_note = format!("; не удалось: {failed}"); }
        set_run_state(conn, rule_id, "running", 85);
    }

    let action_word = if is_zip {
        if keep_originals { "Сжато" } else { "Сжато и удалены оригиналы" }
    } else {
        match action {
            "keep" => "Скопировано",
            "delete" => "Скопировано и удалены оригиналы",
            _ => "Перемещено",
        }
    };
    let dest_word = if is_zip {
        zip_rel.clone()
    } else {
        dir.strip_prefix(dst_path).ok().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| dir.to_string_lossy().to_string())
    };
    let mut result_text = format!("{}: {} файлов ({}) → {}", action_word, moved.len(), fmt_size(moved_bytes), dest_word);
    if !extra_note.is_empty() { result_text.push_str(&extra_note); }
    let ret_base = if is_zip { retention_base(tpl, src_path) } else { archive_name_prefix(tpl, src_path, &now) };
    let (ret_removed, ret_freed) = apply_retention(
        conn, &r.name, dst_path, &r.structure, &r.mode, &ret_base, &r.retention_mode, r.retention_value,
    );
    if ret_removed > 0 {
        result_text.push_str(&format!(" · удержание: удалено {} {}", ret_removed, plural_units(ret_removed)));
    }
    set_run_state(conn, rule_id, "running", 95);
    let elapsed = t0.elapsed().as_millis() as i64;
    let _ = conn.execute(
        "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2, runState='idle', runProgress=0 WHERE id=?3",
        params![now_ms(), result_text, rule_id],
    );
    let details = serde_json::json!({
        "rule": r.name, "moved": moved.len(), "bytes": moved_bytes, "failed": failed,
        "retentionRemoved": ret_removed, "retentionFreed": ret_freed,
    }).to_string();
    log_event(conn, "archive", if failed > 0 { "warning" } else { "info" }, &format!("Архивация «{}»: {result_text}", r.name), Some(&details));
    Some((moved.len() as i64, moved_bytes, elapsed, moved, ret_removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;
    use rusqlite::Connection;

    /// Минимальная схема для тестов (реальная создаётся в db.rs + optional-ALTER).
    fn arch_schema(conn: &Connection) {
        conn.execute_batch(
            "CREATE TABLE ArchiveRule (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, sourcePath TEXT NOT NULL, targetPath TEXT NOT NULL,
                fileTypes TEXT NOT NULL DEFAULT '*', dateSource TEXT NOT NULL DEFAULT 'created', intervalHours INTEGER,
                enabled INTEGER NOT NULL DEFAULT 1, lastRunAt INTEGER, lastRunResult TEXT, createdAt INTEGER NOT NULL,
                scheduleDays TEXT NOT NULL DEFAULT '[]', scheduleTime TEXT, triggerType TEXT NOT NULL DEFAULT 'schedule',
                deviceKey TEXT NOT NULL DEFAULT '', originalAction TEXT NOT NULL DEFAULT 'move',
                archiveMode TEXT NOT NULL DEFAULT 'plain', structure TEXT NOT NULL DEFAULT 'ymd',
                archiveName TEXT NOT NULL DEFAULT '', zipLevel INTEGER NOT NULL DEFAULT 6,
                retentionMode TEXT NOT NULL DEFAULT 'none', retentionValue INTEGER NOT NULL DEFAULT 0,
                compressFormat TEXT NOT NULL DEFAULT 'zip',
                quietStart TEXT NOT NULL DEFAULT '', quietEnd TEXT NOT NULL DEFAULT '',
                minFreeMB INTEGER NOT NULL DEFAULT 0, versioning INTEGER NOT NULL DEFAULT 0,
                versionKeepMode TEXT NOT NULL DEFAULT 'count', versionKeepValue INTEGER NOT NULL DEFAULT 10,
                runState TEXT NOT NULL DEFAULT 'idle', runProgress INTEGER NOT NULL DEFAULT 0,
                versionSource TEXT NOT NULL DEFAULT '', versionTrigger TEXT NOT NULL DEFAULT 'schedule'
            );
            CREATE TABLE EventLog (id TEXT PRIMARY KEY, category TEXT NOT NULL, severity TEXT NOT NULL, message TEXT NOT NULL, details TEXT, createdAt INTEGER NOT NULL);",
        )
        .unwrap();
    }

    #[test]
    fn list_candidates_filters_by_type() {
        let dir = testkit::tmp_dir("archive-cands");
        std::fs::write(dir.join("a.tmp"), vec![1u8; 10]).unwrap();
        std::fs::write(dir.join("b.log"), vec![2u8; 20]).unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("c.tmp"), vec![3u8; 30]).unwrap();
        // "*.tmp" → только .tmp (включая подкаталог)
        let cands = list_candidates(&dir, "*.tmp");
        assert_eq!(cands.len(), 2);
        assert!(cands.iter().all(|(p, _, _)| p.extension().map(|e| e == "tmp").unwrap_or(false)));
        // голое расширение без точки — тоже фильтр
        assert_eq!(list_candidates(&dir, "tmp").len(), 2);
        // "*" → все три файла
        assert_eq!(list_candidates(&dir, "*").len(), 3);
        // размер корректен
        let a = cands.iter().find(|(p, _, _)| p.file_name().unwrap().to_string_lossy() == "a.tmp").unwrap();
        assert_eq!(a.1, 10);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn iso_ms_rfc3339() {
        assert_eq!(iso_ms(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso_ms(i64::MAX), ""); // вне диапазона → пусто
    }

    #[test]
    fn fmt_size_gb_mb() {
        assert_eq!(fmt_size(GB), "1.0 ГБ");
        assert_eq!(fmt_size(GB * 3 / 2), "1.5 ГБ");
        assert_eq!(fmt_size(MB), "1 МБ");
        assert_eq!(fmt_size(MB * 3), "3 МБ");
        assert_eq!(fmt_size(0), "0 МБ");
        assert_eq!(fmt_size(MB / 4), "0 МБ"); // 0.25 → round 0
    }

    #[test]
    fn structure_building() {
        // нормализация: мусор отбрасывается, порядок сохраняется как задан
        assert_eq!(normalize_structure("dym!"), "dym");
        assert_eq!(normalize_structure("hmdy"), "hmdy");
        assert_eq!(normalize_structure("ymyh!y"), "ymh");
        assert_eq!(normalize_structure(""), "");
        assert_eq!(structure_label("ymd"), "Год\\Месяц\\День");
        assert_eq!(structure_label("dmy"), "День\\Месяц\\Год");
        assert_eq!(structure_label("yh"), "Год\\Час");
        assert_eq!(structure_label("y"), "Год");
        assert_eq!(structure_label(""), "без вложенных папок");

        let now = chrono::Local::now();
        let base = PathBuf::from("X:\\Archive");
        let full = structure_dir(&base, "ymd", &now);
        assert!(full.starts_with(&base));
        assert_eq!(full.components().count() - base.components().count(), 3);
        // произвольный порядок уровней + час
        let dmh = structure_dir(&base, "dmh", &now);
        assert_eq!(dmh.components().count() - base.components().count(), 3);
        let parts: Vec<String> = dmh
            .components()
            .skip(base.components().count())
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        assert_eq!(parts[0], now.format("%d").to_string());
        assert_eq!(parts[1], now.format("%m").to_string());
        assert_eq!(parts[2], now.format("%H").to_string());
        assert_eq!(structure_dir(&base, "y", &now).components().count() - base.components().count(), 1);
        assert_eq!(structure_dir(&base, "", &now), base);
        assert_eq!(structure_depth("ymd"), 3);
        assert_eq!(structure_depth("h"), 1);
        assert_eq!(structure_depth(""), 0);
    }

    #[test]
    fn safe_archive_name_strips_forbidden() {
        assert_eq!(safe_archive_name("отчёт:2026"), "отчёт 2026");
        assert_eq!(safe_archive_name("a/b\\c"), "a b c");
        assert_eq!(safe_archive_name("  "), "archive");
        assert_eq!(safe_archive_name("backup"), "backup");
    }

    #[test]
    fn retention_by_count_keeps_newest() {
        let dir = testkit::tmp_dir("archive-retention");
        let conn = Connection::open_in_memory().unwrap();
        arch_schema(&conn);
        // пять дневных папок с файлами (mtime растёт с паузами)
        for i in 0..5 {
            let d = dir.join("2026").join("12").join(format!("{:02}", 20 + i));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("f.txt"), vec![0u8; 100]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let units = retention_units(&dir, "ymd", "plain", "");
        assert_eq!(units.len(), 5);
        let (removed, freed) = apply_retention(&conn, "тест", &dir, "ymd", "plain", "", "count", 2);
        assert_eq!(removed, 3);
        assert!(freed >= 300);
        let left = retention_units(&dir, "ymd", "plain", "").len();
        assert_eq!(left, 2); // остались две новейшие дневные папки
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retention_skips_flat_plain() {
        let dir = testkit::tmp_dir("archive-retention-flat");
        let conn = Connection::open_in_memory().unwrap();
        arch_schema(&conn);
        std::fs::write(dir.join("keep.txt"), b"data").unwrap();
        let (removed, _) = apply_retention(&conn, "тест", &dir, "", "plain", "", "count", 1);
        assert_eq!(removed, 0); // плоский режим — не трогаем чужие файлы
        assert!(dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_run_moves_files_into_archive() {
        let dir = testkit::tmp_dir("archive-zip");
        let src = dir.join("src");
        let dst = dir.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), b"hello").unwrap();
        std::fs::write(src.join("b.log"), b"world world").unwrap();
        let conn = Connection::open_in_memory().unwrap();
        arch_schema(&conn);
        let _ = conn.execute(
            "INSERT INTO ArchiveRule(id,name,sourcePath,targetPath,fileTypes,dateSource,intervalHours,enabled,createdAt,originalAction,archiveMode,structure,archiveName,zipLevel) \
             VALUES('r1','тест',?1,?2,'*','created',24,1,0,'move','zip','ymd','daily',6)",
            params![src.to_string_lossy().to_string(), dst.to_string_lossy().to_string()],
        );
        let (count, bytes, _ms, files, retention) = archive_run(&conn, "r1").unwrap();
        assert_eq!(count, 2);
        assert!((5..=16).contains(&bytes), "bytes={bytes}"); // сжатые 5+11 байт, точный размер зависит от deflate
        assert_eq!(retention, 0);
        // оригиналы удалены (перемещение), архив на месте
        assert!(!src.join("a.txt").exists());
        let now = chrono::Local::now();
        let zip_path = structure_dir(&dst, "ymd", &now).join("daily.zip");
        assert!(zip_path.exists());
        assert_eq!(files.iter().filter(|f| f.toPath == zip_path.to_string_lossy()).count(), 2);
        // повторный запуск поверх того же архива — перезапись без ошибки
        std::fs::write(src.join("c.txt"), b"third").unwrap();
        let (count2, _, _, _, _) = archive_run(&conn, "r1").unwrap();
        assert_eq!(count2, 1);
        assert!(zip_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn live_plain_preserves_structure_and_copy_semantics() {
        let dir = testkit::tmp_dir("archive-live");
        let src = dir.join("src");
        let dst = dir.join("dst");
        std::fs::create_dir_all(src.join("sub\\deep")).unwrap();
        std::fs::write(src.join("root.txt"), b"root").unwrap();
        std::fs::write(src.join("sub\\deep\\x.txt"), b"deep").unwrap();
        std::fs::write(src.join("sub\\root.txt"), b"shadow").unwrap();
        let conn = Connection::open_in_memory().unwrap();
        arch_schema(&conn);
        let _ = conn.execute(
            "INSERT INTO ArchiveRule(id,name,sourcePath,targetPath,fileTypes,dateSource,intervalHours,enabled,createdAt,originalAction,archiveMode,structure,archiveName,zipLevel) \
             VALUES('r1','live',?1,?2,'*','moved',24,1,0,'keep','plain','ymd','x',6)",
            params![src.to_string_lossy().to_string(), dst.to_string_lossy().to_string()],
        );
        let (count, _, _, files, _) = archive_run(&conn, "r1").unwrap();
        assert_eq!(count, 3);
        assert!(src.join("sub\\deep\\x.txt").exists(), "copy keeps source");
        let now = chrono::Local::now();
        let base = structure_dir(&dst, "ymd", &now);
        assert!(base.join("root.txt").exists());
        assert!(base.join("sub\\root.txt").exists());
        assert!(base.join("sub\\deep\\x.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

}
