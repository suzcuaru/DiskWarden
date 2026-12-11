// Анализ места на томе (как WinDirStat): полный обход с прогрессом и отменой,
// ленивые дети папки, удаление (в корзину средствами shell / навсегда).

use crate::db::now_ms;
use crate::dto::RealDisk;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use walkdir::WalkDir;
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
