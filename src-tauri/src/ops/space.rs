// Анализ места на томе (как WinDirStat): полный обход с прогрессом и отменой,
// ленивые дети папки, удаление (в корзину средствами shell / навсегда).

use crate::db::now_ms;
use crate::dto::RealDisk;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Mutex;
use walkdir::WalkDir;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct DirStat {
    /// полный путь папки («C:\Users\x»)
    pub p: String,
    /// суммарный размер содержимого, байт
    pub s: i64,
    /// файлов внутри (рекурсивно)
    pub f: i64,
    /// категории типов файлов, встречающихся где-либо в поддереве (id из space_cats)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cats: Vec<String>,
    /// ИИ-метка: system|junk|user (модель из пака; может отсутствовать)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// подпись категории на языке интерфейса (от модели)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_cat: Option<String>,
    /// время изменения папки (unix ms; 0 — неизвестно)
    #[serde(default)]
    pub m: i64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, serde::Serialize, serde::Deserialize)]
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
#[allow(dead_code)]
    pub files: i64,
#[allow(dead_code)]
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

/// Общее состояние параллельного обхода: воркеры сливают прямые суммы своих
/// папок под мьютексом, счётчики файлов/байт — атомарно.
struct ScanShared {
    agg: Mutex<std::collections::HashMap<String, (i64, i64)>>,
    exts: Mutex<std::collections::HashMap<String, (i64, i64)>>,
    /// биты категорий прямых файлов по папкам (ключ — путь папки)
    dircats: Mutex<std::collections::HashMap<String, u64>>,
    /// время изменения папок (ключ — путь в нижнем регистре, unix ms)
    dir_m: Mutex<std::collections::HashMap<String, i64>>,
    files: AtomicI64,
    bytes: AtomicI64,
    last_dir: Mutex<String>,
    observed: AtomicBool,
    /// пауза после каждого 150-мс витка обхода (0 — без ограничений):
    /// фоновый/авто-анализ работает с duty-cycle, чтобы не грузить слабые ПК
    throttle_ms: u64,
}

/// Расширение файла без точки (нижний регистр); пустая строка — без расширения.
fn ext_key(name_lower: &str) -> String {
    match name_lower.rsplit_once('.') {
        Some((_, x)) if !x.is_empty() && x.len() <= 16 && x.chars().all(|c| c.is_ascii_alphanumeric()) => x.to_string(),
        _ => String::new(),
    }
}

/// Служебные каталоги Windows не обходим: корзина и метаданные тома.
fn is_service_dir(e: &walkdir::DirEntry) -> bool {
    if e.file_type().is_dir() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n == "$recycle.bin" || n == "system volume information"
    } else {
        false
    }
}

/// Слить локальные суммы воркера в общие карты (последний накопленный путь —
/// для прогресс-строки).
fn flush_local(
    agg: &mut std::collections::HashMap<String, (i64, i64)>,
    exts: &mut std::collections::HashMap<String, (i64, i64)>,
    dircats: &mut std::collections::HashMap<String, u64>,
    dir_m: &mut std::collections::HashMap<String, i64>,
    shared: &ScanShared,
    last_dir: &str,
) {
    if !last_dir.is_empty() {
        *shared.last_dir.lock().unwrap_or_else(|p| p.into_inner()) = last_dir.to_string();
    }
    if agg.is_empty() && exts.is_empty() && dircats.is_empty() && dir_m.is_empty() {
        return;
    }
    {
        let mut dst = shared.agg.lock().unwrap_or_else(|p| p.into_inner());
        for (k, v) in agg.drain() {
            let e = dst.entry(k).or_insert((0, 0));
            e.0 += v.0;
            e.1 += v.1;
        }
    }
    {
        let mut dst = shared.exts.lock().unwrap_or_else(|p| p.into_inner());
        for (k, v) in exts.drain() {
            let e = dst.entry(k).or_insert((0, 0));
            e.0 += v.0;
            e.1 += v.1;
        }
    }
    {
        let mut dst = shared.dircats.lock().unwrap_or_else(|p| p.into_inner());
        for (k, v) in dircats.drain() {
            *dst.entry(k).or_insert(0) |= v;
        }
    }
    if !dir_m.is_empty() {
        let mut dst = shared.dir_m.lock().unwrap_or_else(|p| p.into_inner());
        for (k, v) in dir_m.drain() {
            dst.insert(k, v);
        }
    }
}

/// Обход своей «кусок»-порции верхнеуровневых папок: каждый файл учитывается
/// в его непосредственной папке (локально) и в расширениях; отмена/слив —
/// не чаще раза в 150 мс.
fn walk_chunk(tops: &[PathBuf], shared: &ScanShared, cancel: &std::sync::Arc<AtomicBool>) {
    let mut agg: std::collections::HashMap<String, (i64, i64)> = std::collections::HashMap::new();
    let mut exts: std::collections::HashMap<String, (i64, i64)> = std::collections::HashMap::new();
    let mut dircats: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut dir_m: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    let mut last_dir = String::new();
    let mut last_tick = std::time::Instant::now();
    'tops: for top in tops {
        for e in WalkDir::new(top)
            .into_iter()
            .filter_entry(|e| !is_service_dir(e))
            .filter_map(|e| e.ok())
        {
            if e.file_type().is_dir() {
                if let Ok(md) = e.metadata() {
                    if let Ok(t) = md.modified() {
                        if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
                            dir_m.insert(e.path().to_string_lossy().to_lowercase(), d.as_millis() as i64);
                        }
                    }
                }
                continue;
            }
            if !e.file_type().is_file() {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            let sz = md.len() as i64;
            shared.files.fetch_add(1, Ordering::Relaxed);
            shared.bytes.fetch_add(sz, Ordering::Relaxed);
            let Some(dir) = e.path().parent() else { continue };
            let dir = dir.to_string_lossy().to_string();
            let ent = agg.entry(dir.clone()).or_insert((0, 0));
            ent.0 += sz;
            ent.1 += 1;
            last_dir = dir.clone();
            let name = e.file_name().to_string_lossy().to_lowercase();
            let ek = ext_key(&name);
            let ee = exts.entry(ek.clone()).or_insert((0, 0));
            ee.0 += sz;
            ee.1 += 1;
            *dircats.entry(dir.clone()).or_insert(0) |= crate::space_cats::cat_bit(&ek);
            if last_tick.elapsed().as_millis() >= 150 {
                last_tick = std::time::Instant::now();
                if cancel.load(Ordering::Relaxed) {
                    shared.observed.store(true, Ordering::Relaxed);
                    break 'tops;
                }
                flush_local(&mut agg, &mut exts, &mut dircats, &mut dir_m, shared, &last_dir);
                // бережный режим: после каждого витка — пауза (дuty-cycle ≤ заданного % CPU)
                if shared.throttle_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(shared.throttle_ms));
                }
            }
        }
    }
    flush_local(&mut agg, &mut exts, &mut dircats, &mut dir_m, shared, &last_dir);
}

/// Сложить прямые суммы папок вверх по цепочке предков до корня тома —
/// семантика прежнего однопоточного обхода (каждая запись ровно один раз
/// в каждой папке-предке).
fn fs_mtime(p: &str) -> i64 {
    std::fs::metadata(p)
        .ok()
        .and_then(|md| md.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn propagate(
    direct: Vec<(String, (i64, i64))>,
    root_s: &str,
    dircats: &Mutex<std::collections::HashMap<String, u64>>,
    dir_m: &std::collections::HashMap<String, i64>,
) -> Vec<DirStat> {
    let mut out: std::collections::HashMap<String, (i64, i64)> = std::collections::HashMap::new();
    // биты категорий поддерева: от каждой папки с файлами — вверх до корня тома
    let direct_cats = dircats.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let mut sub: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for (dir, &b) in direct_cats.iter() {
        if b == 0 {
            continue;
        }
        let mut cur = dir.clone();
        loop {
            *sub.entry(cur.clone()).or_insert(0) |= b;
            let Some(par) = parent_of(&cur) else { break };
            if par == root_s {
                *sub.entry(par).or_insert(0) |= b;
                break;
            }
            cur = par;
        }
    }
    for (dir, (s, f)) in direct {
        let ent = out.entry(dir.clone()).or_insert((0, 0));
        ent.0 += s;
        ent.1 += f;
        let mut cur = dir;
        loop {
            let Some(par) = parent_of(&cur) else { break };
            let ent = out.entry(par.clone()).or_insert((0, 0));
            ent.0 += s;
            ent.1 += f;
            if par == root_s {
                break;
            }
            cur = par;
        }
    }
    out.into_iter()
        .map(|(p, (s, f))| DirStat {
            cats: crate::space_cats::cat_ids_of(sub.get(&p).copied().unwrap_or(0))
                .into_iter()
                .map(String::from)
                .collect(),
            tag: None,
            tag_cat: None,
            m: dir_m.get(&p.to_lowercase()).copied().unwrap_or_else(|| fs_mtime(&p)),
            p,
            s,
            f,
        })
        .collect()
}

/// Полный обход тома: агрегирует размер и число файлов по каждой папке
/// (включая промежуточных предков). Служебные каталоги Windows пропускаются.
/// Верхнеуровневые папки раскладываются по нескольким потокам (сеть — один),
/// ход обхода публикуется в SPACE_PROGRESS (~каждые 150 мс), отмена — через
/// SPACE_CANCEL: остановка возвращает частичный результат с cancelled=true.
/// Обычный (ручной) анализ: без ограничений, все воркеры.
pub fn scan_space(disk: &RealDisk) -> SpaceScan {
    scan_space_throttled(disk, 0, 0)
}

/// Фоновый/авто-анализ: throttle_ms — пауза после каждого 150-мс витка
/// (например 1350 мс ≈ 10% нагрузки одного ядра), workers_cap — 1 = один
/// поток (бережно к слабым ПК и ноутбукам).
pub fn scan_space_throttled(disk: &RealDisk, throttle_ms: u64, workers_cap: usize) -> SpaceScan {
    let t0 = std::time::Instant::now();
    let root = PathBuf::from(&disk.target);
    let used = (disk.total_bytes - disk.free_bytes).max(1);
    let shared = std::sync::Arc::new(ScanShared {
        agg: Mutex::new(std::collections::HashMap::new()),
        exts: Mutex::new(std::collections::HashMap::new()),
        dircats: Mutex::new(std::collections::HashMap::new()),
        dir_m: Mutex::new(std::collections::HashMap::new()),
        files: AtomicI64::new(0),
        bytes: AtomicI64::new(0),
        last_dir: Mutex::new(disk.target.clone()),
        observed: AtomicBool::new(false),
        throttle_ms,
    });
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
    // отмена, пришедшая до регистрации флага (ранний «Отменить»): обход даже не начинается;
    // отмена, пришедшая после того как обход завершился сам, готовый результат не помечает
    let mut cancelled = cancel.load(Ordering::Relaxed);
    // Верхний уровень читаем сами: папки раскладываем по потокам, корневые
    // файлы учитываем сразу (их немного — блокировки дёшевы).
    let mut tops: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = fs::read_dir(&root) {
        for e in rd.flatten() {
            if cancelled || cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            let Ok(ft) = e.file_type() else { continue };
            let n = e.file_name().to_string_lossy().to_lowercase();
            if ft.is_dir() {
                if n == "$recycle.bin" || n == "system volume information" {
                    continue;
                }
                tops.push(e.path());
            } else if ft.is_file() {
                let Ok(md) = e.metadata() else { continue };
                let sz = md.len() as i64;
                shared.files.fetch_add(1, Ordering::Relaxed);
                shared.bytes.fetch_add(sz, Ordering::Relaxed);
                {
                    let mut a = shared.agg.lock().unwrap_or_else(|p| p.into_inner());
                    let ent = a.entry(disk.target.clone()).or_insert((0, 0));
                    ent.0 += sz;
                    ent.1 += 1;
                }
                let mut x = shared.exts.lock().unwrap_or_else(|p| p.into_inner());
                let ee = x.entry(ext_key(&n)).or_insert((0, 0));
                ee.0 += sz;
                ee.1 += 1;
            }
        }
    }
    // Сеть — один поток (нагрузка на NAS не оправдана), локальный том —
    // до 8 воркеров по числу ядер.
    let workers = if workers_cap > 0 {
        workers_cap
    } else if disk.kind == "network" {
        1
    } else {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8).max(1)
    };
    tops.sort();
    let mut buckets: Vec<Vec<PathBuf>> = (0..workers).map(|_| Vec::new()).collect();
    for (i, t) in tops.into_iter().enumerate() {
        buckets[i % workers].push(t);
    }
    let mut handles = Vec::with_capacity(buckets.len());
    for b in buckets {
        // spawn может упасть при нехватке commit-памяти (os error 1455) —
        // паника здесь валила весь процесс (panic=abort в release).
        // Нет памяти под поток — считаем bucket в текущем потоке.
        let b = std::sync::Arc::new(b);
        let bb = std::sync::Arc::clone(&b);
        let sh2 = std::sync::Arc::clone(&shared);
        let ca2 = std::sync::Arc::clone(&cancel);
        match std::thread::Builder::new().spawn(move || walk_chunk(&bb, &sh2, &ca2)) {
            Ok(h) => handles.push(h),
            Err(_) => walk_chunk(&b, &shared, &cancel),
        }
    }
    // Пока воркеры трудятся — публикуем прогресс и «живой» частичный срез
    let mut last_tick = std::time::Instant::now();
    let mut last_partial = std::time::Instant::now();
    while handles.iter().any(|h| !h.is_finished()) {
        std::thread::sleep(std::time::Duration::from_millis(10));
        if last_tick.elapsed().as_millis() < 150 {
            continue;
        }
        last_tick = std::time::Instant::now();
        let seen_files = shared.files.load(Ordering::Relaxed);
        let seen_bytes = shared.bytes.load(Ordering::Relaxed);
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
        }
        let cur_path = shared.last_dir.lock().unwrap_or_else(|p| p.into_inner()).clone();
        {
            let mut m = SPACE_PROGRESS.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(p) = m.get_or_insert_with(std::collections::HashMap::new).get_mut(&disk.target) {
                p.files = seen_files;
                p.bytes = seen_bytes;
                p.path = cur_path;
                // по байтам относительно занятого объёма; пока не готово — не выше 99
                p.percent = (seen_bytes as f64 * 100.0 / used as f64).min(99.0);
            }
        }
        // раз в секунду отдаём накопленные размеры в «живое» дерево (/browse читает их,
        // пока полный результат ещё не готов) — пользователь видит, как растут цифры
        if last_partial.elapsed().as_millis() >= 1000 {
            last_partial = std::time::Instant::now();
            let direct: Vec<(String, (i64, i64))> = shared
                .agg
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .map(|(p, (s, f))| (p.clone(), (*s, *f)))
                .collect();
            let dm = shared.dir_m.lock().unwrap_or_else(|p| p.into_inner()).clone();
            let mut dirs = propagate(direct, &disk.target, &shared.dircats, &dm);
            dirs.sort_by(|a, b| a.p.cmp(&b.p));
            SPACE_PARTIAL
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_or_insert_with(std::collections::HashMap::new)
                .insert(disk.target.clone(), SpacePartial { dirs, files: seen_files, bytes: seen_bytes });
        }
    }
    for h in handles {
        let _ = h.join();
    }
    cancelled = cancelled || shared.observed.load(Ordering::Relaxed);
    let files = shared.files.load(Ordering::Relaxed);
    let scanned_bytes = shared.bytes.load(Ordering::Relaxed);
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
    let agg_map: std::collections::HashMap<String, (i64, i64)> =
        std::mem::take(&mut *shared.agg.lock().unwrap_or_else(|p| p.into_inner()));
    let dm = shared.dir_m.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let mut dirs = propagate(agg_map.into_iter().collect(), &disk.target, &shared.dircats, &dm);
    dirs.sort_by(|a, b| a.p.cmp(&b.p));
    // типы файлов: крупные сверху, не больше 32 записей — остальное фронтенд
    // сложит в «Прочее»
    let mut ext_stats: Vec<ExtStat> = std::mem::take(&mut *shared.exts.lock().unwrap_or_else(|p| p.into_inner()))
        .into_iter()
        .map(|(ext, (bytes, n))| ExtStat { ext, bytes, files: n })
        .collect();
    ext_stats.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.ext.cmp(&b.ext)));
    ext_stats.truncate(128);
    // ИИ-подписи папок: модель из пака помечает крупные папки (категория,
    // system|junk|user, подпись на языке интерфейса). Нет модели/выключено —
    // пропускается молча, анализ не меняется.
    if !cancelled && !dirs.is_empty() {
        let lconn = crate::db::open();
        if crate::ops::llm::enabled(&lconn) {
            let mut names: Vec<(String, i64)> = dirs.iter().map(|d| (d.p.clone(), d.s)).collect();
            names.sort_by(|a, b| b.1.cmp(&a.1));
            names.truncate(crate::ops::llm::MAX_NAMES);
            let tags = crate::ops::llm::classify_dir_names(&lconn, &names);
            for d in dirs.iter_mut() {
                if let Some((cat, tag, label)) = tags.get(&d.p.to_lowercase()) {
                    d.tag = Some(tag.clone());
                    d.tag_cat = Some(label.clone());
                    if cat != "other" && !d.cats.iter().any(|c| c == cat) {
                        d.cats.push(cat.clone());
                    }
                }
            }
        }
    }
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
/// Статистика расширений выбранной папки (рекурсивно) — редактор правил:
/// список «что лежит в папке» и оценка «сколько освободится».
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtsDirStat {
    pub total_bytes: i64,
    pub total_files: i64,
    /// обход остановлен по лимиту файлов — цифры занижены
    pub truncated: bool,
    pub duration_ms: i64,
    /// крупные расширения сверху, не больше 64 записей
    pub exts: Vec<ExtStat>,
}

/// Рекурсивный сбор расширений по папке (кэш анализа не трогается).
/// Лимит — 1 млн файлов, чтобы запрос из редактора правил не висел вечно.
pub fn exts_dir(root: &str) -> Result<ExtsDirStat, String> {
    let t0 = std::time::Instant::now();
    let pb = PathBuf::from(root);
    if !pb.is_dir() {
        return Err(format!("Папка не найдена: {root}"));
    }
    let mut exts: std::collections::HashMap<String, (i64, i64)> = std::collections::HashMap::new();
    let mut total_files = 0i64;
    let mut total_bytes = 0i64;
    let mut truncated = false;
    for e in WalkDir::new(&pb)
        .into_iter()
        .filter_entry(|e| !is_service_dir(e))
        .filter_map(|e| e.ok())
    {
        if !e.file_type().is_file() {
            continue;
        }
        if total_files >= 1_000_000 {
            truncated = true;
            break;
        }
        let Ok(md) = e.metadata() else { continue };
        let sz = md.len() as i64;
        total_files += 1;
        total_bytes += sz;
        let name = e.file_name().to_string_lossy().to_lowercase();
        let ee = exts.entry(ext_key(&name)).or_insert((0, 0));
        ee.0 += sz;
        ee.1 += 1;
    }
    let mut list: Vec<ExtStat> = exts
        .into_iter()
        .map(|(ext, (bytes, files))| ExtStat { ext, bytes, files })
        .collect();
    list.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.ext.cmp(&b.ext)));
    list.truncate(64);
    Ok(ExtsDirStat {
        total_bytes,
        total_files,
        truncated,
        duration_ms: t0.elapsed().as_millis() as i64,
        exts: list,
    })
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
#[allow(dead_code)] // резерв: прямое удаление без корзины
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
                DirStat { p: r"C:\".into(), s: 30, f: 3, cats: Vec::new(), tag: None, tag_cat: None, m: 0 },
                DirStat { p: r"C:\a".into(), s: 10, f: 1, cats: Vec::new(), tag: None, tag_cat: None, m: 0 },
                DirStat { p: r"C:\a\b".into(), s: 5, f: 1, cats: Vec::new(), tag: None, tag_cat: None, m: 0 },
                DirStat { p: r"C:\b".into(), s: 20, f: 1, cats: Vec::new(), tag: None, tag_cat: None, m: 0 },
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
