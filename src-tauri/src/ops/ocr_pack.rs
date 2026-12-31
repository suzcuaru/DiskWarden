// OCR-пак (Ф2 спеки docs/SPEC-OCR-INDEX.md): надстройка Xiaomi-OCR-0 — GGUF-веса
// + llama-server (llama.cpp), ставится ОТДЕЛЬНО от основного установщика (~620 МБ)
// в %ProgramData%\DiskWarden\ocr-pack\.
//
// - установка: POST /api/index/ocr-pack/install {zipPath} — распаковка, проверка
//   имён/магий/SHA-256 по PACK.json, сброс ocr_skipped → переизвлечение (см. отчёт Ф1);
// - sidecar: llama-server.exe на 127.0.0.1:<свободный порт>, старт ленивый
//   (первая OCR-задача) и автозапуск при старте службы (init_core), остановка
//   при простое > 5 мин и при остановке службы;
// - OCR изображения: HTTP chat/completions (OpenAI-совместимый), image в base64,
//   temperature 0, фиксированный промпт §6. PDF ждёт растеризацию pdfium (след. итерация).
//
// Служба — единственный владелец sidecar (§10): клиент ходит через пайп.

use crate::db;
use crate::dto::OcrPackDTO;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, Once};

// ── состав пака (§1): имена фиксированы поставщиком (HF gaber/Xiaomi-OCR-0-CPU-GGUF);
//    с манифеста v2 имена берутся из PACK.json → activeModel, константы — fallback для старых паков ──
pub const SERVER_EXE: &str = "llama-server.exe";
pub const MODEL_GGUF: &str = "Xiaomi-OCR-0.Q4_0.gguf";
pub const MMPROJ_GGUF: &str = "Xiaomi-OCR-0.mmproj-Q8_0.gguf";
pub const PACK_JSON: &str = "PACK.json";
/// эталонные размеры весов (Q4_0 + mmproj-Q8_0 ≈ 620 МБ); расхождение — warning, не ошибка
pub const MODEL_EXPECTED_BYTES: i64 = 501_453_056;
pub const MMPROJ_EXPECTED_BYTES: i64 = 115_923_904;
/// RAM при инференсе ~0.9 ГБ — предупреждение в UI карточки пака (§6); для новых паков берётся из манифеста
pub const RAM_WARNING_GB: f64 = 0.9;

const PACK_DIR_NAME: &str = "ocr-pack";
const SIDE_LOG: &str = "llama-server.log";
const IDLE_STOP_MS: i64 = 60_000; // остановка OCR-модели при простое > 1 мин
const JANITOR_TICK_MS: i64 = 10_000;
const HEALTH_WAIT_MS: u64 = 300_000; // загрузка весов может быть долгой на HDD
const HTTP_TIMEOUT_SECS: u64 = 300; // страница OCR — секунды, берём с запасом
const PROMPT: &str = "Извлеки весь текст документа как есть, сохраняя структуру. Если текста нет — верни пустую строку.";

/// Модель в манифесте пака v2 (PACK.json → models[]/activeModel):
/// свои имена файлов, RAM и требования/рекомендации для установщика пака (§6).
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)] // serde-модель манифеста пака: не все поля читаются
pub struct PackModel {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub gguf: String,
    #[serde(default)]
    pub mmproj: Option<String>,
    #[serde(default)]
    pub ram_gb: Option<f64>,
    #[serde(default)]
    pub requirements: Vec<String>,
    #[serde(default)]
    pub recommendations: Vec<String>,
}

/// Разобрать PACK.json: (версия пака, активная модель). None — файла/JSON нет.
pub fn parse_manifest(text: &str) -> Option<(Option<String>, Option<PackModel>)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    // v2: packVersion; v1 (старые паки): version — читаем оба
    let ver = v
        .get("packVersion")
        .or_else(|| v.get("version"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let active = v
        .get("activeModel")
        .and_then(|x| serde_json::from_value::<PackModel>(x.clone()).ok());
    Some((ver, active))
}

fn read_manifest() -> Option<(Option<String>, Option<PackModel>)> {
    let text = fs_read_small(&pack_dir().join(PACK_JSON))?;
    parse_manifest(&text)
}

/// Активная модель установленного пака (манифест v2), если задана.
pub fn active_model() -> Option<PackModel> {
    read_manifest()?.1
}

/// Имена файлов весов активной модели; без манифеста v2 — классический Xiaomi-OCR-0.
fn model_files() -> (String, Option<String>) {
    match active_model() {
        Some(m) => (m.gguf.clone(), m.mmproj.clone()),
        None => (MODEL_GGUF.to_string(), Some(MMPROJ_GGUF.to_string())),
    }
}

/// Корень самостоятельных паков: data_dir\packs\<id>\ (PACK.json с «id»).
pub fn packs_root() -> PathBuf {
    db::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("packs")
}

/// Активный каталог пака OCR: первый каталог packs_root с llama-server.exe,
/// иначе легаси-каталог data_dir\ocr-pack (старые установки до разделения паков).
pub fn pack_dir() -> PathBuf {
    let root = packs_root();
    if let Ok(rd) = fs::read_dir(&root) {
        let mut dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.join(SERVER_EXE).is_file())
            .collect();
        dirs.sort();
        if let Some(d) = dirs.into_iter().next() {
            return d;
        }
    }
    db::data_dir().unwrap_or_else(|| PathBuf::from(".")).join(PACK_DIR_NAME)
}

/// Все файлы пака на месте (sidecar + веса активной модели)?
pub fn installed() -> bool {
    missing_files().is_empty()
}

pub fn missing_files() -> Vec<String> {
    let dir = pack_dir();
    let (gguf, mmproj) = model_files();
    let mut need = vec![SERVER_EXE.to_string(), gguf];
    if let Some(mp) = mmproj {
        need.push(mp);
    }
    need.iter()
        .filter(|n| !dir.join(n).is_file())
        .map(|n| n.to_string())
        .collect()
}

/// Версия из PACK.json (packVersion или version; может отсутствовать — тогда None).
pub fn pack_version() -> Option<String> {
    read_manifest()?.0
}

/// Тумблер OCR (AppSetting ocrEnabled, по умолчанию включён).
pub fn pack_enabled(conn: &Connection) -> bool {
    db::get_setting(conn, "ocrEnabled").map(|v| v != "false").unwrap_or(true)
}

pub fn set_enabled(conn: &Connection, on: bool) {
    db::set_setting(conn, "ocrEnabled", if on { "true" } else { "false" });
    db::log_event(conn, "index", "info", &format!("OCR-извлечение {}", if on { "включено" } else { "отключено" }), None);
}

/// Устройство инференса OCR (AppSetting ocrDevice: "cpu" | "gpu", по умолчанию cpu).
pub fn device(conn: &Connection) -> String {
    let d = db::get_setting(conn, "ocrDevice").unwrap_or_else(|| "cpu".into());
    if d == "gpu" { "gpu".into() } else { "cpu".into() }
}

pub fn set_device(conn: &Connection, dev: &str) {
    let dev = if dev == "gpu" { "gpu" } else { "cpu" };
    db::set_setting(conn, "ocrDevice", dev);
    db::log_event(conn, "index", "info", &format!("Устройство OCR: {}", if dev == "gpu" { "GPU" } else { "CPU" }), None);
    // sidecar с другим устройством бесполезен — перезапустится на первом OCR-файле
    sidecar_stop("смена устройства OCR");
}

/// Режим нагрузки OCR-модели (AppSetting ocrLoadMode):
/// "max" — все ядра CPU, sidecar не останавливается по простою;
/// "medium" — половина ядер, остановка после 5 минут простоя (по умолчанию);
/// "background" — 2 потока, пониженный приоритет процесса, остановка после 2 минут.
pub fn load_mode(conn: &Connection) -> String {
    match db::get_setting(conn, "ocrLoadMode").as_deref() {
        Some("max") => "max".into(),
        Some("background") => "background".into(),
        _ => "medium".into(),
    }
}

pub fn set_load_mode(conn: &Connection, m: &str) {
    let m = match m { "max" => "max", "background" => "background", _ => "medium" };
    db::set_setting(conn, "ocrLoadMode", m);
    db::log_event(conn, "index", "info", &format!("Режим нагрузки OCR: {}", match m {
        "max" => "максимальный",
        "background" => "фоновый",
        _ => "умеренный",
    }), None);
    // потоки/приоритет задаются при запуске — останавливаем, новый режим подхватит следующий OCR-файл
    sidecar_stop("смена режима нагрузки OCR");
}

/// Сколько потоков CPU отдать llama-server в заданном режиме.
fn load_threads(mode: &str) -> usize {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    match mode {
        "max" => cores,
        "background" => 2.min(cores),
        _ => (cores / 2).max(1),
    }
}

/// Простой в мс, после которого sidecar останавливается (в режиме max — не останавливать).
pub(crate) fn idle_stop_ms(_mode: &str) -> i64 {
    // модель должна освобождать память через минуту простоя в любом режиме
    IDLE_STOP_MS
}

/// В паке есть GPU-бэкенд llama.cpp (ggml-vulkan.dll / ggml-cuda.dll).
/// Текущие паки — CPU-сборки: функция вернёт false, и селектор GPU в UI
/// честно сообщит «нужен пак с GPU-сборкой».
pub fn gpu_supported() -> bool {
    let dir = pack_dir();
    dir.join("ggml-vulkan.dll").is_file() || dir.join("ggml-cuda.dll").is_file()
}

/// GET /api/index/ocr-pack: статус пака + sidecar.
pub fn status_dto(conn: &Connection) -> OcrPackDTO {
    let missing = missing_files();
    let dir = pack_dir();
    let installed = missing.is_empty();
    let (running, port) = sidecar_status();
    let (status, message) = if installed {
        ("ok", None)
    } else if dir.is_dir() {
        ("missing", Some(format!("Пак неполный, не хватает: {}", missing.join(", "))))
    } else {
        ("not-installed", Some("Пак не установлен — PDF и изображения не индексируются".into()))
    };
    let model = active_model();
    let device = device(conn);
    let device_used = if device == "gpu" && gpu_supported() { "gpu".into() } else { "cpu".into() };
    OcrPackDTO {
        installed,
        version: pack_version(),
        model: model.as_ref().map(|m| if m.name.is_empty() { m.gguf.clone() } else { m.name.clone() }),
        path: if dir.is_dir() { Some(dir.to_string_lossy().to_string()) } else { None },
        missing,
        ram_warning_gb: model.and_then(|m| m.ram_gb).unwrap_or(RAM_WARNING_GB),
        running,
        port,
        status: status.into(),
        message,
        enabled: pack_enabled(conn),
        device,
        device_used,
        gpu_supported: gpu_supported(),
        load_mode: load_mode(conn),
    }
}

// ───────────────────────── установка / удаление ─────────────────────────

fn fs_read_small(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok()
}

/// POST /api/index/ocr-pack/install {zipPath, enabled?}:
/// распаковать, проверить имена/магии/SHA-256, сбросить ocr_skipped, поднять sidecar.
/// Возвращает версию из PACK.json (None — PACK.json не было).
pub fn pack_install(conn: &Connection, zip_path: &str, set_enabled_to: Option<bool>) -> Result<Option<String>, String> {
    // только тумблер (без zip) — легальный способ выключить OCR, не трогая пак
    let zp = zip_path.trim().trim_matches('"').to_string();
    if zp.is_empty() {
        if let Some(v) = set_enabled_to {
            set_enabled(conn, v);
        }
        return Ok(pack_version());
    }
    let zpath = PathBuf::from(&zp);
    if !zpath.is_file() {
        return Err(format!("zip не найден: {}", zpath.display()));
    }
    let f = std::fs::File::open(&zpath).map_err(|e| format!("zip не открылся: {e}"))?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("zip: {e}"))?;

    // 0) PACK.json из zip определяет состав: v2 — activeModel {gguf, mmproj?}, v1 — константы
    let mut pack_json_idx: Option<usize> = None;
    let mut manifest_value: Option<serde_json::Value> = None;
    for i in 0..ar.len() {
        let e = ar.by_index(i).map_err(|err| format!("zip: {err}"))?;
        if !e.is_dir() && e.name().to_ascii_lowercase().rsplit('/').next() == Some(PACK_JSON.to_ascii_lowercase().as_str()) {
            pack_json_idx = Some(i);
            break;
        }
    }
    if let Some(i) = pack_json_idx {
        let mut e = ar.by_index(i).map_err(|err| format!("zip: {err}"))?;
        let mut s = String::new();
        e.read_to_string(&mut s).map_err(|err| format!("{PACK_JSON}: {err}"))?;
        match serde_json::from_str::<serde_json::Value>(&s) {
            Ok(v) => manifest_value = Some(v),
            Err(err) => return Err(format!("PACK.json: {err}")),
        }
    }
    let manifest = manifest_value.as_ref().map(|v| parse_manifest(&v.to_string())).flatten();
    let (gguf_name, mmproj_name) = match &manifest {
        Some((_, Some(m))) => (m.gguf.clone(), m.mmproj.clone()),
        _ => (MODEL_GGUF.to_string(), Some(MMPROJ_GGUF.to_string())),
    };
    let gguf_is_legacy = gguf_name == MODEL_GGUF;
    let mmproj_is_legacy = mmproj_name.as_deref() == Some(MMPROJ_GGUF);

    // 1) найти записи по именам (basename, без учёта регистра)
    let expected: Vec<String> = {
        let mut v = vec![SERVER_EXE.to_string(), gguf_name.clone()];
        if let Some(mp) = &mmproj_name {
            v.push(mp.clone());
        }
        v
    };
    let mut idx_by_name: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for i in 0..ar.len() {
        let e = ar.by_index(i).map_err(|err| format!("zip: {err}"))?;
        if e.is_dir() {
            continue;
        }
        let lower = e.name().to_ascii_lowercase();
        let base = lower.rsplit('/').next().unwrap_or(&lower).to_string();
        if let Some(canonical) = expected.iter().find(|n| n.to_ascii_lowercase() == base) {
            idx_by_name.entry(canonical.clone()).or_insert(i);
        }
    }
    let weight_count = expected.len() - 1; // без llama-server.exe; PACK.json необязателен
    let missing_in_zip: Vec<String> = expected
        .iter()
        .take(weight_count)
        .filter(|n| !idx_by_name.contains_key(*n))
        .map(|n| n.to_string())
        .collect();
    if !missing_in_zip.is_empty() {
        return Err(format!("в zip нет файлов: {}", missing_in_zip.join(", ")));
    }

    // 2) проверка магий и размеров ДО распаковки
    for name in &expected[..weight_count] {
        let i = idx_by_name[name];
        let mut e = ar.by_index(i).map_err(|err| format!("zip: {err}"))?;
        if e.size() == 0 {
            return Err(format!("{name}: пустой файл в zip"));
        }
        let mut magic = [0u8; 4];
        e.read_exact(&mut magic).map_err(|err| format!("{name}: {err}"))?;
        let ok = if name.ends_with(".exe") {
            &magic == b"MZ\x00\x00" || &magic[0..2] == b"MZ" // PE
        } else {
            &magic == b"GGUF" // формат GGUF
        };
        if !ok {
            return Err(format!("{name}: неожиданное содержимое (не {})", if name.ends_with(".exe") { "PE-файл" } else { "GGUF" }));
        }
        if gguf_is_legacy && *name == gguf_name && e.size() as i64 != MODEL_EXPECTED_BYTES {
            db::log_event(conn, "index", "warning", &format!("OCR-пак: размер {} — {} Б, ожидалось {} Б", name, e.size(), MODEL_EXPECTED_BYTES), None);
        }
        if mmproj_is_legacy && *name == MMPROJ_GGUF && e.size() as i64 != MMPROJ_EXPECTED_BYTES {
            db::log_event(conn, "index", "warning", &format!("OCR-пак: размер {} — {} Б, ожидалось {} Б", name, e.size(), MMPROJ_EXPECTED_BYTES), None);
        }
    }

    // 3) распаковка в ocr-pack\ (сначала во временную папку, потом атомарно? — Ф2: прямо, при ошибке катаем назад)
    let dir = pack_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("не создать {}: {e}", dir.display()))?;
    let mut extracted: Vec<(String, u64)> = Vec::new();
    for name in &expected {
        let Some(&i) = idx_by_name.get(name) else { continue };
        let mut e = ar.by_index(i).map_err(|err| format!("zip: {err}"))?;
        let mut out = std::fs::File::create(dir.join(name)).map_err(|err| err.to_string())?;
        std::io::copy(&mut e, &mut out).map_err(|err| format!("{name}: {err}"))?;
        extracted.push((name.to_string(), e.size()));
    }
    if let (Some(i), Some(v)) = (pack_json_idx, manifest_value.as_ref()) {
        let mut e = ar.by_index(i).map_err(|err| format!("zip: {err}"))?;
        let mut out = std::fs::File::create(dir.join(PACK_JSON)).map_err(|err| err.to_string())?;
        std::io::copy(&mut e, &mut out).map_err(|err| format!("{PACK_JSON}: {err}"))?;
        extracted.push((PACK_JSON.to_string(), e.size()));
        // PACK.json кладём в пак как есть — приложение потом читает его (версия, модель)
        let _ = v;
    }
    for (name, size) in &extracted {
        db::log_event(conn, "index", "info", &format!("OCR-пак: распакован {name} ({} Б)", size), None);
    }

    // 4) SHA-256 по PACK.json (files[] ↔ sha256[]) — только для файлов, реально
    //    распакованных в каталог пака: прочие файлы манифеста (dll, rustyrar.exe)
    //    живут в других местах и проверяются своими шагами; расхождение — откат
    let mut version = None;
    if let Some(v) = manifest_value.as_ref() {
        version = v
            .get("packVersion")
            .or_else(|| v.get("version"))
            .and_then(|x| x.as_str())
            .map(|s| s.to_string());
        let files = v.get("files").and_then(|x| x.as_array());
        let hashes = v.get("sha256").and_then(|x| x.as_array());
        if let (Some(files), Some(hashes)) = (files, hashes) {
            let mut hash_by_base: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            for (fname, fhash) in files.iter().zip(hashes.iter()) {
                let (Some(fname), Some(fhash)) = (fname.as_str(), fhash.as_str()) else { continue };
                if fhash.is_empty() {
                    continue;
                }
                let lower = fname.to_ascii_lowercase();
                let base = lower.rsplit('/').next().unwrap_or(&lower).to_string();
                hash_by_base.insert(base, fhash.to_string());
            }
            for (name, _) in extracted.iter().filter(|(n, _)| n.as_str() != PACK_JSON) {
                let lower = name.to_ascii_lowercase();
                let base = lower.rsplit('/').next().unwrap_or(&lower).to_string();
                let Some(fhash) = hash_by_base.get(&base) else { continue };
                let real = sha256_file(&dir.join(name))?;
                if !real.eq_ignore_ascii_case(fhash) {
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err(format!("PACK.json: SHA-256 {name} не сошёлся (файл повреждён)"));
                }
                db::log_event(conn, "index", "info", &format!("OCR-пак: SHA-256 {name} проверен"), None);
            }
        }
    }

    // 5) тумблер + сброс ocr_skipped: пак появился — изображения получают шанс
    //    переизвлечения (замечание №2 из отчёта Ф1: diff видит их неизменными)
    if let Some(v) = set_enabled_to {
        set_enabled(conn, v);
    }
    let now = db::now_ms();
    match conn.execute(
        "UPDATE IdxFile SET state='pending', error=NULL, updatedAt=?1 WHERE state='ocr_skipped' AND ext IN ('jpg','jpeg','png','bmp','webp','tif','tiff')",
        params![now],
    ) {
        Ok(n) if n > 0 => db::log_event(conn, "index", "info", &format!("OCR-пак: {n} изображений возвращены в очередь индексации"), None),
        Ok(_) => {}
        Err(e) => db::log_event(conn, "index", "warning", &format!("OCR-пак: не сбросить очередь изображений — {e}"), None),
    }
    // pdf остаётся ocr_skipped: растеризация pdfium — следующая итерация Ф2
    let _ = conn.execute("UPDATE IdxFile SET error='pdfium', updatedAt=?1 WHERE state='ocr_skipped' AND ext='pdf'", params![now]);

    db::log_event(
        conn,
        "index",
        "success",
        &format!("OCR-пак установлен: версия {}, файлов {}", version.as_deref().unwrap_or("?"), extracted.len()),
        None,
    );
    // sidecar стартует только по требованию (при реальной OCR-задаче)
    Ok(version)
}

// ─────────────── Компоненты пака (манифест PACK.json → components[]) ───────────────

/// Компонент пака для UI вкладки «Пак»: installed считается по файлам,
/// выключение — настройка packDisabled.<id>.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackComponentInfo {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub disabled: bool,
    /// дополнительная строка (имя модели и т.п.)
    pub info: Option<String>,
}

/// Выключен ли компонент (AppSetting packDisabled.<id> = "true").
pub fn component_disabled(conn: &Connection, id: &str) -> bool {
    db::get_setting(conn, &format!("packDisabled.{id}")).as_deref() == Some("true")
}

/// Включить/выключить компонент.
pub fn set_component_disabled(conn: &Connection, id: &str, disabled: bool) {
    let _ = db::set_setting(conn, &format!("packDisabled.{id}"), if disabled { "true" } else { "false" });
}

/// Список паков для GET /api/pack/status: каталоги packs_root с PACK.json
/// («id» внутри) + стандартные слоты ocr/rustyrar, которых ещё нет.
pub fn components(conn: &Connection) -> Vec<PackComponentInfo> {
    let mut out: Vec<PackComponentInfo> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let root = packs_root();
    if let Ok(rd) = fs::read_dir(&root) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for d in dirs {
            let Some(text) = fs_read_small(&d.join(PACK_JSON)) else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or_default().trim().to_string();
            if id.is_empty() {
                continue;
            }
            let name = v.get("name").and_then(|x| x.as_str()).unwrap_or(&id).to_string();
            let files: Vec<String> = v
                .get("files")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|f| f.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            let installed = !files.is_empty() && files.iter().all(|f| d.join(f).is_file());
            let info = v.get("packVersion").and_then(|x| x.as_str()).map(|s| s.to_string());
            seen.push(id.clone());
            out.push(PackComponentInfo { installed, disabled: component_disabled(conn, &id), id, name, info });
        }
    }
    // легаси: единый пак в data_dir\ocr-pack — показываем как слот «ocr»
    let legacy_dir = db::data_dir().unwrap_or_else(|| PathBuf::from(".")).join(PACK_DIR_NAME);
    if !seen.iter().any(|s| s == "ocr") && legacy_dir.join(PACK_JSON).is_file() {
        seen.push("ocr".into());
        out.push(PackComponentInfo {
            installed: installed(),
            disabled: component_disabled(conn, "ocr"),
            id: "ocr".into(),
            name: active_model().map(|m| m.name).filter(|n| !n.is_empty()).unwrap_or_else(|| "Распознавание текста (OCR)".into()),
            info: pack_version(),
        });
    }
    if !seen.iter().any(|s| s == "ocr") {
        out.push(PackComponentInfo {
            installed: false,
            disabled: component_disabled(conn, "ocr"),
            id: "ocr".into(),
            name: "Распознавание текста (OCR)".into(),
            info: None,
        });
    }
    if !seen.iter().any(|s| s == "rustyrar") {
        let installed = crate::ops::pack::rustyrar_path().is_some_and(|p| p.is_file());
        out.push(PackComponentInfo {
            installed,
            disabled: component_disabled(conn, "rustyrar"),
            id: "rustyrar".into(),
            name: "Сжатие архивов (RustyRAR)".into(),
            info: None,
        });
    }
    out
}

/// Удалить один компонент. ocr — полный pack_remove (sidecar, каталог,
/// очередь ocr_pending); rustyrar — убрать exe из папки программы.
pub fn component_remove(conn: &Connection, id: &str) -> Result<(), String> {
    if id == "ocr" {
        // легаси-каталог + packs\ocr + sidecar + сброс очереди
        return pack_remove(conn);
    }
    let dir = packs_root().join(id);
    if dir.is_dir() && dir.join(SERVER_EXE).is_file() {
        sidecar_stop("пак удалён");
    }
    let mut removed = false;
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("не удалить {}: {e}", dir.display()))?;
        removed = true;
    }
    if id == "rustyrar" {
        if let Some(p) = crate::ops::pack::rustyrar_path() {
            if p.is_file() {
                std::fs::remove_file(&p).map_err(|e| format!("не удалить {}: {e}", p.display()))?;
            }
        }
        db::log_event(conn, "system", "info", "Компонент RustyRAR удалён — сжатие архивов работает встроенными средствами (ZIP)", None);
        return Ok(());
    }
    if removed {
        Ok(())
    } else {
        Err(format!("Пак «{id}» не установлен"))
    }
}

/// POST /api/index/ocr-pack/remove: остановить sidecar, убрать файлы,
/// ocr_pending → ocr_skipped (пака больше нет).
pub fn pack_remove(conn: &Connection) -> Result<(), String> {
    sidecar_stop("пак удалён");
    let dir = pack_dir();
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("не удалить {}: {e}", dir.display()))?;
    }
    let multi = packs_root().join("ocr");
    if multi.is_dir() {
        std::fs::remove_dir_all(&multi).map_err(|e| format!("не удалить {}: {e}", multi.display()))?;
    }
    let _ = conn.execute(
        "UPDATE IdxFile SET state='ocr_skipped', error='ocr-pack', updatedAt=?1 WHERE state='ocr_pending'",
        params![db::now_ms()],
    );
    db::log_event(conn, "index", "info", "OCR-пак удалён", None);
    Ok(())
}

pub fn sha256_file(p: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

// ───────────────────────── sidecar llama-server ─────────────────────────

struct Sidecar {
    child: std::process::Child,
    port: u16,
}

static SIDE: Mutex<Option<Sidecar>> = Mutex::new(None);
static LAST_USE: AtomicI64 = AtomicI64::new(0);
static JANITOR: Once = Once::new();

/// Поднять llama-server, если ещё не работает; вернуть порт (127.0.0.1).
/// Ожидает готовности (/health) до HEALTH_WAIT_MS — модель грузится секунды.
pub fn ensure_sidecar() -> Result<u16, String> {
    start_janitor();
    {
        let mut g = SIDE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(sc) = g.as_mut() {
            if sc.child.try_wait().map(|s| s.is_none()).unwrap_or(false) {
                let port = sc.port;
                LAST_USE.store(db::now_ms(), Ordering::Relaxed);
                return Ok(port);
            }
        }
        *g = None; // умер/не было — перезапускаем
    }
    let missing = missing_files();
    if !missing.is_empty() {
        return Err(format!("пак не установлен, не хватает: {}", missing.join(", ")));
    }
    kill_stale_sidecars(); // подобрать осиротевший llama-server прошлого запуска
    let port = free_port()?;
    let dir = pack_dir();
    let log_path = dir.join(SIDE_LOG);
    let (gguf_name, mmproj_name) = model_files();
    let mut cmd = std::process::Command::new(dir.join(SERVER_EXE));
    cmd.arg("-m").arg(dir.join(&gguf_name));
    if let Some(mp) = &mmproj_name {
        cmd.arg("--mmproj").arg(dir.join(mp));
    }
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
    ]);
    // устройство инференса: GPU только при выбранном "gpu" и наличии
    // GPU-бэкенда в паке (ggml-vulkan/cuda); иначе честный fallback на CPU
    let conn = db::open();
    let want_gpu = device(&conn) == "gpu";
    let use_gpu = want_gpu && gpu_supported();
    if want_gpu && !use_gpu {
        db::log_event(&conn, "index", "warning", "OCR: выбран GPU, но в паке нет GPU-сборки llama.cpp — работаем на CPU", None);
    }
    let mode = load_mode(&conn);
    drop(conn);
    if use_gpu {
        cmd.arg("-ngl").arg("99");
    }
    // режим нагрузки: сколько потоков CPU отдать модели
    cmd.arg("--threads").arg(load_threads(&mode).to_string());
    // вывод llama-server — в лог рядом с паком (диагностика падений), не в консоль службы
    match std::fs::OpenOptions::new().create(true).truncate(true).write(true).open(&log_path) {
        Ok(f) => {
            let stderr_clone = f.try_clone().ok();
            cmd.stdout(Stdio::from(f));
            cmd.stderr(stderr_clone.map(Stdio::from).unwrap_or_else(Stdio::null));
        }
        Err(_) => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW; в фоновом режиме — ещё и BELOW_NORMAL_PRIORITY_CLASS
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        if mode == "background" {
            cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        } else {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
    }
    let child = cmd.spawn().map_err(|e| format!("не удалось запустить llama-server: {e}"))?;
    *SIDE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Sidecar { child, port });
    LAST_USE.store(db::now_ms(), Ordering::Relaxed);
    let ram_gb = active_model().and_then(|m| m.ram_gb).unwrap_or(RAM_WARNING_GB);
    db::log_event(&db::open(), "index", "info", &format!("OCR sidecar запущен на 127.0.0.1:{port} (RAM ~{ram_gb} ГБ)"), None);
    match wait_health(port) {
        Ok(()) => Ok(port),
        Err(e) => {
            sidecar_stop("не дождались готовности");
            Err(e)
        }
    }
}

/// Состояние sidecar: (жив, порт). Упавший процесс убирается из слота.
pub fn sidecar_status() -> (bool, Option<u16>) {
    let mut g = SIDE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(sc) = g.as_mut() {
        match sc.child.try_wait() {
            Ok(None) => return (true, Some(sc.port)),
            Ok(Some(code)) => {
                db::log_event(&db::open(), "index", "warning", &format!("OCR sidecar завершился (код {code:?})"), None);
            }
            Err(_) => {}
        }
        *g = None;
    }
    (false, None)
}

/// Остановить sidecar (выход службы, простой > 5 мин, удаление пака).
pub fn sidecar_stop(reason: &str) {
    let sc = SIDE.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(mut sc) = sc {
        let _ = sc.child.kill();
        let _ = sc.child.wait();
        db::log_event(&db::open(), "index", "info", &format!("OCR sidecar остановлен ({reason})"), None);
    }
}

/// Автозапуск при старте службы: пак установлен и тумблер включён.
/// Фоновый поток: init_core не должен ждать загрузку весов.
pub fn autostart(_conn: &Connection) {
    // OCR-модель не запускается заранее: только когда реально нужна задача OCR
}

fn start_janitor() {
    JANITOR.call_once(|| {
        std::thread::Builder::new()
            .name("ocr-janitor".into())
            .spawn(|| loop {
                std::thread::sleep(std::time::Duration::from_millis(JANITOR_TICK_MS as u64));
                let idle = db::now_ms() - LAST_USE.load(Ordering::Relaxed);
                let live = {
                    let mut g = SIDE.lock().unwrap_or_else(|p| p.into_inner());
                    g.as_mut()
                        .map(|sc| sc.child.try_wait().map(|s| s.is_none()).unwrap_or(true))
                        .unwrap_or(false)
                };
                // порог простоя зависит от режима нагрузки (max — не останавливать вовсе)
                let limit = idle_stop_ms(&load_mode(&db::open()));
                if live && idle > limit {
                    sidecar_stop(&format!("простой > {} мин", limit / 60_000));
                }
            })
            .ok();
    });
}

fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .map(|l| l.local_addr().map(|a| a.port()).unwrap_or(0))
        .map_err(|e| format!("нет свободного порта: {e}"))
}

/// /health llama-server: 200 — готов; 503 — модель грузится; 404 (старые сборки
/// без health) и прочие статусы считаем готовностью. Connection refused — ждём.
fn wait_health(port: u16) -> Result<(), String> {
    let url = format!("http://127.0.0.1:{port}/health");
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(HEALTH_WAIT_MS);
    loop {
        match ureq::get(&url).timeout(std::time::Duration::from_secs(2)).call() {
            Ok(_) => return Ok(()),
            Err(ureq::Error::Status(404, _)) => return Ok(()),
            Err(_) => {}
        }
        // процесс мог упасть при загрузке — не ждём таймаут впустую
        let dead = {
            let mut g = SIDE.lock().unwrap_or_else(|p| p.into_inner());
            match g.as_mut() {
                Some(sc) => match sc.child.try_wait() {
                    Ok(Some(st)) => Some(format!("sidecar завершился до готовности ({st:?}); {}", log_tail())),
                    Ok(None) => None,
                    Err(_) => None,
                },
                None => Some("sidecar остановлен".to_string()),
            }
        };
        if let Some(err) = dead {
            return Err(err);
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!("sidecar не поднялся за {} с; {}", HEALTH_WAIT_MS / 1000, log_tail()));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

fn log_tail() -> String {
    let path = pack_dir().join(SIDE_LOG);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let tail: String = text.chars().rev().take(320).collect::<String>().chars().rev().collect();
    let tail = tail.trim();
    if tail.is_empty() {
        format!("лог ocr-pack\\{SIDE_LOG} пуст")
    } else {
        format!("хвост ocr-pack\\{SIDE_LOG}: {}", tail.replace('\n', " | "))
    }
}

/// Осиротевший llama-server прошлого запуска службы (имя уникально принадлежит паку):
/// если мы собираемся стартовать новый — старый обязан освободить ~0.9 ГБ RAM.
#[cfg(windows)]
fn kill_stale_sidecars() {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    unsafe {
        let snap = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(h) => h,
            Err(_) => return,
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let name = String::from_utf16_lossy(&entry.szExeFile);
                let name = name.trim_end_matches('\0');
                if name.eq_ignore_ascii_case(SERVER_EXE) {
                    if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, entry.th32ProcessID) {
                        let _ = TerminateProcess(h, 1);
                        let _ = CloseHandle(h);
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(HANDLE(snap.0));
    }
}

#[cfg(not(windows))]
fn kill_stale_sidecars() {}

// ───────────────────────── OCR изображения через HTTP ─────────────────────────

pub(crate) fn mime_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "bmp" => Some("image/bmp"),
        "webp" => Some("image/webp"),
        "tif" | "tiff" => Some("image/tiff"),
        _ => None,
    }
}

/// Минимальный base64 (std alphabet, с padding) — отдельный крейт не нужен.
fn b64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Тело запроса chat/completions (OpenAI-совместимый формат llama.cpp): image в data-URL.
fn build_ocr_request(mime: &str, b64: &str) -> String {
    serde_json::json!({
        "temperature": 0,
        "messages": [
            {
                "role": "user",
                "content": [
                    { "type": "text", "text": PROMPT },
                    { "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{b64}") } }
                ]
            }
        ]
    })
    .to_string()
}

/// Ответ сервера → текст (content — строка или массив частей).
fn parse_ocr_response(body: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("ответ llama-server не JSON: {e}"))?;
    if let Some(err) = v.get("error") {
        return Err(format!("llama-server: {err}"));
    }
    let content = v
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .ok_or_else(|| "в ответе нет choices[0].message.content".to_string())?;
    match content {
        serde_json::Value::String(s) => Ok(s.clone()),
        serde_json::Value::Array(parts) => {
            let text: Vec<String> = parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()).map(|s| s.to_string()))
                .collect();
            Ok(text.join("\n"))
        }
        _ => Err("content неизвестного формата".into()),
    }
}

/// OCR одного изображения: base64 → chat/completions → текст.
/// Короткий ретрай на транспортные ошибки (модель могла догружаться).
pub fn ocr_image(path: &Path, port: u16) -> Result<String, String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mime = mime_for_ext(&ext).ok_or_else(|| format!("{ext}: не изображение"))?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Err("пустой файл".into());
    }
    LAST_USE.store(db::now_ms(), Ordering::Relaxed);
    let body = build_ocr_request(mime, &b64_encode(&bytes));
    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let mut last_err = String::new();
    for _ in 0..3 {
        match ureq::post(&url).timeout(std::time::Duration::from_secs(HTTP_TIMEOUT_SECS)).send_string(&body) {
            Ok(r) => {
                let text = r.into_string().map_err(|e| format!("чтение ответа: {e}"))?;
                return parse_ocr_response(&text);
            }
            Err(ureq::Error::Status(code, r)) => {
                let detail = r.into_string().unwrap_or_default();
                let short: String = detail.chars().take(200).collect();
                return Err(format!("llama-server HTTP {code}: {short}"));
            }
            Err(e) => {
                last_err = e.to_string();
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
    }
    Err(format!("sidecar не отвечает: {last_err}"))
}

// ───────────────────────── тесты (образец — Ф1) ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;
    use std::io::Write as IoWrite;

    /// Фейковый zip пака: магии корректные, размеры маленькие, SHA-256 честные.
    fn make_pack_zip(path: &Path, with_mmproj: bool, with_pack_json: bool) {
        let f = std::fs::File::create(path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let opts = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut files: Vec<(&str, Vec<u8>)> = vec![
            (SERVER_EXE, b"MZ\x90\x00fake-exe-body".to_vec()),
            (MODEL_GGUF, b"GGUF-fake-model".to_vec()),
        ];
        if with_mmproj {
            files.push((MMPROJ_GGUF, b"GGUF-fake-mmproj".to_vec()));
        }
        if with_pack_json {
            let mut names: Vec<String> = files.iter().map(|(n, _)| n.to_string()).collect();
            let mut hashes: Vec<String> = files.iter().map(|(_, d)| format!("{:x}", Sha256::digest(d))).collect();
            names.push(PACK_JSON.to_string());
            hashes.push(String::new());
            files.push((
                PACK_JSON,
                serde_json::json!({ "version": "test-1.0", "files": names, "sha256": hashes }).to_string().into_bytes(),
            ));
        }
        for (name, data) in &files {
            w.start_file(*name, opts.clone()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    fn env_setup(tag: &str) -> PathBuf {
        let base = testkit::tmp_dir(tag);
        std::fs::create_dir_all(base.join("DiskWarden")).unwrap();
        base
    }

    #[test]
    fn install_remove_roundtrip() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let base = env_setup("ocr-pack-rt");
        let zip_path = base.join("pack.zip");
        make_pack_zip(&zip_path, true, true);
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &base.join("appdata-none").to_string_lossy(), || {
                let conn = db::open();
                assert!(!installed());
                let dto = status_dto(&conn);
                assert!(!dto.installed);
                assert_eq!(dto.status, "not-installed");
                assert!(dto.message.is_some());
                assert!((dto.ram_warning_gb - RAM_WARNING_GB).abs() < f64::EPSILON);

                let version = pack_install(&conn, &zip_path.to_string_lossy(), Some(true)).unwrap();
                assert_eq!(version.as_deref(), Some("test-1.0"));
                let dir = pack_dir();
                assert!(dir.join(SERVER_EXE).is_file());
                assert!(dir.join(MODEL_GGUF).is_file());
                assert!(dir.join(MMPROJ_GGUF).is_file());
                let dto = status_dto(&conn);
                assert!(dto.installed);
                assert_eq!(dto.status, "ok");
                assert!(dto.missing.is_empty());
                assert_eq!(dto.version.as_deref(), Some("test-1.0"));
                assert!(dto.enabled);
                assert!(!dto.running);
                assert_eq!(dto.port, None);

                pack_remove(&conn).unwrap();
                assert!(!dir.exists());
                let dto = status_dto(&conn);
                assert!(!dto.installed);
                assert_eq!(dto.status, "not-installed");
            });
        });
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn install_incomplete_zip_fails() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let base = env_setup("ocr-pack-miss");
        let zip_path = base.join("pack.zip");
        // вес-файл llama-server.exe отсутствует — установка должна падать
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            w.start_file(MODEL_GGUF, opts.clone()).unwrap();
            w.write_all(b"GGUF-fake-model").unwrap();
            w.finish().unwrap();
        }
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &base.join("appdata-none").to_string_lossy(), || {
                let conn = db::open();
                let err = pack_install(&conn, &zip_path.to_string_lossy(), None).unwrap_err();
                assert!(err.contains(SERVER_EXE), "ожидали список недостающего: {err}");
                assert!(!pack_dir().exists(), "каталог пака при неудаче не остаётся");
                assert_eq!(status_dto(&conn).status, "not-installed");
            });
        });
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn install_resets_ocr_skipped() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let base = env_setup("ocr-pack-reset");
        let zip_path = base.join("pack.zip");
        make_pack_zip(&zip_path, true, false);
        let tree = base.join("vol");
        std::fs::create_dir_all(&tree).unwrap();
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &base.join("appdata-none").to_string_lossy(), || {
                let conn = db::open();
                let sid = db::new_id();
                conn.execute(
                    "INSERT INTO IdxSource(id,kind,path,enabled,auto,createdAt) VALUES(?1,'folder','x',1,0,?2)",
                    params![sid, db::now_ms()],
                )
                .unwrap();
                let put = |name: &str, ext: &str, state: &str, err: &str| {
                    conn.execute(
                        "INSERT INTO IdxFile(id,sourceId,path,name,ext,sizeBytes,modifiedAt,state,error,updatedAt) \
                         VALUES(?1,?2,?3,?4,?5,1,1,?6,?7,?8)",
                        params![db::new_id(), sid, tree.join(name).to_string_lossy(), name, ext, state, err, db::now_ms()],
                    )
                    .unwrap();
                };
                put("img.png", "png", "ocr_skipped", "ocr-pack");
                put("doc.pdf", "pdf", "ocr_skipped", "ocr-pack");

                pack_install(&conn, &zip_path.to_string_lossy(), None).unwrap();
                let (st, err): (String, Option<String>) = conn
                    .query_row("SELECT state, error FROM IdxFile WHERE name='img.png'", [], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap();
                assert_eq!((st.as_str(), err.as_deref()), ("pending", None), "png возвращён в очередь");
                let (st, err): (String, Option<String>) = conn
                    .query_row("SELECT state, error FROM IdxFile WHERE name='doc.pdf'", [], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap();
                assert_eq!(st, "ocr_skipped", "pdf ждёт pdfium");
                assert_eq!(err.as_deref(), Some("pdfium"));

                // remove возвращает ocr_pending → ocr_skipped
                conn.execute(
                    "UPDATE IdxFile SET state='ocr_pending', error='sidecar' WHERE name='img.png'",
                    [],
                )
                .unwrap();
                pack_remove(&conn).unwrap();
                let (st, err): (String, Option<String>) = conn
                    .query_row("SELECT state, error FROM IdxFile WHERE name='img.png'", [], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap();
                assert_eq!((st.as_str(), err.as_deref()), ("ocr_skipped", Some("ocr-pack")));
            });
        });
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sidecar_without_pack_does_not_panic() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let base = env_setup("ocr-pack-sidecar");
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &base.join("appdata-none").to_string_lossy(), || {
                // пака нет: ensure вернёт Err со списком, статус пустой, повтор безопасен
                let err = ensure_sidecar().unwrap_err();
                assert!(err.contains(SERVER_EXE), "ожидали упоминание llama-server: {err}");
                assert_eq!(sidecar_status(), (false, None));
                let err2 = ensure_sidecar().unwrap_err();
                assert!(err2.contains(SERVER_EXE));
                assert_eq!(sidecar_status(), (false, None));
                // остановка при пустом слоте — no-op без паники
                sidecar_stop("тест");
            });
        });
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ocr_http_roundtrip_and_parsers() {
        // 1) чистые парсеры
        let req = build_ocr_request("image/png", "QUJD");
        assert!(req.contains("\"temperature\":0") || req.contains("\"temperature\": 0"));
        assert!(req.contains("data:image/png;base64,QUJD"));
        let ok = parse_ocr_response(r#"{"choices":[{"message":{"content":"текст со скана"}}]}"#).unwrap();
        assert_eq!(ok, "текст со скана");
        let arr = parse_ocr_response(r#"{"choices":[{"message":{"content":[{"type":"text","text":"а"},{"type":"text","text":"б"}]}}]}"#).unwrap();
        assert_eq!(arr, "а\nб");
        assert!(parse_ocr_response(r#"{"error":"модель не загружена"}"#).is_err());
        assert!(parse_ocr_response("не json").is_err());

        // 2) HTTP-круг: локальный фейковый llama-server на случайном порту
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let img = std::env::temp_dir().join(format!("dw-ocr-test-{}.png", std::process::id()));
        std::fs::write(&img, b"\x89PNG fake bytes").unwrap();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 65536];
            let mut got = 0usize;
            loop {
                let n = std::io::Read::read(&mut sock, &mut buf[got..]).unwrap();
                if n == 0 {
                    break;
                }
                got += n;
                let head_end = buf[..got].windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
                if let Some(h) = head_end {
                    let head = String::from_utf8_lossy(&buf[..h]).to_lowercase();
                    let clen: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                        .unwrap_or(0);
                    if got >= h + clen {
                        break;
                    }
                }
            }
            let req = String::from_utf8_lossy(&buf).to_string();
            assert!(req.contains("/v1/chat/completions"), "запрос должен идти в chat/completions");
            assert!(req.contains("data:image/png;base64,"), "image в data-URL");
            let body = r#"{"choices":[{"message":{"content":"Привет из фейкового сервера"}}]}"#.as_bytes();
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            sock.write_all(resp.as_bytes()).unwrap();
            sock.write_all(body).unwrap();
        });
        let got = ocr_image(&img, port).unwrap();
        server.join().unwrap();
        assert_eq!(got, "Привет из фейкового сервера");
        let _ = std::fs::remove_file(&img);
    }

    #[test]
    fn b64_matches_known_vectors() {
        assert_eq!(b64_encode(b""), "");
        assert_eq!(b64_encode(b"f"), "Zg==");
        assert_eq!(b64_encode(b"fo"), "Zm8=");
        assert_eq!(b64_encode(b"foo"), "Zm9v");
        assert_eq!(b64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(b64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(b64_encode(b"foobar"), "Zm9vYmFy");
    }
}
