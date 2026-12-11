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
use std::path::Path;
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
    let name = format!("DiskWarden-Setup-{tag}.exe");
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"].as_str() == Some(name.as_str())))
        .ok_or_else(|| format!("в релизе нет файла {name}"))?;
    let url = asset["browser_download_url"].as_str().ok_or("у файла релиза нет ссылки")?.to_string();
    let size = asset["size"].as_i64().unwrap_or(0);
    Ok(Release { tag, html_url, setup_name: name, setup_url: url, size })
}

/// Проверка: последний релиз против текущей версии. Кэш + авто-режим (TTL час).
pub fn check_latest(force: bool) -> Result<UpdateInfo, String> {
    if !force {
        let guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, info)) = guard.as_ref() {
            if at.elapsed() < CACHE_TTL {
                return Ok(info.clone());
            }
        }
    }
    let rel = fetch_release()?;
    let current = crate::routes::VERSION.to_string();
    let info = UpdateInfo {
        available: ver_cmp(&rel.tag, &current) > 0,
        tag: rel.tag,
        url: rel.html_url,
        current,
    };
    let mut guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    *guard = Some((Instant::now(), info.clone()));
    Ok(info)
}

/// Скачивание установщика с перебором зеркал (официальный URL первым),
/// сверка размера с манифестом релиза — целостность без хэшей.
fn download_setup(rel: &Release, dest: &Path) -> Result<(), String> {
    let mut candidates = vec![rel.setup_url.clone()];
    for m in DOWNLOAD_MIRRORS {
        candidates.push(format!("{m}{}", rel.setup_url));
    }
    let mut last_err = String::from("нет доступных источников");
    for cand in &candidates {
        match curl_bytes(&[cand.as_str()]) {
            Ok(bytes) => {
                if rel.size > 0 && bytes.len() as i64 != rel.size {
                    last_err = format!("скачалось не полностью: {} из {} байт", bytes.len(), rel.size);
                    continue;
                }
                std::fs::write(dest, &bytes).map_err(|e| format!("не записать установщик: {e}"))?;
                return Ok(());
            }
            Err(e) => {
                last_err = e;
                continue;
            }
        }
    }
    Err(last_err)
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

    // 4) маркер режима обновления — по нему (и ключу /UPDATE) установщик
    //    понимает, что это апдейт: закроет программу, поставит новую, запустит её
    std::fs::write(dir.join("update.flag"), b"1").map_err(|e| format!("не записать маркер: {e}"))?;

    // 5) тихая установка с ключом обновления; установщик сам закроет экземпляр
    //    и запустит новую версию
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "start", "", &format!("{}", setup.display()), "/UPDATE", "/S"]);
    cmd.creation_flags(0x0800_0000);
    cmd.spawn().map_err(|e| format!("не запустить установщик: {e}"))?;
    Ok(())
}
