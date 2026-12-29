// Единый пак компонентов (OCR-модель + llama-server + RustyRAR одним zip).
//
// - установка из zip: POST /api/pack/install {zipPath} — OCR-часть ставится
//   штатным ocr_pack::pack_install (валидация имён/магий/SHA-256 по PACK.json),
//   rustyrar.exe кладётся рядом с программой (где его ищет ops::archive::rustyrar_exe);
// - установка из GitHub: POST /api/pack/install-github — фоновый поток скачивает
//   zip пака из последнего релиза (PowerShell, HTTPS из руста недоступен) и
//   устанавливает его; статус — GET /api/pack/install-status (AppSetting);
// - сборка: build-release.bat упаковывает build\pack\ в dst\DiskWarden-Pack-<версия>.zip.

use crate::db;
use rusqlite::Connection;
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const GH_API: &str = "https://api.github.com/repos/suzcuaru/DiskWarden/releases/latest";
const RUSTYRAR_EXE: &str = "rustyrar.exe";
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

/// Установка единого пака из zip: OCR-часть обязательна, RustyRAR — кладётся
/// рядом с программой (без него сжатие 7z/tar работает через builtin ZIP).
pub fn unified_install(conn: &Connection, zip_path: &str) -> Result<PackInstallReport, String> {
    let z = zip_path.trim().trim_matches('"').to_string();
    if z.is_empty() {
        return Err("Укажите zipPath".into());
    }
    // 1) OCR-часть (валидация + SHA-256 внутри pack_install)
    let ocr_version = crate::ops::ocr_pack::pack_install(conn, &z, None)?;
    // 2) RustyRAR: если в zip есть — ставим; нет — пак старого образца, не ошибка
    let mut rep = PackInstallReport { ocr_version, rustyrar: false, rustyrar_path: None };
    if let Some(entry) = find_zip_entry(&z, RUSTYRAR_EXE)? {
        if let Some(dir) = exe_dir() {
            let out = dir.join(RUSTYRAR_EXE);
            extract_zip_entry(&z, &entry, &out)?;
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

/// Фоновое задание установки: None — сначала скачать из GitHub, Some(zip) —
/// установить готовый zip. Статус пишется в AppSetting (install_status).
fn spawn_install_job(zip: Option<PathBuf>) {
    JOB_RUNNING.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        let conn = db::open();
        let run = || -> Result<PackInstallReport, String> {
            match zip {
                Some(z) => {
                    set_status(&conn, "installing", &z.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
                    unified_install(&conn, &z.to_string_lossy())
                }
                None => {
                    set_status(&conn, "downloading", "");
                    let tmp = db::data_dir()
                        .unwrap_or_else(std::env::temp_dir)
                        .join("pack-download.zip");
                    let _ = fs::remove_file(&tmp);
                    let asset = gh_download(&tmp)?;
                    set_status(&conn, "installing", &asset);
                    let rep = unified_install(&conn, &tmp.to_string_lossy())?;
                    let _ = fs::remove_file(&tmp);
                    Ok(rep)
                }
            }
        };
        match run() {
            Ok(rep) => set_status(
                &conn,
                "done",
                &format!(
                    "OCR {}{}",
                    rep.ocr_version.as_deref().unwrap_or("?"),
                    if rep.rustyrar { " · RustyRAR установлен" } else { " · RustyRAR не найден в паке" }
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
    spawn_install_job(Some(PathBuf::from(&z)));
    Ok(())
}

/// Запустить установку пака из последнего релиза GitHub (фоновый поток).
pub fn install_from_github(conn: &Connection) -> Result<(), String> {
    let (st, _) = install_status(conn);
    if st == "downloading" || st == "installing" {
        return Err("Установка пака уже идёт".into());
    }
    spawn_install_job(None);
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

/// Скачать zip пака из последнего релиза через PowerShell (HTTPS из руста
/// недоступен: ureq собран без TLS). Возвращает имя скачанного файла.
#[cfg(windows)]
fn gh_download(out: &Path) -> Result<String, String> {
    use std::process::Command;
    let out_str = out.to_string_lossy().replace('\'', "");
    let script = format!(
        "$ProgressPreference='SilentlyContinue'\n\
         $ErrorActionPreference='Stop'\n\
         $h = @{{ 'User-Agent' = 'DiskWarden' }}\n\
         $r = Invoke-RestMethod -Uri '{}' -Headers $h -TimeoutSec 60\n\
         $a = $r.assets | Where-Object {{ $_.name -match '(?i)pack.*\\.zip$' }} | Select-Object -First 1\n\
         if (-not $a) {{ throw 'v poslednem relize net zip paka' }}\n\
         Invoke-WebRequest -Uri $a.browser_download_url -OutFile '{}' -Headers $h -TimeoutSec 600\n\
         Write-Output $a.name\n",
        GH_API, out_str
    );
    let dir = db::data_dir().unwrap_or_else(std::env::temp_dir);
    let ps = dir.join("pack-gh-download.ps1");
    fs::write(&ps, script).map_err(|e| format!("{}/pack-gh-download.ps1: {e}", dir.display()))?;
    // Вывод — в файлы, процесс — с жёстким лимитом времени: при недоступном
    // GitHub загрузка не должна висеть вечно в состоянии «Скачивание…».
    let out_file = dir.join("pack-gh.stdout");
    let err_file = dir.join("pack-gh.stderr");
    let _ = fs::remove_file(&out_file);
    let _ = fs::remove_file(&err_file);
    let stdout = fs::File::create(&out_file).map_err(|e| format!("{}: {e}", out_file.display()))?;
    let stderr = fs::File::create(&err_file).map_err(|e| format!("{}: {e}", err_file.display()))?;
    let spawn = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&ps)
        .stdout(stdout)
        .stderr(stderr)
        .spawn();
    let mut child = match spawn {
        Ok(c) => c,
        Err(e) => {
            let _ = fs::remove_file(&ps);
            return Err(format!("powershell: {e}"));
        }
    };
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if started.elapsed() > std::time::Duration::from_secs(600) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = fs::remove_file(&ps);
                    let _ = fs::remove_file(&out_file);
                    let _ = fs::remove_file(&err_file);
                    let _ = fs::remove_file(out);
                    return Err("GitHub: превышено время ожидания загрузки (10 мин) — проверьте доступ к GitHub и попробуйте снова".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Err(e) => {
                let _ = fs::remove_file(&ps);
                return Err(format!("powershell: {e}"));
            }
        }
    };
    let _ = fs::remove_file(&ps);
    let stdout_text = fs::read_to_string(&out_file).unwrap_or_default();
    let stderr_text = fs::read_to_string(&err_file).unwrap_or_default();
    let _ = fs::remove_file(&out_file);
    let _ = fs::remove_file(&err_file);
    if !status.success() {
        let _ = fs::remove_file(out);
        // человекочитаемая ошибка: последняя содержательная строка stderr;
        // текст внутри .ps1 — ASCII (PowerShell 5.1 читает без BOM как ANSI), русские
        // формулировки подставляем здесь
        let raw = stderr_text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("сбой загрузки");
        let short = if raw.contains("net zip paka") {
            "в последнем релизе нет zip пака"
        } else {
            raw
        };
        return Err(format!("GitHub: {short}"));
    }
    let name = stdout_text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("pack.zip")
        .trim()
        .to_string();
    Ok(name)
}

#[cfg(not(windows))]
fn gh_download(_out: &Path) -> Result<String, String> {
    Err("Установка из GitHub поддерживается только в Windows".into())
}
