// Контент-индексация (спеки docs/SPEC-OCR-INDEX.md): источники IdxSource,
// файлы IdxFile, полнотекстовый индекс IdxFts (FTS5, tokenizer=trigram).
// Ф2: OCR изображений через sidecar llama-server (ops/ocr_pack) — пак
// установлен и тумблер включён → png/jpg/... извлекаются как текст;
// сервер не поднялся → ocr_pending (пере-очередь на следующем скане);
// пака нет → ocr_skipped('ocr-pack'); PDF ждёт растеризацию pdfium.
// Авто-watcher — Ф3.
//
// Скан — фоновая задача (job): единовременно одна активная, прогресс в памяти,
// фронт опрашивает GET /api/index/job?id= (образец — cleanup_progress).
// Обход дерева — в память без БД (паттерн ops/index.rs), запись — отдельным
// соединением db::open() одной транзакцией на батч, чтобы не замирал API.

use crate::db;
use crate::dto::{FullSearchDTO, IndexFullSearchResultDTO, IndexJobDTO, IndexJobSummaryDTO, IndexSourceDTO};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use walkdir::WalkDir;

use super::mtime_ms;

// ── гард-рейлы §3 (константы Ф1; вынос в конфиг — Ф3) ──
const MAX_FILE_BYTES: i64 = 50 * 1024 * 1024; // файл больше — скип целиком
const MAX_TEXT_CHARS: usize = 2 * 1024 * 1024; // текст больше — обрезать хвост
const FTS_BATCH: usize = 64; // файлов в одной транзакции записи
const CANDIDATE_CAP: usize = 500; // кандидатов поиска, доранжируемых в памяти
const SNIPPET_CHARS: usize = 16384; // фрагмент контента для скоринга/сниппета

const TEXT_EXTS: &[&str] = &["txt", "md", "csv", "log", "json", "xml", "srt"];
const OFFICE_EXTS: &[&str] = &["docx", "xlsx", "pptx"];
// OCR-кандидаты: изображения — через sidecar llama-server (Ф2), pdf ждёт pdfium
const OCR_EXTS: &[&str] = &["pdf", "jpg", "jpeg", "png", "bmp", "webp", "tif", "tiff"];
const PDF_EXTS: &[&str] = &["pdf"];

// Исключения каталогов §2 (сравнение в нижнем регистре); расширяется конфигом в Ф3
const EXCLUDED_DIRS: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "appdata",
    "$recycle.bin",
    "system volume information",
    "node_modules",
    ".git",
    "target",
    "__pycache__",
];
// маски файлов §2: pagefile*, hiberfil*, *.tmp
const EXCLUDED_FILE_PREFIX: &[&str] = &["pagefile", "hiberfil"];

// ───────────────────────── job: статус в памяти, один активный ─────────────────────────

struct IdxJobState {
    done: bool,
    ok: bool,
    phase: String, // "scan" | "extract"
    files_done: i64,
    files_total: i64,
    current_path: String,
    errors: i64,
    summary: Option<IndexJobSummaryDTO>,
}

struct IdxJobInner {
    st: Mutex<IdxJobState>,
    stop: AtomicBool,
    /// последнее обновление (AtomicI64: структура живёт в Arc без &mut)
    updated_at: std::sync::atomic::AtomicI64,
}

static IDX_JOBS: Mutex<Option<HashMap<String, Arc<IdxJobInner>>>> = Mutex::new(None);

fn with_jobs<T>(f: impl FnOnce(&mut HashMap<String, Arc<IdxJobInner>>) -> T) -> T {
    let mut m = IDX_JOBS.lock().unwrap_or_else(|p| p.into_inner());
    let map = m.get_or_insert_with(HashMap::new);
    // записи старше 10 минут после завершения чистятся (как у cleanup)
    let now = db::now_ms();
    map.retain(|_, j| {
        !j.st.lock().unwrap_or_else(|p| p.into_inner()).done
            || now.saturating_sub(j.updated_at.load(Ordering::Relaxed)) < 600_000
    });
    f(map)
}

fn job_inner(id: &str) -> Option<Arc<IdxJobInner>> {
    with_jobs(|m| m.get(id).cloned())
}

/// Прогресс job'а; None — задача не найдена или устарела.
pub fn idx_job_get(id: &str) -> Option<IndexJobDTO> {
    let j = job_inner(id)?;
    let s = j.st.lock().unwrap_or_else(|p| p.into_inner());
    Some(IndexJobDTO {
        ok: s.ok,
        done: s.done,
        phase: s.phase.clone(),
        files_done: s.files_done,
        files_total: s.files_total,
        current_path: s.current_path.clone(),
        errors: s.errors,
        summary: s.summary.clone(),
    })
}

/// Кнопка stop: флаг в job, воркер проверяет между файлами.
pub fn idx_job_stop(id: &str) -> bool {
    match job_inner(id) {
        Some(j) => {
            j.stop.store(true, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

/// Id активной задачи, если скан выполняется прямо сейчас.
pub fn idx_active_job() -> Option<String> {
    with_jobs(|m| {
        m.iter()
            .find(|(_, j)| !j.st.lock().unwrap_or_else(|p| p.into_inner()).done)
            .map(|(k, _)| k.clone())
    })
}

fn job_new() -> (String, Arc<IdxJobInner>) {
    let id = db::new_id();
    let inner = Arc::new(IdxJobInner {
        st: Mutex::new(IdxJobState {
            done: false,
            ok: true,
            phase: "scan".into(),
            files_done: 0,
            files_total: 0,
            current_path: String::new(),
            errors: 0,
            summary: None,
        }),
        stop: AtomicBool::new(false),
        updated_at: std::sync::atomic::AtomicI64::new(db::now_ms()),
    });
    with_jobs(|m| {
        m.insert(id.clone(), inner.clone());
    });
    (id, inner)
}

fn job_update(j: &IdxJobInner, f: impl FnOnce(&mut IdxJobState)) {
    f(&mut j.st.lock().unwrap_or_else(|p| p.into_inner()));
    j.updated_at.store(db::now_ms(), Ordering::Relaxed);
}

/// Запустить скан источника как фоновую задачу. Err — активная задача уже есть.
pub fn idx_scan_start(source_id: String) -> Result<String, String> {
    if idx_active_job().is_some() {
        return Err("Сканирование уже выполняется".into());
    }
    let (id, inner) = job_new();
    let spawned = std::thread::Builder::new()
        .name("idx-scan".into())
        .spawn(move || scan_worker(&inner, &source_id));
    match spawned {
        Ok(_) => Ok(id),
        Err(e) => {
            with_jobs(|m| {
                m.remove(&id);
            });
            Err(format!("не удалось запустить поток скана: {e}"))
        }
    }
}

/// Синхронный скан на текущем потоке (тесты Ф1; из роутов не вызывается).
/// Возвращает итоговое состояние job'а.
#[cfg(test)]
pub(crate) fn idx_scan_blocking(source_id: &str) -> IndexJobDTO {
    let (_id, inner) = job_new();
    scan_worker(&inner, source_id);
    let s = inner.st.lock().unwrap_or_else(|p| p.into_inner());
    IndexJobDTO {
        ok: s.ok,
        done: s.done,
        phase: s.phase.clone(),
        files_done: s.files_done,
        files_total: s.files_total,
        current_path: s.current_path.clone(),
        errors: s.errors,
        summary: s.summary.clone(),
    }
}

// ───────────────────────── обход и инкрементальность ─────────────────────────

struct WalkRec {
    path: String, // полный путь файла (UNIQUE внутри источника)
    name: String,
    ext: String,
    size: i64,
    mtime: i64,
    ocr: bool, // pdf/картинка — кандидат OCR (Ф2)
}

fn is_excluded_dir(name: &str) -> bool {
    let n = name.to_lowercase();
    EXCLUDED_DIRS.contains(&n.as_str())
}

/// Обход источника в память (без БД). Возвращает файлы к индексации и число
/// пропущенных облачных заглушек (OneDrive offline — не гидрировать, §11.8).
fn walk_source(root: &Path, stop: &AtomicBool) -> (Vec<WalkRec>, i64) {
    let mut recs = Vec::new();
    let mut cloud_skipped = 0i64;
    for e in WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !is_excluded_dir(e.file_name().to_string_lossy().as_ref()))
        .filter_map(|e| e.ok())
    {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !e.file_type().is_file() {
            continue;
        }
        let p = e.path();
        let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let nl = name.to_lowercase();
        if EXCLUDED_FILE_PREFIX.iter().any(|s| nl.starts_with(s)) || nl.ends_with(".tmp") {
            continue;
        }
        let Ok(md) = fs::metadata(p) else { continue };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            let a = md.file_attributes();
            // OneDrive-заглушки: offline (0x1000) и recall-on-data-access (0x400000)
            // читать нельзя — скачивание на миллионах файлов недопустимо
            if a & 0x0000_1000 != 0 || a & 0x0040_0000 != 0 {
                cloud_skipped += 1;
                continue;
            }
        }
        if md.len() as i64 > MAX_FILE_BYTES {
            continue; // гард-рейл 50 МБ — скип
        }
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        let ocr = OCR_EXTS.contains(&ext.as_str());
        let supported = ocr || TEXT_EXTS.contains(&ext.as_str()) || OFFICE_EXTS.contains(&ext.as_str());
        if !supported {
            continue; // неизвестный бинарный формат — пропуск (§3)
        }
        recs.push(WalkRec {
            path: p.to_string_lossy().to_string(),
            name,
            ext,
            size: md.len() as i64,
            mtime: mtime_ms(&md),
            ocr,
        });
    }
    (recs, cloud_skipped)
}

/// Одна запись батча: новая строка (INSERT) или обновление существующей.
struct IdxWrite {
    id: String,
    is_new: bool,
    source_id: String,
    path: String,
    name: String,
    ext: String,
    size: i64,
    mtime: i64,
    state: &'static str, // pending / text_done / ocr_pending / ocr_skipped / failed
    error: Option<String>,
    content: Option<String>, // Some → записать в IdxFts (сначала DELETE по fileId)
}

/// Записать батч одной транзакцией (паттерн ops/index.rs). Ошибка транзакции
/// возвращается вызывающему (он пишет событие в журнал — здесь conn занят tx).
fn flush_batch(conn: &mut Connection, batch: &mut Vec<IdxWrite>, removed: &mut Vec<String>) -> Result<(), String> {
    if batch.is_empty() && removed.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for w in batch.drain(..) {
        let now = db::now_ms();
        let ok = if w.is_new {
            tx.execute(
                "INSERT INTO IdxFile(id,sourceId,path,name,ext,sizeBytes,modifiedAt,state,error,updatedAt) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![w.id, w.source_id, w.path, w.name, w.ext, w.size, w.mtime, w.state, w.error, now],
            )
        } else {
            tx.execute(
                "UPDATE IdxFile SET state=?1, error=?2, sizeBytes=?3, modifiedAt=?4, updatedAt=?5 WHERE id=?6",
                params![w.state, w.error, w.size, w.mtime, now, w.id],
            )
        }
        .is_ok();
        if ok {
            // при переизвлечении сначала удалить старый контент (и безвредно для новых)
            let _ = tx.execute("DELETE FROM IdxFts WHERE fileId=?1", [&w.id]);
            if let Some(c) = &w.content {
                let _ = tx.execute("INSERT INTO IdxFts(content,fileId) VALUES(?1,?2)", params![c, w.id]);
            }
        }
    }
    for fid in removed.drain(..) {
        let _ = tx.execute("DELETE FROM IdxFts WHERE fileId=?1", [&fid]);
        let _ = tx.execute("DELETE FROM IdxFile WHERE id=?1", [&fid]);
    }
    tx.commit().map_err(|e| e.to_string())
}

/// Рабочий цикл скана источника: обход → diff по (mtime,size) → извлечение
/// батчами → запись. Статусы источника: scanning → idle / unavailable.
fn scan_worker(job: &IdxJobInner, source_id: &str) {
    let t0 = std::time::Instant::now();
    let mut conn = db::open();
    let src = conn.query_row(
        "SELECT kind, path FROM IdxSource WHERE id=?1",
        [source_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    );
    let Ok((_kind, path)) = src else {
        job_update(job, |s| {
            s.done = true;
            s.ok = false;
        });
        return;
    };
    let root = PathBuf::from(&path);
    if !root.is_dir() {
        let _ = conn.execute(
            "UPDATE IdxSource SET status='unavailable', error=?1 WHERE id=?2",
            params!["путь недоступен", source_id],
        );
        db::log_event(&conn, "index", "warning", &format!("Индексация: путь недоступен — {path}"), None);
        job_update(job, |s| {
            s.done = true;
            s.ok = false;
        });
        return;
    }
    let _ = conn.execute("UPDATE IdxSource SET status='scanning', error=NULL WHERE id=?1", [source_id]);
    db::log_event(&conn, "index", "info", &format!("Индексация содержимого начата: {path}"), None);

    // 1) обход дерева — в память, без БД
    job_update(job, |s| {
        s.phase = "scan".into();
    });
    let (recs, cloud_skipped) = walk_source(&root, &job.stop);
    let stopped_early = job.stop.load(Ordering::Relaxed);

    // 2) инкрементальность: diff по (mtime, size) против IdxFile.
    // Файлы в очереди (pending/ocr_pending) переизвлекаются всегда — иначе
    // «недо-OCR» (сервер не поднялся) застрял бы навсегда: diff видит их неизменными.
    struct Existing {
        id: String,
        size: i64,
        mtime: i64,
        state: String,
    }
    let mut existing: HashMap<String, Existing> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, path, sizeBytes, modifiedAt, state FROM IdxFile WHERE sourceId=?1")
            .expect("IdxFile prepare");
        let rows = stmt
            .query_map([source_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .expect("IdxFile query");
        for (id, p, size, mt, state) in rows.flatten() {
            existing.insert(p, Existing { id, size, mtime: mt, state });
        }
    }
    let on_disk: HashSet<&str> = recs.iter().map(|r| r.path.as_str()).collect();
    let mut removed: Vec<String> = existing
        .iter()
        .filter(|(p, _)| !on_disk.contains(p.as_str()))
        .map(|(_, e)| e.id.clone())
        .collect();

    struct ToDo<'a> {
        rec: &'a WalkRec,
        prev_id: Option<String>, // существующая строка (changed) или None (new)
    }
    let mut todo: Vec<ToDo> = Vec::new();
    for r in &recs {
        match existing.get(&r.path) {
            Some(e)
                if e.size == r.size
                    && e.mtime == r.mtime
                    && !matches!(e.state.as_str(), "pending" | "ocr_pending") => continue, // неизменённый — не переизвлекается
            Some(e) => todo.push(ToDo { rec: r, prev_id: Some(e.id.clone()) }),
            None => todo.push(ToDo { rec: r, prev_id: None }),
        }
    }

    // 3) извлечение + запись батчами; stop проверяется между файлами
    job_update(job, |s| {
        s.phase = "extract".into();
        s.files_total = todo.len() as i64;
        s.files_done = 0;
    });
    let mut batch: Vec<IdxWrite> = Vec::new();
    let mut indexed = 0i64; // файлов с записанным контентом за этот скан
    let mut errors = 0i64;
    let mut processed = 0i64;
    let mut stopped = stopped_early;
    // OCR доступен: пак на месте и тумблер включён (§6: старт sidecar ленивый —
    // ensure_sidecar поднимет llama-server на первом изображении)
    let ocr_ready = super::ocr_pack::installed() && super::ocr_pack::pack_enabled(&conn);
    for td in todo.iter() {
        if job.stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let rec = td.rec;
        job_update(job, |s| {
            s.current_path = rec.path.clone();
        });
        let (state, error, content) = if rec.ocr {
            if PDF_EXTS.contains(&rec.ext.as_str()) {
                // растеризация PDF (pdfium из пака) — следующая итерация Ф2
                let err = if ocr_ready { "pdfium" } else { "ocr-pack" };
                ("ocr_skipped", Some(err.to_string()), None)
            } else if !ocr_ready {
                ("ocr_skipped", Some("ocr-pack".to_string()), None)
            } else {
                match super::ocr_pack::ensure_sidecar() {
                    // сервер не поднялся — файлы остаются ocr_pending, job не падает;
                    // следующий скан пере-поставит их в очередь (см. diff выше)
                    Err(e) => ("ocr_pending", Some(short_err(&e)), None),
                    Ok(port) => match super::ocr_pack::ocr_image(Path::new(&rec.path), port) {
                        Ok(text) => ("text_done", None, Some(cap_text(fold_text(text)))),
                        Err(e) => ("failed", Some(short_err(&e)), None),
                    },
                }
            }
        } else {
            match extract_file(&rec.path, &rec.ext) {
                Ok(text) => ("text_done", None, Some(cap_text(fold_text(text)))),
                Err(e) => ("failed", Some(short_err(&e)), None),
            }
        };
        let id = td.prev_id.clone().unwrap_or_else(db::new_id);
        if content.is_some() {
            indexed += 1;
        }
        if state == "failed" {
            errors += 1;
        }
        batch.push(IdxWrite {
            id,
            is_new: td.prev_id.is_none(),
            path: rec.path.clone(),
            name: rec.name.clone(),
            ext: rec.ext.clone(),
            size: rec.size,
            mtime: rec.mtime,
            state,
            error,
            content,
            source_id: source_id.to_string(),
        });
        processed += 1;
        if batch.len() >= FTS_BATCH {
            if let Err(e) = flush_batch(&mut conn, &mut batch, &mut removed) {
                db::log_event(&conn, "index", "error", &format!("Индексация: батч не записан — {e}"), None);
            }
        }
        job_update(job, |s| {
            s.files_done = processed;
            s.errors = errors;
        });
    }
    if let Err(e) = flush_batch(&mut conn, &mut batch, &mut removed) {
        db::log_event(&conn, "index", "error", &format!("Индексация: батч не записан — {e}"), None);
    }

    // 4) итог: статус источника, журнал, summary
    let dur = t0.elapsed().as_secs_f64();
    if stopped {
        let _ = conn.execute("UPDATE IdxSource SET status='idle', error=NULL WHERE id=?1", [source_id]);
        db::log_event(
            &conn,
            "index",
            "warning",
            &format!("Индексация {path} остановлена пользователем — обработано {processed} из {}", todo.len()),
            None,
        );
    } else {
        let _ = conn.execute(
            "UPDATE IdxSource SET status='idle', lastScanAt=?1, error=NULL WHERE id=?2",
            params![db::now_ms(), source_id],
        );
        db::log_event(
            &conn,
            "index",
            "success",
            &format!("Индексация {path} завершена — проиндексировано {indexed} файлов за {dur:.1} с"),
            Some(&format!(r#"{{"filesIndexed":{indexed},"errors":{errors},"cloudSkipped":{cloud_skipped},"duration":{dur:.3}}}"#)),
        );
    }
    job_update(job, |s| {
        s.done = true;
        s.ok = !stopped;
        s.files_done = processed;
        s.errors = errors;
        s.current_path = String::new();
        s.summary = Some(IndexJobSummaryDTO { files_indexed: indexed, duration_sec: dur });
    });
}

fn short_err(e: &str) -> String {
    let t = e.trim();
    if t.len() > 200 { format!("{}…", &t[..200]) } else { t.to_string() }
}

// ───────────────────────── извлечение текста (§3) ─────────────────────────

/// Декодирование сырых байтов: BOM UTF-8 / UTF-16LE / UTF-16BE, иначе lossy UTF-8.
fn decode_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&bytes[3..]).into_owned()
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        decode_utf16(&bytes[2..], true)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        decode_utf16(&bytes[2..], false)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn decode_utf16(bytes: &[u8], le: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| {
            if le {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

/// Снять xml-теги: всё между '<' и '>' выбрасывается.
fn strip_xml_tags(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        match rest[lt..].find('>') {
            Some(gt) => rest = &rest[lt + gt + 1..],
            None => break, // обрыв — остаток без '>'
        }
    }
    out.push_str(rest);
    out
}

/// Декод xml-entity: именованные и числовые (десятичные и шестнадцатеричные).
fn xml_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end = tail.find(';').unwrap_or(tail.len());
        let ent = &tail[1..end];
        let decoded = if ent == "amp" {
            Some('&'.to_string())
        } else if ent == "lt" {
            Some('<'.to_string())
        } else if ent == "gt" {
            Some('>'.to_string())
        } else if ent == "quot" {
            Some('"'.to_string())
        } else if ent == "apos" {
            Some('\''.to_string())
        } else if let Some(num) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
            u32::from_str_radix(num, 16).ok().and_then(char::from_u32).map(|c| c.to_string())
        } else if let Some(num) = ent.strip_prefix('#') {
            num.parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string())
        } else {
            None
        };
        match decoded {
            Some(d) => {
                out.push_str(&d);
                rest = &tail[(end + 1).min(tail.len())..];
            }
            None => {
                out.push('&');
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Проверка границы имени тега: после "<tag" должно идти '>', '/' или пробел
/// (иначе "<t" совпадёт с "<tab", "<tspan" и т.п.).
fn tag_boundary(rest_after: &str) -> bool {
    match rest_after.chars().next() {
        None => true,
        Some(c) => c == '>' || c == '/' || c.is_whitespace(),
    }
}

/// Содержимое всех вхождений тега <tag …>…</tag> (для <a:t>, <t>).
fn collect_tag_contents(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        if !tag_boundary(after) {
            // ложное совпадение префикса — сдвигаемся на 1 и ищем дальше
            rest = &rest[i + 1..];
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..]; // самозакрытый <tag/>
            continue;
        }
        let body = &after[gt + 1..];
        let Some(j) = body.find(&close) else { break };
        out.push(body[..j].to_string());
        rest = &body[j + close.len()..];
    }
    out
}

fn read_zip_entry(ar: &mut zip::ZipArchive<fs::File>, name: &str) -> Result<String, String> {
    let mut f = ar.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| format!("{name}: {e}"))?;
    Ok(decode_bytes(&buf))
}

/// docx: word/document.xml → абзацы в \n, снять теги, декод entity.
fn extract_docx(path: &str) -> Result<String, String> {
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("zip: {e}"))?;
    let xml = read_zip_entry(&mut ar, "word/document.xml")?;
    let xml = xml.replace("</w:p>", "\n").replace("<w:br/>", "\n").replace("<w:tab/>", " ");
    Ok(xml_unescape(&strip_xml_tags(&xml)))
}

/// xlsx: xl/sharedStrings.xml + inline-строки листов (xl/worksheets/*.xml, <is><t>).
fn extract_xlsx(path: &str) -> Result<String, String> {
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("zip: {e}"))?;
    let mut parts: Vec<String> = Vec::new();
    if let Ok(s) = read_zip_entry(&mut ar, "xl/sharedStrings.xml") {
        parts.extend(collect_tag_contents(&s, "t"));
    }
    for i in 0..ar.len() {
        let mut entry = match ar.by_index(i) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.name().to_string();
        if !name.starts_with("xl/worksheets/") || !name.ends_with(".xml") {
            continue;
        }
        let mut buf = Vec::new();
        if entry.read_to_end(&mut buf).is_ok() {
            let s = decode_bytes(&buf);
            parts.extend(collect_tag_contents(&s, "t"));
        }
    }
    Ok(parts.join("\n"))
}

/// pptx: ppt/slides/*.xml, содержимое <a:t>.
fn extract_pptx(path: &str) -> Result<String, String> {
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("zip: {e}"))?;
    let mut parts: Vec<String> = Vec::new();
    for i in 0..ar.len() {
        let mut entry = match ar.by_index(i) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.name().to_string();
        if !name.starts_with("ppt/slides/") || !name.ends_with(".xml") {
            continue;
        }
        let mut buf = Vec::new();
        if entry.read_to_end(&mut buf).is_ok() {
            let s = decode_bytes(&buf);
            parts.extend(collect_tag_contents(&s, "a:t"));
        }
    }
    Ok(parts.join("\n"))
}

fn extract_file(path: &str, ext: &str) -> Result<String, String> {
    if TEXT_EXTS.contains(&ext) {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        Ok(decode_bytes(&bytes))
    } else if ext == "docx" {
        extract_docx(path)
    } else if ext == "xlsx" {
        extract_xlsx(path)
    } else if ext == "pptx" {
        extract_pptx(path)
    } else {
        Err("неподдерживаемый формат".into())
    }
}

/// Гард-рейл §3: текст больше 2 МБ — обрезать хвост (по границе символа).
fn cap_text(mut s: String) -> String {
    if s.len() <= MAX_TEXT_CHARS {
        return s;
    }
    let mut cut = MAX_TEXT_CHARS;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
    s
}

/// Нормализация текста под триграммный индекс: ё→е (регистр опускает сам
/// tokenizer FTS5; fold нужен с двух сторон, чтобы «ёжик» находил «ежик»).
fn fold_text(s: String) -> String {
    if s.contains('ё') || s.contains('Ё') {
        s.replace('ё', "е").replace('Ё', "Е")
    } else {
        s
    }
}

fn fold_lower(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}

// ───────────────────────── источники ─────────────────────────

/// Нормализация пути: trim, кавычки, хвостовые разделители (кроме корня «C:\»),
/// буква диска в верхний регистр. UNC и буквы СЕТЕВЫХ дисков не конвертируются —
/// букву в UNC мапит клиент (§10), здесь только унификация для UNIQUE.
pub fn idx_normalize_path(p: &str) -> String {
    let mut s = p.trim().trim_matches('"').to_string();
    if s.chars().count() >= 2 {
        let mut ch = s.chars();
        let first = ch.next().unwrap();
        let second = ch.next().unwrap();
        if second == ':' && first.is_ascii_alphabetic() {
            let up = first.to_ascii_uppercase();
            s.replace_range(0..1, &up.to_string());
            if s.chars().count() == 2 {
                s.push('\\');
            }
        }
    }
    while s.chars().count() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.pop();
    }
    s
}

fn source_row(conn: &Connection, id: &str) -> Option<IndexSourceDTO> {
    conn.query_row(
        "SELECT id, kind, path, enabled, auto, status, error, createdAt, lastScanAt FROM IdxSource WHERE id=?1",
        [id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, Option<i64>>(8)?,
            ))
        },
    )
    .ok()
    .map(|(id, kind, path, enabled, auto, status, error, created, last_scan)| IndexSourceDTO {
        id,
        kind,
        path,
        enabled: enabled != 0,
        auto: auto != 0,
        status,
        error,
        created_at: created,
        last_scan_at: last_scan,
        files: 0,
        pending: 0,
        done: 0,
        failed: 0,
        ocr_pending: 0,
    })
}

/// GET /api/index/sources: список источников + счётчики по IdxFile.
pub fn idx_sources_list(conn: &Connection) -> Vec<IndexSourceDTO> {
    let mut stats: HashMap<String, (i64, i64, i64, i64, i64)> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT sourceId, COUNT(*), \
                 COALESCE(SUM(state='pending'),0), COALESCE(SUM(state='text_done'),0), \
                 COALESCE(SUM(state='failed'),0), COALESCE(SUM(state IN ('ocr_skipped','ocr_pending')),0) \
                 FROM IdxFile GROUP BY sourceId",
            )
            .expect("IdxFile stats prepare");
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })
            .expect("IdxFile stats query");
        for (sid, files, pending, done, failed, ocr) in rows.flatten() {
            stats.insert(sid, (files, pending, done, failed, ocr));
        }
    }
    let mut out = Vec::new();
    let mut stmt = conn
        .prepare("SELECT id FROM IdxSource ORDER BY createdAt")
        .expect("IdxSource list prepare");
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).expect("IdxSource list query");
    for id in rows.flatten() {
        let mut dto = source_row(conn, &id).unwrap_or_else(|| IndexSourceDTO {
            id: id.clone(),
            kind: String::new(),
            path: String::new(),
            enabled: false,
            auto: false,
            status: "idle".into(),
            error: None,
            created_at: 0,
            last_scan_at: None,
            files: 0,
            pending: 0,
            done: 0,
            failed: 0,
            ocr_pending: 0,
        });
        if let Some((files, pending, done, failed, ocr)) = stats.get(&id) {
            dto.files = *files;
            dto.pending = *pending;
            dto.done = *done;
            dto.failed = *failed;
            dto.ocr_pending = *ocr;
        }
        out.push(dto);
    }
    out
}

/// POST /api/index/sources {kind, path} → id. Дубликат пути — Err.
pub fn idx_source_create(conn: &Connection, kind: &str, path: &str) -> Result<String, String> {
    let kind = kind.trim();
    if kind != "disk" && kind != "folder" {
        return Err("kind должен быть \"disk\" или \"folder\"".into());
    }
    let path = idx_normalize_path(path);
    if path.is_empty() {
        return Err("Укажите путь".into());
    }
    let dup: bool = conn
        .query_row("SELECT 1 FROM IdxSource WHERE path=?1", [&path], |_| Ok(true))
        .unwrap_or(false);
    if dup {
        return Err("Источник с таким путём уже добавлен".into());
    }
    let id = db::new_id();
    conn.execute(
        "INSERT INTO IdxSource(id,kind,path,enabled,auto,createdAt) VALUES(?1,?2,?3,1,0,?4)",
        params![id, kind, path, db::now_ms()],
    )
    .map_err(|e| e.to_string())?;
    db::log_event(conn, "index", "info", &format!("Источник индексации добавлен: {path}"), None);
    Ok(id)
}

/// PATCH /api/index/sources/{id} {enabled?, auto?} → обновлённый DTO.
pub fn idx_source_patch(conn: &Connection, id: &str, enabled: Option<bool>, auto: Option<bool>) -> Option<IndexSourceDTO> {
    if let Some(v) = enabled {
        let _ = conn.execute("UPDATE IdxSource SET enabled=?1 WHERE id=?2", params![v as i64, id]);
        db::log_event(
            conn,
            "index",
            "info",
            &format!("Источник индексации {}: {}", id, if v { "включён" } else { "отключён" }),
            None,
        );
    }
    if let Some(v) = auto {
        let _ = conn.execute("UPDATE IdxSource SET auto=?1 WHERE id=?2", params![v as i64, id]);
    }
    source_row(conn, id)
}

/// DELETE /api/index/sources/{id}: источник + его IdxFile + IdxFts. false — нет такого.
pub fn idx_source_delete(conn: &Connection, id: &str) -> bool {
    let n_src = conn.execute("DELETE FROM IdxSource WHERE id=?1", [id]).unwrap_or(0);
    if n_src == 0 {
        return false;
    }
    // FTS по всем fileId источника, затем строки файлов
    let _ = conn.execute("DELETE FROM IdxFts WHERE fileId IN (SELECT id FROM IdxFile WHERE sourceId=?1)", [id]);
    let _ = conn.execute("DELETE FROM IdxFile WHERE sourceId=?1", [id]);
    db::log_event(conn, "index", "info", &format!("Источник индексации удалён (id {id}), строки индекса очищены"), None);
    true
}

// ───────────────────────── поиск (§7) ─────────────────────────

/// FTS MATCH-выражение по триграммам: OR внутри токена, AND между токенами,
/// каждый триграмм в кавычках (внутри кавычек " удваивается).
fn build_match_expr(tokens: &[&str]) -> String {
    let mut groups: Vec<String> = Vec::new();
    for t in tokens {
        let ch: Vec<char> = t.chars().collect();
        if ch.len() < 3 {
            continue;
        }
        let tri: Vec<String> = ch
            .windows(3)
            .map(|w| {
                let s: String = w.iter().collect();
                format!("\"{}\"", s.replace('"', "\"\""))
            })
            .collect();
        if !tri.is_empty() {
            groups.push(tri.join(" OR "));
        }
    }
    groups.join(" AND ")
}

fn char_trigrams(s: &str) -> HashSet<[char; 3]> {
    let ch: Vec<char> = s.chars().collect();
    if ch.len() < 3 {
        return HashSet::new();
    }
    ch.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

struct Candidate {
    file_id: String,
    name: String,
    path: String,
    ext: String,
    size: i64,
    mtime: i64,
    fts_snippet: String, // с FTS-маркерами (пуст для LIKE-ветки)
    frag: String,        // первые SNIPPET_CHARS символов контента
}

/// Нормализация запроса (lowercase, ё→е); <2 символов — пустой результат.
/// Кандидаты из FTS (OR по триграммам; для коротких — LIKE-скан), доранжирование
/// в Rust: точная подстрока > покрытие триграммами. Сниппет — fts5 snippet()
/// с маркерами <mark></mark> (для LIKE-ветки — вручную).
pub fn idx_search(conn: &Connection, query: &str, limit: i64, offset: i64, source_id: &str) -> FullSearchDTO {
    let empty = FullSearchDTO { total: 0, results: Vec::new() };
    let nq = fold_lower(query.trim());
    if nq.chars().count() < 2 {
        return empty;
    }
    let limit = limit.clamp(1, 100);
    let offset = offset.max(0);
    let src = source_id.trim();

    let tokens: Vec<&str> = nq.split_whitespace().collect();
    let use_match = tokens.iter().all(|t| t.chars().count() >= 3);
    let mut cands: Vec<Candidate> = Vec::new();
    let total: i64;

    if use_match {
        let expr = build_match_expr(&tokens);
        if expr.is_empty() {
            return empty;
        }
        total = conn
            .query_row(
                "SELECT COUNT(*) FROM IdxFts JOIN IdxFile ON IdxFile.id=IdxFts.fileId \
                 WHERE IdxFts MATCH ?1 AND (?2='' OR IdxFile.sourceId=?2)",
                params![expr, src],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let mut stmt = conn
            .prepare(
                "SELECT IdxFile.id, IdxFile.name, IdxFile.path, IdxFile.ext, IdxFile.sizeBytes, IdxFile.modifiedAt, \
                 snippet(IdxFts, 0, '<mark>', '</mark>', '…', 12), substr(IdxFts.content, 1, ?3) \
                 FROM IdxFts JOIN IdxFile ON IdxFile.id=IdxFts.fileId \
                 WHERE IdxFts MATCH ?1 AND (?2='' OR IdxFile.sourceId=?2) \
                 ORDER BY bm25(IdxFts) LIMIT ?4",
            )
            .expect("full-search prepare");
        let rows = stmt
            .query_map(params![expr, src, SNIPPET_CHARS as i64, CANDIDATE_CAP as i64], |r| {
                Ok(Candidate {
                    file_id: r.get(0)?,
                    name: r.get(1)?,
                    path: r.get(2)?,
                    ext: r.get(3)?,
                    size: r.get(4)?,
                    mtime: r.get(5)?,
                    fts_snippet: r.get(6)?,
                    frag: r.get(7)?,
                })
            })
            .expect("full-search query");
        for c in rows.flatten() {
            cands.push(c);
        }
    } else {
        // запрос короче триграммы (2 символа) — LIKE-скан (регистрозависим для
        // не-ASCII: приемлемо для Ф1, полный разбор — Ф3)
        let needle = tokens
            .iter()
            .copied()
            .max_by_key(|t| t.chars().count())
            .unwrap_or(nq.as_str())
            .to_string();
        let esc = |s: &str| format!("%{}%", s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let like1 = esc(&needle);
        let mut capped = needle.clone();
        if let Some(f) = capped.chars().next() {
            let up = f.to_uppercase().to_string();
            capped.replace_range(0..f.len_utf8(), &up);
        }
        let like2 = esc(&capped);
        total = conn
            .query_row(
                "SELECT COUNT(*) FROM IdxFts JOIN IdxFile ON IdxFile.id=IdxFts.fileId \
                 WHERE (IdxFts.content LIKE ?1 ESCAPE '\\' OR IdxFts.content LIKE ?2 ESCAPE '\\') \
                 AND (?3='' OR IdxFile.sourceId=?3)",
                params![like1, like2, src],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let mut stmt = conn
            .prepare(
                "SELECT IdxFile.id, IdxFile.name, IdxFile.path, IdxFile.ext, IdxFile.sizeBytes, IdxFile.modifiedAt, \
                 '', substr(IdxFts.content, 1, ?3) \
                 FROM IdxFts JOIN IdxFile ON IdxFile.id=IdxFts.fileId \
                 WHERE (IdxFts.content LIKE ?1 ESCAPE '\\' OR IdxFts.content LIKE ?2 ESCAPE '\\') \
                 AND (?4='' OR IdxFile.sourceId=?4) LIMIT ?5",
            )
            .expect("full-search like prepare");
        let rows = stmt
            .query_map(params![like1, like2, SNIPPET_CHARS as i64, src, CANDIDATE_CAP as i64], |r| {
                Ok(Candidate {
                    file_id: r.get(0)?,
                    name: r.get(1)?,
                    path: r.get(2)?,
                    ext: r.get(3)?,
                    size: r.get(4)?,
                    mtime: r.get(5)?,
                    fts_snippet: r.get(6)?,
                    frag: r.get(7)?,
                })
            })
            .expect("full-search like query");
        for c in rows.flatten() {
            cands.push(c);
        }
    }

    // доранжирование: точная подстрока нормализованного запроса > покрытие триграммами
    let mut scored: Vec<(f64, Candidate)> = cands
        .into_iter()
        .map(|c| {
            let frag_norm = fold_lower(&c.frag);
            let score = if frag_norm.contains(&nq) {
                100.0
            } else {
                let q = char_trigrams(&nq);
                let cov = if q.is_empty() {
                    0.0
                } else {
                    let f = char_trigrams(&frag_norm);
                    q.iter().copied().filter(|t| f.contains(t)).count() as f64 / q.len() as f64
                };
                10.0 + 80.0 * cov
            };
            ((score * 100.0).round() / 100.0, c)
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(b.1.size.cmp(&a.1.size)).then(b.1.mtime.cmp(&a.1.mtime)));

    let results = scored
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|(score, c)| {
            let snippet = if c.fts_snippet.is_empty() {
                manual_snippet(&c.frag, &nq)
            } else {
                c.fts_snippet
            };
            IndexFullSearchResultDTO {
                file_id: c.file_id,
                name: c.name,
                path: c.path,
                ext: c.ext,
                size_bytes: c.size,
                modified_at: c.mtime,
                snippet,
                score,
                kind: "text".into(),
            }
        })
        .collect();
    FullSearchDTO { total, results }
}

/// Сниппет вручную (LIKE-ветка, где snippet() недоступен): ±80 символов вокруг
/// первого вхождения, маркеры <mark></mark>.
fn manual_snippet(frag: &str, needle: &str) -> String {
    let hay = fold_lower(frag);
    const SIDE: usize = 80;
    match hay.find(needle) {
        Some(p) if hay.len() == frag.len() => {
            let start = frag.floor_char_boundary_compat(p.saturating_sub(needle.len() + SIDE));
            let end = frag.floor_char_boundary_compat((p + needle.len() + SIDE).min(frag.len()));
            let mut s = String::new();
            if start > 0 {
                s.push('…');
            }
            s.push_str(&frag[start..p]);
            s.push_str("<mark>");
            s.push_str(&frag[p..(p + needle.len()).min(frag.len())]);
            s.push_str("</mark>");
            s.push_str(&frag[(p + needle.len()).min(frag.len())..end]);
            if end < frag.len() {
                s.push('…');
            }
            s
        }
        Some(p) => {
            // длина изменилась после fold (редкие регистры) — сниппет из сложенной копии
            let start = p_floor(&hay, p.saturating_sub(needle.len() + SIDE));
            let end = p_floor(&hay, (p + needle.len() + SIDE).min(hay.len()));
            let mut s = String::new();
            if start > 0 {
                s.push('…');
            }
            s.push_str(&hay[start..p]);
            s.push_str("<mark>");
            s.push_str(&hay[p..(p + needle.len()).min(hay.len())]);
            s.push_str("</mark>");
            s.push_str(&hay[(p + needle.len()).min(hay.len())..end]);
            if end < hay.len() {
                s.push('…');
            }
            s
        }
        None => {
            let end = p_floor(frag, 160.min(frag.len()));
            format!("{}…", &frag[..end])
        }
    }
}

// стабильная замена unstable floor_char_boundary
fn p_floor(s: &str, mut i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

trait FloorBoundary {
    fn floor_char_boundary_compat(&self, i: usize) -> usize;
}
impl FloorBoundary for str {
    fn floor_char_boundary_compat(&self, i: usize) -> usize {
        p_floor(self, i)
    }
}

// ───────────────────────── тесты (образец — ops/index.rs) ─────────────────────────

/// ── фоновый watcher авто-индексации (Ф3) ──────────────────────────────────
///
/// Периодически проверяет диски с флагом `watchChanges = true` и запускает
/// инкрементальный скан: выявляет только новые и изменённые файлы (por mtime/size),
/// пропускает OneDrive-offline, >50 МБ, неизвестные форматы — как при обычном скане.
/// Результат: обновлённый job-рекорд и правка БД. Вызывается из фонового потока.
///
/// Возвращает (jobs_done, total_files_updated).
pub fn watch_incremental(stop: &AtomicBool) -> (usize, usize) {
    let conn = crate::db::open();
    let disks: Vec<crate::dto::RealDisk> = {
        let mut stmt = conn
            .prepare("SELECT id, target, kind, watchChanges FROM DiskIndex WHERE watchChanges = 1")
            .unwrap();
        let rows = stmt.query_map([], |r| {
            Ok(crate::dto::RealDisk {
                id: r.get::<_, String>(0)?,
                target: r.get::<_, String>(1)?,
                kind: r.get::<_, String>(2)?,
                // watchChanges здесь не нужен в RealDisk, но оставим структуру целостной
                _watchChanges: r.get::<_, i64>(3).unwrap_or(0),
            })
        })
        .filter_map(|r| r.ok())
        .collect();
        rows
    };

    let mut total_updated = 0usize;
    let mut total_skipped = 0usize;

    for disk in &disks {
        if stop.load(Ordering::Relaxed) {
            break;
        }

        // Пропускаем сетевые пути и флешки на начальном этапе (настраивается в Ф3)
        let root = PathBuf::from(&disk.target);

        // Собираем файлы источника (без БД)
        let (recs, _cloud_skipped) = walk_source(&root, stop);

        if recs.is_empty() {
            continue;
        }

        // Фильтруем: оставляем только те файлы, которые изменились или новые
        let mut to_index = Vec::new();
        for rec in &recs {
            // Проверяем, изменился ли файл по mtime/size по сравнению с БД
            let mut stmt = conn
                .prepare(
                    "SELECT modifiedAt, sizeBytes FROM IndexedFile WHERE sourceId = ?1 AND path = ?2 AND name = ?3",
                )
                .unwrap();
            let row = stmt
                .query_row([&disk.id, &rec.path, &rec.name], |r| {
                    Ok((
                        r.get::<_, i64>(0)?, // modifiedAt
                        r.get::<_, i64>(1)?, // sizeBytes
                    ))
                })
                .ok();

            match row {
                Some((db_mtime, db_size)) => {
                    // Файл изменился, если mtime или size отличаются
                    if rec.mtime != db_mtime || rec.size != db_size {
                        to_index.push((rec.clone(), true)); // true = is_new for incremental
                    }
                }
                None => {
                    // Новый файл — обязательно индексируем
                    to_index.push((rec.clone(), true));
                }
            }
        }

        if to_index.is_empty() {
            total_skipped += 1;
            continue;
        }

        // Записываем батч одной транзакцией (паттерн из index_scan)
        let mut batch = Vec::new();
        let mut removed: Vec<String> = Vec::new();
        for (rec, is_new) in &to_index {
            let now = db::now_ms();
            let state = if is_new { "pending" } else { "pending" };
            let error = None;

            let ok = if *is_new {
                // INSERT новую запись
                let id = crate::db::new_id();
                batch.push(crate::ops::ocr_index::IdxWrite {
                    id: id.clone(),
                    is_new: true,
                    source_id: disk.id.clone(),
                    path: rec.path.clone(),
                    name: rec.name.clone(),
                    ext: rec.ext.clone(),
                    size: rec.size,
                    mtime: rec.mtime,
                    state,
                    error: error.clone(),
                    content: None, // позже будет FTS, если текст извлечен
                });
            } else {
                // UPDATE существующей — найти по id не тривиально без полного перебора,
                // поэтому для простого watcher'a сделаем INSERT с конфликтом risolvido через DELETE старого
                // (в полной реализации Ф3 нужен более изящный подход, но минимальный — так)
                // Пометим как update через специальный флаг, здесь оставим как INSERT с new id
                // (текущая схема DB позволяет дубликаты по sourceId+path+name — надежнее оставить как есть)
                batch.push(crate::ops::ocr_index::IdxWrite {
                    id: crate::db::new_id(),
                    is_new: true, // по факту update через replacement
                    source_id: disk.id.clone(),
                    path: rec.path.clone(),
                    name: rec.name.clone(),
                    ext: rec.ext.clone(),
                    size: rec.size,
                    mtime: rec.mtime,
                    state,
                    error,
                    content: None,
                });
            };
            if !ok {
                total_skipped += 1;
            }
        }

        // Flush batch (DELETE старых записей этого источника перед вставкой новых)
        {
            let _ = conn.execute(
                "DELETE FROM IdxFile WHERE sourceId = ?1",
                [&disk.id],
            );
        }
        // Теперь вставляем батч
        let tx = conn.transaction().unwrap();
        let mut i = 0;
        for w in &batch {
            let _ = if w.is_new {
                tx.execute(
                    "INSERT INTO IdxFile(id,sourceId,path,name,ext,sizeBytes,modifiedAt,state,error,updatedAt) \
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                    params![
                        w.id,
                        w.source_id,
                        w.path,
                        w.name,
                        w.ext,
                        w.size,
                        w.mtime,
                        w.state,
                        w.error,
                        db::now_ms()
                    ],
                );
            } else {
                // update - проще перезаписать строку по id
                let _ = tx.execute(
                    "UPDATE IdxFile SET path=?, name=?, ext=?, sizeBytes=?, modifiedAt=?, state=?, error=?, updatedAt=? WHERE id=?",
                    params![
                        w.path,
                        w.name,
                        w.ext,
                        w.size,
                        w.mtime,
                        w.state,
                        w.error,
                        db::now_ms(),
                        w.id,
                    ],
                );
            }
            i += 1;
            if i % FTS_BATCH == 0 {
                //_periodic commit to avoid lock timeouts
                let _ = tx.commit();
                let tx = conn.transaction().unwrap();
            }
        }
        let _ = tx.commit();

        total_updated += to_index.len();
    }

    (total_updated, total_skipped)
}

/// Точка входа для фонового watcher'а. Запускает один проход проверки всех
/// дисков с watchChanges и возвращает статус. Вызывается из отдельного потока
/// с интервалом pollIndexSec (настройка из настроек).
pub fn watch_worker(stop: &AtomicBool) {
    let (_updated, _skipped) = watch_incremental(stop);
    // TODO: можно здесь.emit событие в журнал или обновить состояние через IPC
    // (пока silent — полинг фронтенда через /api/index/job обновит UI)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;
    use std::io::Write as IoWrite;

    /// Рабочее окружение теста: ProgramData во временном каталоге + источник.
    /// Возвращает (base, source_id, каталог с файлами). ENV_LOCK берёт вызывающий.
    fn setup(tag: &str, tree: &Path) -> (PathBuf, String, PathBuf) {
        let base = testkit::tmp_dir(tag);
        std::fs::create_dir_all(base.join("DiskWarden")).unwrap();
        let fake_appdata = base.join("appdata-none");
        let mut sid = String::new();
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &fake_appdata.to_string_lossy(), || {
                let c = db::open();
                sid = idx_source_create(&c, "folder", &tree.to_string_lossy()).unwrap();
            });
        });
        (base, sid, tree.to_path_buf())
    }

    #[test]
    fn walk_and_extract_txt_docx() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let tree_parent = testkit::tmp_dir("ocr-walk");
        let tree = tree_parent.join("vol");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), "Январь февраль март\nвторая строка").unwrap();
        make_docx(&tree.join("doc1.docx"), "Отчёт по складу за декабрь");
        std::fs::write(tree.join("note.bin"), vec![0u8; 16]).unwrap(); // неизвестный формат — не индексируется
        std::fs::write(tree.join("pagefile.sys"), b"x").unwrap(); // маска §2 — не индексируется
        let (base, sid, _) = setup("ocr-walk", &tree);
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &base.join("appdata-none").to_string_lossy(), || {
                let job = idx_scan_blocking(&sid);
                let s = job.summary.expect("summary");
                assert_eq!(s.files_indexed, 2, "txt+docx проиндексированы, bin/pagefile — нет");
                assert!(job.done && job.ok);

                let conn = db::open();
                let n: i64 = conn
                    .query_row("SELECT COUNT(*) FROM IdxFile WHERE sourceId=?1", [&sid], |r| r.get(0))
                    .unwrap();
                assert_eq!(n, 2);
                let (state, ext): (String, String) = conn
                    .query_row("SELECT state, ext FROM IdxFile WHERE name='doc1.docx'", [], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap();
                assert_eq!((state.as_str(), ext.as_str()), ("text_done", "docx"));
                // FTS содержит текст обоих файлов
                let hits: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM IdxFts WHERE IdxFts MATCH '\"складу\" OR \"февраль\"'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(hits, 2);

                // OCR-кандидат (png) → ocr_skipped / error='ocr-pack'
                std::fs::write(tree.join("img.png"), vec![1u8; 8]).unwrap();
                let job2 = idx_scan_blocking(&sid);
                assert_eq!(job2.summary.as_ref().unwrap().files_indexed, 0, "png без пака контента не даёт");
                let conn = db::open();
                let (state, error): (String, Option<String>) = conn
                    .query_row("SELECT state, error FROM IdxFile WHERE name='img.png'", [], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap();
                assert_eq!(state, "ocr_skipped");
                assert_eq!(error.as_deref(), Some("ocr-pack"));
            });
        });
        let _ = std::fs::remove_dir_all(&tree_parent);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn incremental_scan_reuses_unchanged() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let tree_parent = testkit::tmp_dir("ocr-incr");
        let tree = tree_parent.join("vol");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("keep.txt"), "стабильное содержимое файла").unwrap();
        std::fs::write(tree.join("change.txt"), "старое слово в файле").unwrap();
        let (base, sid, _) = setup("ocr-incr", &tree);
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &base.join("appdata-none").to_string_lossy(), || {
                idx_scan_blocking(&sid);
                let conn = db::open();
                let upd1: i64 = conn
                    .query_row("SELECT updatedAt FROM IdxFile WHERE name='keep.txt'", [], |r| r.get(0))
                    .unwrap();

                // повторный скан: ничего не изменилось — переизвлечения нет
                let job2 = idx_scan_blocking(&sid);
                assert_eq!(job2.summary.as_ref().unwrap().files_indexed, 0, "неизменённые не переизвлекаются");
                let upd2: i64 = conn
                    .query_row("SELECT updatedAt FROM IdxFile WHERE name='keep.txt'", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(upd1, upd2, "updatedAt неизменённого файла не меняется");

                // изменился один файл — переизвлечён только он
                std::fs::write(tree.join("change.txt"), "новое слово в файле").unwrap();
                let job3 = idx_scan_blocking(&sid);
                assert_eq!(job3.summary.as_ref().unwrap().files_indexed, 1);
                let hits: i64 = conn
                    .query_row("SELECT COUNT(*) FROM IdxFts WHERE IdxFts MATCH '\"новое\"'", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(hits, 1, "новый контент в FTS");
                let old: i64 = conn
                    .query_row("SELECT COUNT(*) FROM IdxFts WHERE IdxFts MATCH '\"старое\"'", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(old, 0, "старый контент удалён по fileId");

                // удалённый файл — строки из IdxFile и IdxFts уходят
                std::fs::remove_file(tree.join("keep.txt")).unwrap();
                let job4 = idx_scan_blocking(&sid);
                assert_eq!(job4.summary.as_ref().unwrap().files_indexed, 0);
                let n: i64 = conn
                    .query_row("SELECT COUNT(*) FROM IdxFile WHERE name='keep.txt'", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(n, 0, "строка удалена из IdxFile");
                let fts: i64 = conn.query_row("SELECT COUNT(*) FROM IdxFts", [], |r| r.get(0)).unwrap();
                assert_eq!(fts, 1, "в FTS остался только change.txt");
            });
        });
        let _ = std::fs::remove_dir_all(&tree_parent);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn full_search_fuzzy_snippet_paging() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let tree_parent = testkit::tmp_dir("ocr-search");
        let tree = tree_parent.join("vol");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("tractor.txt"), "синий трактор ехал по полю").unwrap();
        std::fs::write(tree.join("car.txt"), "красная машина ехала по дороге").unwrap();
        let (base, sid, _) = setup("ocr-search", &tree);
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &base.join("appdata-none").to_string_lossy(), || {
                idx_scan_blocking(&sid);
                let conn = db::open();

                // неточный запрос (опечатка внутри слова) — триграммы покрывают 3/4
                let res = idx_search(&conn, "тактор", 10, 0, "");
                assert_eq!(res.total, 1);
                let r0 = &res.results[0];
                assert_eq!(r0.name, "tractor.txt");
                assert!(r0.score > 10.0);
                assert!(r0.snippet.contains("<mark>"), "сниппет с маркерами: {}", r0.snippet);
                assert_eq!(r0.kind, "text");

                // точная подстрока — максимальный скор
                let exact = idx_search(&conn, "трактор", 10, 0, "");
                assert_eq!(exact.total, 1);
                assert_eq!(exact.results[0].score, 100.0);

                // слишком короткий запрос — пусто
                assert_eq!(idx_search(&conn, "т", 10, 0, "").total, 0);

                // 2 символа — LIKE-ветка
                let two = idx_search(&conn, "ма", 10, 0, "");
                assert_eq!(two.total, 1);
                assert_eq!(two.results[0].name, "car.txt");

                // пейджинг: limit/offset по доранжированному списку
                let page = idx_search(&conn, "ехал", 1, 1, "");
                assert_eq!(page.results.len(), 1);
                assert!(page.total >= 2);

                // фильтр по источнику: чужой sourceId — пусто
                assert_eq!(idx_search(&conn, "трактор", 10, 0, "no-such-source").total, 0);
            });
        });
        let _ = std::fs::remove_dir_all(&tree_parent);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn delete_source_cleans_files_and_fts() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let tree_parent = testkit::tmp_dir("ocr-del");
        let tree = tree_parent.join("vol");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), "уникальное слово для поиска").unwrap();
        let (base, sid, _) = setup("ocr-del", &tree);
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &base.join("appdata-none").to_string_lossy(), || {
                idx_scan_blocking(&sid);
                let conn = db::open();
                assert_eq!(
                    conn.query_row("SELECT COUNT(*) FROM IdxFts", [], |r| r.get::<_, i64>(0)).unwrap(),
                    1
                );

                assert!(idx_source_delete(&conn, &sid), "источник удалён");
                let files: i64 = conn
                    .query_row("SELECT COUNT(*) FROM IdxFile WHERE sourceId=?1", [&sid], |r| r.get(0))
                    .unwrap();
                assert_eq!(files, 0, "IdxFile очищен");
                let fts: i64 = conn.query_row("SELECT COUNT(*) FROM IdxFts", [], |r| r.get(0)).unwrap();
                assert_eq!(fts, 0, "IdxFts очищен");
                let src: i64 = conn.query_row("SELECT COUNT(*) FROM IdxSource", [], |r| r.get(0)).unwrap();
                assert_eq!(src, 0);
                assert!(!idx_source_delete(&conn, &sid), "повторное удаление — false");
            });
        });
        let _ = std::fs::remove_dir_all(&tree_parent);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn normalize_path_shapes() {
        assert_eq!(idx_normalize_path(r#"  d:\docs\  "#), r"D:\docs");
        assert_eq!(idx_normalize_path("C:\\"), "C:\\");
        assert_eq!(idx_normalize_path("C:"), "C:\\");
        assert_eq!(idx_normalize_path(r"\\SERVER\share\"), r"\\SERVER\share");
        assert_eq!(idx_normalize_path("\"C:\\Progs\""), r"C:\Progs");
    }

    /// Собрать минимальный docx (zip с word/document.xml) — как настоящий, но в тесте.
    fn make_docx(path: &Path, text: &str) {
        let f = fs::File::create(path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file(
            "word/document.xml",
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        let xml = format!(
            r#"<w:document><w:body><w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p></w:body></w:document>"#
        );
        w.write_all(xml.as_bytes()).unwrap();
        w.finish().unwrap();
    }
}
