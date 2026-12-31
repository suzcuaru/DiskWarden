// Самообновление: программа скачивает установщик из последнего GitHub-релиза,
// кладёт рядом маркер update.flag и запускает его тихо (/UPDATE /S).
// Дальше работает сам установщик (см. installer.nsh): PREINSTALL-хук закрывает
// работающий экземпляр, ставится новая версия, POSTINSTALL-хук удаляет мусор
// от обновления (папку update) и запускает свежую программу — миграция базы
// выполняется штатно при её старте, журнал живёт по своему сроку хранения.
//
// Зеркала GitHub в авто-режиме: проверка и скачивание перебирают несколько
// источников по порядку — официальный GitHub первым, затем зеркала-прокси;
// первое сработавшее (с верным размером файла) используется. Результат
// проверки кэшируется на час, чтобы не нагружать GitHub.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const RELEASE_API: &str = "https://api.github.com/repos/suzcuaru/DiskWarden/releases/latest";

// Зеркала-прокси для скачивания установщика (официальный URL — первым в списке).
const DOWNLOAD_MIRRORS: &[&str] = &[
    "https://gh-proxy.com/",
    "https://mirror.ghproxy.com/",
    "https://ghproxy.net/",
];

const CACHE_TTL: Duration = Duration::from_secs(3600);

/// Результат проверки обновлений (отдаётся фронту).
#[derive(Clone, Serialize)]
pub struct UpdateInfo {
    pub available: bool,
    pub tag: String,
    pub url: String,
    pub current: String,
    /// источник: local (папка обновлений) или github
    pub source: String,
}

struct Release {
    tag: String,
    html_url: String,
    setup_name: String,
    setup_url: String,
    size: i64,
}

// Кэш последней проверки (авто-режим): не обращения к GitHub чаще раза в час.
static CACHE: Mutex<Option<(Instant, UpdateInfo)>> = Mutex::new(None);

/// curl.exe (штатный в Windows 10+) → байты ответа; HTTP-ошибки не проходят (--fail).
fn curl_bytes(args: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = std::process::Command::new("curl.exe");
    cmd.args(args).arg("--fail").arg("--location").arg("--silent").arg("--show-error");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("curl.exe недоступен: {e}"))?;
    if !out.status.success() {
        return Err(format!("curl: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

/// Сравнение версий «2.7.0»: >0 — a новее b.
fn ver_cmp(a: &str, b: &str) -> i32 {
    let pa: Vec<u32> = a.split('.').filter_map(|x| x.trim().parse().ok()).collect();
    let pb: Vec<u32> = b.split('.').filter_map(|x| x.trim().parse().ok()).collect();
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x != y {
            return if x > y { 1 } else { -1 };
        }
    }
    0
}

/// Метаданные последнего релиза + ссылка на нашего Setup-установщика.
fn fetch_release() -> Result<Release, String> {
    let meta = curl_bytes(&["-H", "Accept: application/vnd.github+json", RELEASE_API])?;
    let v: serde_json::Value = serde_json::from_slice(&meta).map_err(|e| format!("ответ GitHub не JSON: {e}"))?;
    let tag = v["tag_name"].as_str().ok_or("в ответе GitHub нет тега релиза")?.trim().trim_start_matches('v').to_string();
    let html_url = v["html_url"].as_str().unwrap_or("https://github.com/suzcuaru/DiskWarden/releases").to_string();
    // Единый установщик сам определяет редакцию и режим ОС. Старые имена
    // (Desktop/Server) оставлены как запасной вариант для прежних релизов.
    let names = [
        format!("DiskWarden-Setup-{tag}.exe"),
        format!("DiskWarden-Desktop-Setup-{tag}.exe"),
        format!("DiskWarden-Server-Setup-{tag}.exe"),
    ];
    let assets = v["assets"].as_array();
    let found = names.iter().find_map(|name| {
        assets
            .and_then(|a| a.iter().find(|a| a["name"].as_str() == Some(name.as_str())))
            .map(|a| (name.clone(), a))
    });
    let (name, asset) = found.ok_or_else(|| format!("в релизе нет файла {}", names[0]))?;
    let url = asset["browser_download_url"].as_str().ok_or("у файла релиза нет ссылки")?.to_string();
    let size = asset["size"].as_i64().unwrap_or(0);
    Ok(Release { tag, html_url, setup_name: name, setup_url: url, size })
}

/// Папка локальных обновлений из настроек.
pub fn local_folder() -> Option<PathBuf> {
    let conn = crate::db::open();
    let v = crate::db::get_setting(&conn, "updateFolder").unwrap_or_default();
    let t = v.trim();
    if t.is_empty() { None } else { Some(PathBuf::from(t)) }
}

/// Версия из имени установщика: DiskWarden-Setup-2.8.5.exe (или ...-v2.8.5.exe).
fn version_from_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe")?;
    let idx = stem.find("setup-")?;
    let mut ver = stem[idx + 6..].trim_start_matches('v');
    if let Some((v, _)) = ver.split_once('-') { ver = v; }
    if ver.is_empty() || !ver.contains('.') { return None; }
    if ver.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        Some(ver.to_string())
    } else {
        None
    }
}

/// Новейший локальный установщик новее текущей версии: (версия, путь).
pub fn local_candidate() -> Option<(String, PathBuf)> {
    let dir = local_folder()?;
    let rd = std::fs::read_dir(&dir).ok()?;
    let cur = crate::routes::VERSION;
    let mut best: Option<(String, PathBuf, std::time::SystemTime)> = None;
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() { continue; }
        let name = e.file_name().to_string_lossy().to_string();
        let Some(ver) = version_from_name(&name) else { continue; };
        if ver_cmp(&ver, cur) <= 0 { continue; }
        let mt = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        let better = match &best {
            None => true,
            Some((bv, _, bt)) => {
                let c = ver_cmp(&ver, bv);
                c > 0 || (c == 0 && mt > *bt)
            }
        };
        if better { best = Some((ver, p, mt)); }
    }
    best.map(|(v, p, _)| (v, p))
}

/// Проверка: последний релиз против текущей версии. Кэш + авто-режим (TTL час).
pub fn check_latest(force: bool) -> Result<UpdateInfo, String> {
    let current = crate::routes::VERSION.to_string();
    // Локальная папка обновлений имеет приоритет: если там лежит установщик
    // новее текущей версии — обновляемся из неё, без обращения к GitHub.
    if let Some((ver, path)) = local_candidate() {
        let info = UpdateInfo {
            available: true,
            tag: ver,
            url: path.display().to_string(),
            current,
            source: "local".into(),
        };
        let mut guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some((Instant::now(), info.clone()));
        return Ok(info);
    }
    // При подключённом DWM проверка GitHub не выполняется: обновления через DWM.
    if !force && dwm_update_mode() {
        return Ok(UpdateInfo {
            available: false,
            tag: String::new(),
            url: String::new(),
            current,
            source: "github".into(),
        });
    }
    if !force {
        let guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, info)) = guard.as_ref() {
            if at.elapsed() < CACHE_TTL {
                return Ok(info.clone());
            }
        }
    }
    let rel = fetch_release()?;
    let info = UpdateInfo {
        available: ver_cmp(&rel.tag, &current) > 0,
        tag: rel.tag,
        url: rel.html_url,
        current,
        source: "github".into(),
    };
    let mut guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    *guard = Some((Instant::now(), info.clone()));
    Ok(info)
}

/// сверка размера с манифестом релиза — целостность без хэшей.
/// Скачивает в файл `setup.part`, по мере роста файла обновляет прогресс.
fn download_setup(rel: &Release, dest: &Path) -> Result<(), String> {
    let mut candidates = vec![rel.setup_url.clone()];
    for m in DOWNLOAD_MIRRORS {
        candidates.push(format!("{m}{}", rel.setup_url));
    }
    let total = rel.size.max(0) as u64;
    let mut last_err = String::from("нет доступных источников");
    for cand in &candidates {
        let part = dest.with_extension("part");
        let _ = std::fs::remove_file(&part);
        {
            let mut g = PROG.lock().unwrap_or_else(|p| p.into_inner());
            g.pct = 0;
            g.total = total;
        }
        match download_to_file(cand, &part) {
            Ok(()) => {
                let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                if total > 0 && got != total {
                    last_err = format!("скачалось не полностью: {got} из {total} байт");
                    let _ = std::fs::remove_file(&part);
                    continue;
                }
                if std::fs::rename(&part, dest).is_err() {
                    std::fs::copy(&part, dest).map_err(|e| format!("не записать установщик: {e}"))?;
                    let _ = std::fs::remove_file(&part);
                }
                return Ok(());
            }
            Err(e) => {
                last_err = e;
                let _ = std::fs::remove_file(&part);
                continue;
            }
        }
    }
    Err(last_err)
}

/// curl.exe качает в файл; прогресс — по размеру файла.
fn download_to_file(url: &str, part: &Path) -> Result<(), String> {
    let mut cmd = std::process::Command::new("curl.exe");
    cmd.arg("--fail")
        .arg("--location")
        .arg("--silent")
        .arg("--show-error")
        .arg("--connect-timeout")
        .arg("20")
        .arg("--output")
        .arg(part)
        .arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("curl.exe недоступен: {e}"))?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("curl: код {}", status.code().unwrap_or(-1)))
                };
            }
            Ok(None) => {
                let got = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
                {
                    let mut g = PROG.lock().unwrap_or_else(|p| p.into_inner());
                    if g.total > 0 {
                        g.pct = ((got.saturating_mul(100)) / g.total).min(100) as u8;
                    }
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            Err(e) => return Err(format!("curl.exe: {e}")),
        }
    }
}

/// Прохождение установки обновления (отдаётся фронту для индикатора в футере).
#[derive(Clone, Serialize)]
pub struct Progress {
    /// idle | downloading | installing | error
    pub state: String,
    /// 0..100
    pub pct: u8,
    pub error: String,
}

struct Prog {
    state: &'static str,
    pct: u8,
    error: String,
    /// полный размер установщика, байты (для пересчёта процента)
    total: u64,
}

static PROG: Mutex<Prog> = Mutex::new(Prog { state: "idle", pct: 0, error: String::new(), total: 0 });

static CHECKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn set_progress(state: &'static str, pct: u8, error: &str) {
    let mut g = PROG.lock().unwrap_or_else(|p| p.into_inner());
    g.state = state;
    g.pct = pct;
    g.error = error.to_string();
}

/// Текущее состояние скачивания/установки обновления.
pub fn progress() -> Progress {
    let g = PROG.lock().unwrap_or_else(|p| p.into_inner());
    Progress { state: g.state.to_string(), pct: g.pct, error: g.error.clone() }
}

/// Результат последней проверки из кэша (без сети): для индикатора в футере.
pub fn cached_info() -> Option<UpdateInfo> {
    let guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    guard.as_ref().filter(|(at, _)| at.elapsed() < CACHE_TTL).map(|(_, i)| i.clone())
}

/// Проверка без блокировки: свежий кэш — сразу; иначе проверка уходит в фон
/// (один поток на процесс), а пока отдаётся кэш, если он есть.
pub fn check_in_background() -> Option<UpdateInfo> {
    // Пока служба подключена к DWM, обновления приходят оттуда — локальная
    // проверка GitHub отключается автоматически.
    if dwm_update_mode() {
        return None;
    }
    let info = cached_info();
    if info.is_none() && !CHECKING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(|| {
            let _ = check_latest(false);
            CHECKING.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }
    info.or_else(|| CACHE.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|(_, i)| i.clone()))
}

/// Запустить скачивание и установку обновления в фоне (не блокирует запрос):
/// прогресс — через progress(). Повторный вызов во время установки игнорируется.
pub fn start_download_and_launch() -> Result<(), String> {
    {
        let mut g = PROG.lock().unwrap_or_else(|p| p.into_inner());
        if g.state == "downloading" || g.state == "installing" {
            return Ok(());
        }
        g.state = "downloading";
        g.pct = 0;
        g.error = String::new();
        g.total = 0;
    }
    std::thread::spawn(|| match download_and_launch() {
        Ok(()) => set_progress("installing", 100, ""),
        Err(e) => set_progress("error", 0, &e),
    });
    Ok(())
}

/// Скачать установщик из последнего релиза и запустить его в режиме обновления.
/// Ok — установщик запущен и всё сделает сам; Err — текст для тоста.
pub fn download_and_launch() -> Result<(), String> {
    #[cfg(windows)]
    {
        return download_and_launch_windows();
    }
    #[cfg(not(windows))]
    {
        return Err("обновление через установщик поддерживается только в Windows".into());
    }
}

#[cfg(windows)]
fn download_and_launch_windows() -> Result<(), String> {
    // Локальный установщик из папки обновлений — без скачивания.
    if let Some((_ver, setup)) = local_candidate() {
        return launch_windows_installer(&setup);
    }
    // 1) метаданные последнего релиза
    let rel = fetch_release()?;

    // 2) папка обновления: старое содержимое — мусор, удаляем
    let dir = crate::db::data_dir()
        .map(|d| d.join("update"))
        .ok_or("не найдена папка данных")?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("не создать {}: {e}", dir.display()))?;
    let setup = dir.join(&rel.setup_name);

    // 3) скачивание с перебором зеркал + сверка размера
    download_setup(&rel, &setup)?;

    // 4-5) маркер режима обновления и тихий запуск установщика
    launch_windows_installer(&setup)
}

/// Тихий запуск установщика в режиме обновления: маркер update.flag в
/// data_dir\update + запуск с /UPDATE /S (установщик сам закроет программу,
/// поставит новую версию и запустит её; прав администратора у службы хватает).
#[cfg(windows)]
fn launch_windows_installer(setup: &Path) -> Result<(), String> {
    let dir = crate::db::data_dir()
        .map(|d| d.join("update"))
        .ok_or("не найдена папка данных")?;
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("update.flag"), b"1").map_err(|e| format!("не записать маркер: {e}"))?;
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "start", "", &format!("{}", setup.display()), "/UPDATE", "/S"]);
    cmd.creation_flags(0x0800_0000);
    cmd.spawn().map_err(|e| format!("не запустить установщик: {e}"))?;
    Ok(())
}

/// Фоновый монитор папки локальных обновлений: раз в 15 секунд проверяет
/// папку updateFolder (если включена автопроверка) и при появлении установщика
/// новее текущей версии запускает тихое обновление без участия пользователя.
pub fn spawn_local_watcher() {
    static WATCH: std::sync::Once = std::sync::Once::new();
    static LAST_AUTO: Mutex<Option<String>> = Mutex::new(None);
    WATCH.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(15));
            let (enabled, folder_set) = {
                let conn = crate::db::open();
                let cfg = crate::db::get_settings(&conn);
                (cfg.auto_update_check, !cfg.update_folder.trim().is_empty())
            };
            if !enabled || !folder_set { continue; }
            if let Some((ver, path)) = local_candidate() {
                let key = format!("{}|{}", ver, path.display());
                let already = { LAST_AUTO.lock().map(|g| g.as_deref() == Some(key.as_str())).unwrap_or(false) };
                if already { continue; }
                if let Ok(mut g) = LAST_AUTO.lock() { *g = Some(key); }
                let _ = check_latest(true);
                let _ = start_download_and_launch();
            } else if let Ok(mut g) = LAST_AUTO.lock() {
                *g = None;
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ver_cmp_orders_versions() {
        assert_eq!(ver_cmp("2.7.1", "2.7.0"), 1);
        assert_eq!(ver_cmp("2.7.0", "2.7.1"), -1);
        assert_eq!(ver_cmp("2.7.0", "2.7.0"), 0);
        // незначимые нули в хвосте
        assert_eq!(ver_cmp("2.7", "2.7.0"), 0);
        assert_eq!(ver_cmp("2.7.0", "2.7"), 0);
        // численное сравнение, а не лексикографическое
        assert_eq!(ver_cmp("10.0", "9.9"), 1);
        assert_eq!(ver_cmp("2.8.0", "2.7.9"), 1);
        assert_eq!(ver_cmp("1.0.0", "2.0.0"), -1);
    }
}

/// true — служба настроена на DWM-сервер и сейчас подключена к нему
/// (обновления приходят через DWM, локальная проверка отключена).
fn dwm_update_mode() -> bool {
    let conn = crate::db::open();
    let server = crate::db::get_setting(&conn, "dwmServer").unwrap_or_default();
    if server.trim().is_empty() {
        return false;
    }
    crate::db::get_setting(&conn, "dwmStatus")
        .map(|s| s == "connected")
        .unwrap_or(false)
}
