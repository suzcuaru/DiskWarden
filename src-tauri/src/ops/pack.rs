// Паки компонентов: каждый пак — отдельный самостоятельный zip со своим
// PACK.json {"id","name","packVersion","files","sha256"} (OCR и RustyRAR —
// разные паки, новые добавляются без изменения программы).
//
// - установка из zip: POST /api/pack/install {zipPath} — всё files[] манифеста
//   распаковывается в data_dir\packs\<id>\ с проверкой SHA-256; rustyrar.exe
//   дополнительно кладётся рядом с программой (его ищет ops::archive::rustyrar_exe).
//   Старый единый пак (PACK.json без «id») ставится по легаси-пути
//   ocr_pack::pack_install — обратная совместимость;
// - статус фоновой установки — GET /api/pack/install-status (AppSetting);
// - сборка: build-release.bat собирает dst\DiskWarden-Pack-OCR-<v>.zip и
//   dst\DiskWarden-Pack-RustyRAR-<v>.zip из build\packs\<имя>\.

use crate::db;
use rusqlite::Connection;
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub const RUSTYRAR_EXE: &str = "rustyrar.exe";
const ST_KEY: &str = "packInstallState"; // idle | downloading | installing | done | error
const MSG_KEY: &str = "packInstallMsg";
/// Установка идёт прямо сейчас в этом процессе (защита от вечного «downloading»
/// после перезапуска службы/сбоя потока).
static JOB_RUNNING: AtomicBool = AtomicBool::new(false);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackInstallReport {
    pub ocr_version: Option<String>,
    pub rustyrar: bool,
    pub rustyrar_path: Option<String>,
}

/// Каталог программы (рядом с текущим exe) — туда кладётся rustyrar.exe.
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// Имя записи в zip по basename (без учёта регистра). None — нет такого файла.
fn find_zip_entry(zip_path: &str, base: &str) -> Result<Option<String>, String> {
    let f = fs::File::open(zip_path).map_err(|e| format!("zip не открылся: {e}"))?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("zip: {e}"))?;
    for i in 0..ar.len() {
        let e = ar.by_index(i).map_err(|err| format!("zip: {err}"))?;
        if e.is_dir() {
            continue;
        }
        let name = e.name().to_ascii_lowercase();
        let b = name.rsplit('/').next().unwrap_or(&name);
        if b == base.to_ascii_lowercase() {
            return Ok(Some(e.name().to_string()));
        }
    }
    Ok(None)
}

/// Вынуть одну запись zip в файл.
fn extract_zip_entry(zip_path: &str, entry: &str, out: &Path) -> Result<(), String> {
    let f = fs::File::open(zip_path).map_err(|e| format!("zip не открылся: {e}"))?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("zip: {e}"))?;
    let mut e = ar
        .by_name(entry)
        .map_err(|err| format!("zip: нет записи «{entry}»: {err}"))?;
    let mut buf = Vec::new();
    e.read_to_end(&mut buf).map_err(|err| format!("zip: {err}"))?;
    if let Some(p) = out.parent() {
        fs::create_dir_all(p).map_err(|err| format!("{}: {err}", p.display()))?;
    }
    fs::write(out, &buf).map_err(|err| format!("{}: {err}", out.display()))
}

/// Путь к rustyrar.exe рядом с программой (None — не определить).
pub fn rustyrar_path() -> Option<PathBuf> {
    exe_dir().map(|d| d.join(RUSTYRAR_EXE))
}

/// Проверить SHA-256 распакованного файла по манифесту PACK.json из того же zip.
/// Нет записи в манифесте (старый пак) — пропускаем; расхождение — ошибка.
fn verify_zip_hash(zip_path: &str, base: &str, out: &Path) -> Result<(), String> {
    let Some(entry) = find_zip_entry(zip_path, "PACK.json")? else { return Ok(()) };
    let f = fs::File::open(zip_path).map_err(|e| format!("zip не открылся: {e}"))?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("zip: {e}"))?;
    let mut e = ar.by_name(&entry).map_err(|err| format!("zip: {err}"))?;
    let mut s = String::new();
    e.read_to_string(&mut s).map_err(|err| format!("PACK.json: {err}"))?;
    let v: serde_json::Value = serde_json::from_str(&s).map_err(|err| format!("PACK.json: {err}"))?;
    let (Some(files), Some(hashes)) = (
        v.get("files").and_then(|x| x.as_array()),
        v.get("sha256").and_then(|x| x.as_array()),
    ) else {
        return Ok(());
    };
    let mut want: Option<String> = None;
    for (fname, fhash) in files.iter().zip(hashes.iter()) {
        let (Some(fname), Some(fhash)) = (fname.as_str(), fhash.as_str()) else { continue };
        let lower = fname.to_ascii_lowercase();
        let b = lower.rsplit('/').next().unwrap_or(&lower);
        if b == base.to_ascii_lowercase() && !fhash.is_empty() {
            want = Some(fhash.to_string());
        }
    }
    let Some(want) = want else { return Ok(()) };
    let real = crate::ops::ocr_pack::sha256_file(out)?;
    if !real.eq_ignore_ascii_case(&want) {
        let _ = std::fs::remove_file(out);
        return Err(format!("PACK.json: SHA-256 {base} не сошёлся (файл повреждён)"));
    }
    Ok(())
}

struct PackMeta {
    id: String,
    name: String,
    version: Option<String>,
    files: Vec<String>,
    hashes: Vec<String>,
}

/// Прочитать PACK.json из zip (по basename). Err — манифеста нет или JSON битый.
fn manifest_meta(zip_path: &str) -> Result<PackMeta, String> {
    let Some(entry) = find_zip_entry(zip_path, "PACK.json")? else {
        return Err("В zip нет PACK.json — это не пак DiskWarden".into());
    };
    let f = fs::File::open(zip_path).map_err(|e| format!("zip не открылся: {e}"))?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("zip: {e}"))?;
    let mut e = ar.by_name(&entry).map_err(|err| format!("zip: {err}"))?;
    let mut s = String::new();
    e.read_to_string(&mut s).map_err(|err| format!("PACK.json: {err}"))?;
    let v: serde_json::Value = serde_json::from_str(&s).map_err(|err| format!("PACK.json: {err}"))?;
    let id = v.get("id").and_then(|x| x.as_str()).unwrap_or_default().trim().to_string();
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or(&id).to_string();
    let version = v
        .get("packVersion")
        .or_else(|| v.get("version"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let files = v
        .get("files")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|f| f.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let hashes = v
        .get("sha256")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|f| f.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    Ok(PackMeta { id, name, version, files, hashes })
}

/// Установка самостоятельного пака: всё files[] манифеста →
/// data_dir\packs\<id>\ с проверкой SHA-256; rustyrar.exe дополнительно
/// кладётся рядом с программой (его ищет ops::archive::rustyrar_exe).
fn install_pack_zip(conn: &Connection, zip_path: &str, meta: &PackMeta) -> Result<PackInstallReport, String> {
    if meta.id.is_empty() {
        return Err("В PACK.json нет «id» пака".into());
    }
    if meta.files.is_empty() {
        return Err("В PACK.json пустой список files".into());
    }
    let dir = crate::ops::ocr_pack::packs_root().join(&meta.id);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("не очистить {}: {e}", dir.display()))?;
    }
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for fname in &meta.files {
        let lower = fname.to_ascii_lowercase();
        let base = lower.rsplit('/').next().unwrap_or(&lower).to_string();
        let Some(entry) = find_zip_entry(zip_path, &base)? else {
            let _ = fs::remove_dir_all(&dir);
            return Err(format!("В zip нет файла «{base}» из PACK.json"));
        };
        let out = dir.join(&base);
        if let Err(e) = extract_zip_entry(zip_path, &entry, &out) {
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
        if let Err(e) = verify_zip_hash(zip_path, &base, &out) {
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
    }
    // сам манифест — рядом с файлами (описание установленного пака)
    if let Ok(Some(entry)) = find_zip_entry(zip_path, "PACK.json") {
        let _ = extract_zip_entry(zip_path, &entry, &dir.join("PACK.json"));
    }
    let mut rep = PackInstallReport { ocr_version: meta.version.clone(), rustyrar: false, rustyrar_path: None };
    if meta.id == "rustyrar" {
        if let Some(edir) = exe_dir() {
            let out = edir.join(RUSTYRAR_EXE);
            let src = dir.join(RUSTYRAR_EXE);
            if src.is_file() {
                fs::copy(&src, &out).map_err(|e| format!("{}: {e}", out.display()))?;
                rep.rustyrar = true;
                rep.rustyrar_path = Some(out.to_string_lossy().to_string());
            }
        }
    }
    db::log_event(
        conn,
        "system",
        "info",
        &format!(
            "Установлен пак «{}»{} ({} {})",
            meta.name,
            meta.version.as_deref().map(|v| format!(" {v}")).unwrap_or_default(),
            meta.files.len(),
            if meta.files.len() == 1 { "файл" } else { "файлов" }
        ),
        None,
    );
    Ok(rep)
}

/// Установка единого пака из zip: OCR-часть обязательна, RustyRAR — кладётся
/// рядом с программой (без него сжатие 7z/tar работает через builtin ZIP).
pub fn unified_install(conn: &Connection, zip_path: &str) -> Result<PackInstallReport, String> {
    let z = zip_path.trim().trim_matches('"').to_string();
    if z.is_empty() {
        return Err("Укажите zipPath".into());
    }
    // Самостоятельный пак нового образца (PACK.json с «id»)
    let meta = manifest_meta(&z)?;
    if !meta.id.is_empty() {
        return install_pack_zip(conn, &z, &meta);
    }
    // Легаси: единый пак — OCR-часть обязательна (валидация + SHA внутри pack_install)
    let ocr_version = crate::ops::ocr_pack::pack_install(conn, &z, None)?;
    // 2) RustyRAR: если в zip есть — ставим; нет — пак старого образца, не ошибка
    let mut rep = PackInstallReport { ocr_version, rustyrar: false, rustyrar_path: None };
    if let Some(entry) = find_zip_entry(&z, RUSTYRAR_EXE)? {
        if let Some(dir) = exe_dir() {
            let out = dir.join(RUSTYRAR_EXE);
            extract_zip_entry(&z, &entry, &out)?;
            verify_zip_hash(&z, RUSTYRAR_EXE, &out)?;
            rep.rustyrar = true;
            rep.rustyrar_path = Some(out.to_string_lossy().to_string());
        }
    }
    db::log_event(
        conn,
        "archive",
        "info",
        &format!(
            "Установлен пак компонентов: OCR {}{}",
            rep.ocr_version.as_deref().unwrap_or("?"),
            if rep.rustyrar { " + RustyRAR" } else { " (без RustyRAR)" }
        ),
        None,
    );
    Ok(rep)
}

/// Фоновое задание установки готового zip. Статус пишется в AppSetting.
fn spawn_install_job(zip: PathBuf) {
    JOB_RUNNING.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        let conn = db::open();
        let run = || -> Result<PackInstallReport, String> {
            set_status(&conn, "installing", &zip.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
            unified_install(&conn, &zip.to_string_lossy())
        };
        match run() {
            Ok(rep) => set_status(
                &conn,
                "done",
                &format!(
                    "OCR {}{}",
                    rep.ocr_version.as_deref().unwrap_or("?"),
                    if rep.rustyrar { " · RustyRAR установлен" } else { "" }
                ),
            ),
            Err(e) => set_status(&conn, "error", &e),
        }
        JOB_RUNNING.store(false, Ordering::SeqCst);
    });
}

/// Установка из готового zip (фоном; статус — install_status).
pub fn install_from_zip(conn: &Connection, zip_path: &str) -> Result<(), String> {
    let z = zip_path.trim().trim_matches('"').to_string();
    if z.is_empty() {
        return Err("Укажите zipPath".into());
    }
    if !Path::new(&z).is_file() {
        return Err(format!("zip не найден: {z}"));
    }
    let (st, _) = install_status(conn);
    if st == "downloading" || st == "installing" {
        return Err("Установка пака уже идёт".into());
    }
    spawn_install_job(PathBuf::from(&z));
    Ok(())
}

/// Статус фоновой установки пака: (state, message).
pub fn install_status(conn: &Connection) -> (String, String) {
    let mut state = db::get_setting(conn, ST_KEY).unwrap_or_else(|| "idle".into());
    let mut msg = db::get_setting(conn, MSG_KEY).unwrap_or_default();
    // Если состояние «идёт установка», но фонового потока в процессе нет —
    // задание оборвалось (перезапуск службы/аварийное завершение). Не даём
    // интерфейсу опрашивать его бесконечно — переводим в ошибку.
    if (state == "downloading" || state == "installing") && !JOB_RUNNING.load(Ordering::SeqCst) {
        msg = "Загрузка прервана: служба была перезапущена. Повторите установку.".into();
        state = "error".into();
        set_status(conn, &state, &msg);
    }
    (state, msg)
}

fn set_status(conn: &Connection, state: &str, msg: &str) {
    db::set_setting(conn, ST_KEY, state);
    db::set_setting(conn, MSG_KEY, msg);
}
