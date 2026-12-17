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
    /// суммарные размеры по типам файлов (расширениям) — для сегментированной
    /// полосы занятости; отсортированы по размеру, не больше 32 записей
    pub ext_stats: Vec<ExtStat>,
}

/// Размер и число файлов одного расширения (нижний регистр, без точки).
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtStat {
    /// расширение без точки («dll»); пустая строка — файлы без расширения
    pub ext: String,
    /// суммарный размер, байт
    pub bytes: i64,
    /// число файлов
    pub files: i64,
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
/// Отмена, запрошенная ДО того, как анализ тома зарегистрировал свой флаг (target → момент запроса):
/// scan_space снимает запись в самом начале, иначе «Отменить» терялся бы.
static SPACE_CANCEL_EARLY: Mutex<Option<std::collections::HashMap<String, std::time::Instant>>> = Mutex::new(None);

/// Частичный срез идущего анализа: окно открывается сразу и показывает структуру,
/// а размеры появляются в дереве вживую, по мере обхода (ключ — target тома).
#[derive(Clone)]
pub struct SpacePartial {
    pub dirs: Vec<DirStat>,
    pub files: i64,
    pub bytes: i64,
}
static SPACE_PARTIAL: Mutex<Option<std::collections::HashMap<String, SpacePartial>>> = Mutex::new(None);

/// Снимок частичных размеров для /api/space/browse; None — анализ не идёт и кэша нет.
pub fn space_partial_get(target: &str) -> Option<SpacePartial> {
    SPACE_PARTIAL
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|m| m.get(target).cloned())
}

fn space_partial_clear(target: &str) {
    if let Some(m) = SPACE_PARTIAL.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        m.remove(target);
    }
}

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
    let registered = {
        let m = SPACE_CANCEL.lock().unwrap_or_else(|p| p.into_inner());
        match m.as_ref().and_then(|m| m.get(target)) {
            Some(f) => {
                f.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    };
    if !registered {
        // анализ ещё не успел зарегистрировать свой флаг — запомним просьбу, он снимет её в начале
        SPACE_CANCEL_EARLY
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_or_insert_with(std::collections::HashMap::new)
            .insert(target.to_string(), std::time::Instant::now());
    }
}

fn space_progress_clear(target: &str) {
    SPACE_PROGRESS.lock().unwrap_or_else(|p| p.into_inner()).as_mut().map(|m| m.remove(target));
    SPACE_CANCEL.lock().unwrap_or_else(|p| p.into_inner()).as_mut().map(|m| m.remove(target));
    SPACE_CANCEL_EARLY.lock().unwrap_or_else(|p| p.into_inner()).as_mut().map(|m| m.remove(target));
}

/// Полный обход тома: агрегирует размер и число файлов по каждой папке
/// (включая промежуточных предков). Служебные каталоги Windows пропускаются.
/// Ход обхода публикуется в SPACE_PROGRESS (~каждые 150 мс), отмена — через
/// SPACE_CANCEL: остановка возвращает частичный результат с cancelled=true.
pub fn scan_space(disk: &RealDisk) -> SpaceScan {
    let t0 = std::time::Instant::now();
    let root = PathBuf::from(&disk.target);
    let mut agg: std::collections::HashMap<String, (i64, i64)> = std::collections::HashMap::new();
    let mut exts: std::collections::HashMap<String, (i64, i64)> = std::collections::HashMap::new();
    let mut files = 0i64;
    let mut scanned_bytes = 0i64;
    let used = (disk.total_bytes - disk.free_bytes).max(1);
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    // «Отменить» могли нажать раньше, чем обход зарегистрировал свой флаг, — уважаем эту просьбу
    // (свежую: старше 10 с записи не считаем, чтобы не отменять следующий скан)
    {
        let mut early = SPACE_CANCEL_EARLY.lock().unwrap_or_else(|p| p.into_inner());
        let fresh = early
            .as_mut()
            .and_then(|s| s.remove(&disk.target))
            .map_or(false, |at| at.elapsed() < std::time::Duration::from_secs(10));
        cancel.store(fresh, Ordering::Relaxed);
    }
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
    // отмена, пришедшая до регистрации флага (ранний «Отменить»): обход даже не начинается;
    // отмена, пришедшая после того как обход завершился сам, готовый результат не помечает
    let mut cancelled = cancel.load(Ordering::Relaxed);
    let mut last_tick = std::time::Instant::now();
    let mut last_partial = std::time::Instant::now();
    for e in WalkDir::new(&root)
        .into_iter()
        .filter_entry(|e| !skip_name(e))
        .filter_map(|e| e.ok())
    {
        if cancelled {
            break;
        }
        if !e.file_type().is_file() {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let sz = md.len() as i64;
        files += 1;
        scanned_bytes += sz;
        // типы файлов для сегментированной полосы занятости (#space-usage-bar)
        {
            let name = e.file_name().to_string_lossy().to_lowercase();
            // расширение без точки; пустая строка — файлы без расширения;
            // хвост «.tar.gz» учитывается по последнему расширению («gz»)
            let ext = match name.rsplit_once('.') {
                Some((_, x)) if !x.is_empty() && x.len() <= 16 && x.chars().all(|c| c.is_ascii_alphanumeric()) => x.to_string(),
                _ => String::new(),
            };
            let ee = exts.entry(ext).or_insert((0, 0));
            ee.0 += sz;
            ee.1 += 1;
        }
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
            drop(m);
            // раз в секунду отдаём накопленные размеры в «живое» дерево (/browse читает их,
            // пока полный результат ещё не готов) — пользователь видит, как растут цифры
            if last_partial.elapsed().as_millis() >= 1000 {
                last_partial = std::time::Instant::now();
                let mut dirs: Vec<DirStat> = agg
                    .iter()
                    .map(|(p, (s, f))| DirStat { p: p.clone(), s: *s, f: *f })
                    .collect();
                dirs.sort_by(|a, b| a.p.cmp(&b.p));
                SPACE_PARTIAL
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get_or_insert_with(std::collections::HashMap::new)
                    .insert(disk.target.clone(), SpacePartial { dirs, files, bytes: scanned_bytes });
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
    space_partial_clear(&disk.target);
    let mut dirs: Vec<DirStat> = agg
        .into_iter()
        .map(|(p, (s, f))| DirStat { p, s, f })
        .collect();
    dirs.sort_by(|a, b| a.p.cmp(&b.p));
    // типы файлов: крупные сверху, не больше 32 записей — остальное фронтенд
    // сложит в «Прочее»
    let mut ext_stats: Vec<ExtStat> = exts
        .into_iter()
        .map(|(ext, (bytes, files))| ExtStat { ext, bytes, files })
        .collect();
    ext_stats.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.ext.cmp(&b.ext)));
    ext_stats.truncate(32);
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
        ext_stats,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;

    // ───────────── parent_of ─────────────

    #[test]
    fn parent_of_units() {
        assert_eq!(parent_of(r"C:\a\b"), Some(r"C:\a".to_string()));
        assert_eq!(parent_of(r"D:\x\y\z"), Some(r"D:\x\y".to_string()));
        assert_eq!(parent_of(r"C:\a"), Some(r"C:\".to_string()));
        assert_eq!(parent_of(r"C:\"), None); // корень тома
        assert_eq!(parent_of(r"C:"), None);
        assert_eq!(parent_of(""), None);
        assert_eq!(parent_of("abc"), None); // без обратного слэша
    }

    // ───────────── space_children ─────────────

    #[test]
    fn space_children_filters_direct_dirs() {
        let scan = SpaceScan {
            disk_id: "d".into(),
            target: r"C:\".into(),
            dirs: vec![
                DirStat { p: r"C:\".into(), s: 30, f: 3 },
                DirStat { p: r"C:\a".into(), s: 10, f: 1 },
                DirStat { p: r"C:\a\b".into(), s: 5, f: 1 },
                DirStat { p: r"C:\b".into(), s: 20, f: 1 },
            ],
            files: 3,
            total_bytes: 100,
            free_bytes: 50,
            duration_ms: 5,
            scanned_at: 0,
            cancelled: false,
            ext_stats: Vec::new(),
        };
        let kids = space_children(&scan, r"C:\");
        assert_eq!(kids.len(), 2);
        assert!(kids.iter().any(|d| d.p == r"C:\a"));
        assert!(kids.iter().any(|d| d.p == r"C:\b"));
        let deep = space_children(&scan, r"C:\a");
        assert_eq!(deep.len(), 1);
        assert_eq!(deep[0].p, r"C:\a\b");
        assert!(space_children(&scan, r"C:\nope").is_empty());
    }

    // ───────────── scan_space ─────────────

    #[test]
    fn scan_space_aggregates_ancestors() {
        let tree = testkit::tmp_dir("space-scan");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::write(tree.join("top.dat"), vec![1u8; 100]).unwrap();
        std::fs::write(tree.join("sub").join("inner.dat"), vec![2u8; 250]).unwrap();
        // служебный каталог пропускается целиком (вместе с содержимым)
        std::fs::create_dir_all(tree.join("$Recycle.Bin")).unwrap();
        std::fs::write(tree.join("$Recycle.Bin").join("x.dat"), vec![3u8; 999]).unwrap();

        let disk = testkit::fake_disk("s1", "S:", &tree.to_string_lossy(), "local");
        let target = tree.to_string_lossy().to_string();
        let scan = scan_space(&disk);

        assert!(!scan.cancelled);
        assert_eq!(scan.disk_id, "s1");
        assert_eq!(scan.target, target);
        assert_eq!(scan.files, 2); // файл в $Recycle.Bin не учтён
        assert_eq!(scan.total_bytes, disk.total_bytes);
        assert_eq!(scan.free_bytes, disk.free_bytes);
        assert!(scan.scanned_at > 0);

        // корень агрегирует всё содержимое
        let root = scan.dirs.iter().find(|d| d.p == target).expect("корень в dirs");
        assert_eq!(root.f, 2);
        assert_eq!(root.s, 350);
        // промежуточная папка — только своё содержимое
        let sub = scan
            .dirs
            .iter()
            .find(|d| d.p == tree.join("sub").to_string_lossy().to_string())
            .expect("sub в dirs");
        assert_eq!(sub.f, 1);
        assert_eq!(sub.s, 250);
        // dirs отсортированы по пути
        for w in scan.dirs.windows(2) {
            assert!(w[0].p <= w[1].p);
        }
        // служебный каталог отсутствует, прогресс очищен
        assert!(!scan.dirs.iter().any(|d| d.p.contains("$Recycle.Bin")));
        assert!(space_progress_get(&target).is_none());
    }

    #[test]
    fn scan_space_cancel_tolerant() {
        // отмена во время обхода: результат частичный ИЛИ успев завершиться —
        // проверяем инварианты, а не точный момент отмены
        let tree = testkit::tmp_dir("space-cancel");
        for i in 0..8_000 {
            std::fs::write(tree.join(format!("f{i:05}.dat")), vec![0u8; 1024]).unwrap();
        }
        let disk = testkit::fake_disk("sc", "SC:", &tree.to_string_lossy(), "local");
        let target = tree.to_string_lossy().to_string();
        let handle = {
            let t = target.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(40));
                space_cancel(&t);
            })
        };
        let scan = scan_space(&disk);
        handle.join().unwrap();
        assert!(scan.files <= 8_000);
        if scan.cancelled {
            assert!(scan.files < 8_000); // частичный результат
        }
        // прогресс и флаг отмены очищены в любом случае
        assert!(space_progress_get(&target).is_none());
    }

    #[test]
    fn early_cancel_is_honoured_by_next_scan() {
        // «Отменить» нажали до регистрации флага скана — просьба не теряется
        let dir = crate::db::testkit::tmp_dir("space-early-cancel");
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.to_str().unwrap().to_string();
        let disk = crate::db::testkit::fake_disk("early-cancel-disk", "Q:", &target, "local");
        space_cancel(&disk.target);
        let scan = scan_space(&disk);
        assert!(scan.cancelled);
        assert_eq!(scan.files, 0);
        space_progress_clear(&disk.target);
    }

    #[test]
    fn space_cancel_unknown_target_no_panic() {
        space_cancel("no-such-target-xyz");
        assert!(space_progress_get("no-such-target-xyz").is_none());
    }

    // ───────────── удаление ─────────────

    #[test]
    fn delete_paths_permanent_mixed() {
        let tree = testkit::tmp_dir("space-delete");
        std::fs::write(tree.join("a.dat"), vec![7u8; 70]).unwrap();
        std::fs::create_dir_all(tree.join("dir")).unwrap();
        std::fs::write(tree.join("dir").join("b.dat"), vec![8u8; 80]).unwrap();
        let missing = tree.join("nope.dat").to_string_lossy().to_string();
        let paths: Vec<String> = vec![
            tree.join("a.dat").to_string_lossy().to_string(),
            tree.join("dir").to_string_lossy().to_string(), // каталог с содержимым
            missing.clone(),
        ];
        let (ok, freed, errs) = delete_paths_permanent(&paths);
        assert_eq!(ok, 2);
        assert!(freed >= 70); // байты файла учтены; каталог — метаданные
        assert_eq!(errs, vec![missing]);
        assert!(!tree.join("a.dat").exists());
        assert!(!tree.join("dir").exists()); // remove_dir_all рекурсивно
    }

    #[test]
    fn delete_files_only_regular_files() {
        let tree = testkit::tmp_dir("space-del-files");
        std::fs::write(tree.join("a.dat"), vec![1u8; 12]).unwrap();
        std::fs::create_dir_all(tree.join("dir")).unwrap();
        let freed = delete_files(&[
            tree.join("a.dat").to_string_lossy().to_string(),
            tree.join("dir").to_string_lossy().to_string(), // каталог не удаляется
            tree.join("nope").to_string_lossy().to_string(), // отсутствующий пропущен
        ]);
        assert_eq!(freed, 12);
        assert!(!tree.join("a.dat").exists());
        assert!(tree.join("dir").exists());
    }

    #[test]
    fn recycle_paths_empty_list_is_false() {
        // пустой список — штатный отказ без обращения к shell
        assert!(!recycle_paths(&[]));
    }
}
