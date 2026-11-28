// Веб-доступ и локализация на стороне ядра:
//  - пароль для полного доступа из локальной сети, сеансы, ключ API;
//  - адреса, по которым интерфейс открывается из браузера на другом устройстве;
//  - правило брандмауэра Windows при включении доступа из сети;
//  - пользовательские файлы локализации (locales/*.json).
#![allow(dead_code)]

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const DEFAULT_WEB_PORT: i64 = 8477;
const SESSION_TTL: Duration = Duration::from_secs(60 * 60 * 24 * 30);
pub const SESSION_COOKIE: &str = "dw_session";

/// Сеансы полного доступа: токен → момент последней активности.
#[derive(Default)]
pub struct Sessions {
    inner: Mutex<HashMap<String, Instant>>,
}

impl Sessions {
    pub fn insert(&self, token: String) {
        if let Ok(mut m) = self.inner.lock() {
            m.insert(token, Instant::now());
        }
    }

    pub fn clear(&self) {
        if let Ok(mut m) = self.inner.lock() {
            m.clear();
        }
    }

    pub fn remove(&self, token: &str) {
        if let Ok(mut m) = self.inner.lock() {
            m.remove(token);
        }
    }

    pub fn is_valid(&self, token: &str) -> bool {
        let Ok(mut m) = self.inner.lock() else { return false };
        match m.get_mut(token) {
            Some(t) if t.elapsed() < SESSION_TTL => {
                *t = Instant::now();
                true
            }
            Some(_) => {
                m.remove(token);
                false
            }
            None => false,
        }
    }
}

pub fn random_hex(bytes: usize) -> String {
    // два UUID v4 дают 244 случайных бита — достаточно для ключа и токена сеанса
    let a = uuid::Uuid::new_v4().simple().to_string();
    let b = uuid::Uuid::new_v4().simple().to_string();
    let hex = format!("{a}{b}");
    hex[..bytes * 2].to_string()
}

/// Хеш пароля в виде "соль:hex(sha256(соль + пароль))".
pub fn hash_password(password: &str) -> String {
    let salt = random_hex(16);
    format!("{salt}:{}", digest(&salt, password))
}

pub fn verify_password(stored: &str, password: &str) -> bool {
    stored.split_once(':').map(|(salt, _)| digest(salt, password) == stored[salt.len() + 1..]).unwrap_or(false)
}

fn digest(salt: &str, password: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(password.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Ключ API — только шестнадцатеричные символы, без разделителей.
pub fn new_api_key() -> String {
    random_hex(24)
}

/// Адреса вида http://192.168.1.10:8477, по которым интерфейс доступен в сети.
pub fn lan_urls(port: u16) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        // «подключение» к внешнему адресу заставляет систему выбрать интерфейс по умолчанию
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(a) = sock.local_addr() {
                out.push(format!("http://{}:{}", a.ip(), port));
            }
        }
    }
    out
}

/// Открыть/закрыть порт в брандмауэре Windows (нужны права администратора — они у нас есть).
#[cfg(windows)]
pub fn set_firewall_rule(exe: &Path, port: u16, allow: bool) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const NAME: &str = "DiskWarden Web";
    let hide = 0x0800_0000;
    if allow {
        std::process::Command::new("netsh")
            .args(["advfirewall", "firewall", "delete", "rule", &format!("name={NAME}")])
            .creation_flags(hide)
            .output()?;
        std::process::Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &format!("name={NAME}"),
                "dir=in",
                "action=allow",
                "protocol=TCP",
                &format!("localport={port}"),
                &format!("program={}", exe.display()),
                "profile=private,domain",
                "enable=yes",
            ])
            .creation_flags(hide)
            .output()?;
    } else {
        std::process::Command::new("netsh")
            .args(["advfirewall", "firewall", "delete", "rule", &format!("name={NAME}")])
            .creation_flags(hide)
            .output()?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_firewall_rule(_exe: &Path, _port: u16, _allow: bool) -> std::io::Result<()> {
    Ok(())
}

// ───────────────────────── локализация ─────────────────────────

/// Папки с файлами локализации: рядом с программой (портативная версия)
/// и в данных приложения (для установленной — Program Files недоступен на запись).
pub fn locale_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("locales"));
        }
    }
    if let Some(base) = crate::db::data_dir() {
        v.push(base.join("locales"));
    }
    v
}

/// (код, название, встроенный) — встроенные ru и en первыми.
pub fn list_locales() -> Vec<(String, String, bool)> {
    let mut out = vec![("ru".to_string(), "Русский".to_string(), true), ("en".to_string(), "English".to_string(), true)];
    let mut seen = std::collections::BTreeSet::new();
    for dir in locale_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))).collect();
        files.sort();
        for f in files {
            let Some(code) = f.file_stem().and_then(|s| s.to_str()) else { continue };
            // встроенные языки файлом не переопределяются
            // встроенные языки и файл-пример в список не попадают
            if ["ru", "en", "example"].iter().any(|x| code.eq_ignore_ascii_case(x)) {
                continue;
            }
            if seen.insert(code.to_lowercase()) {
                let name = read_locale_name(&f).unwrap_or_else(|| code.to_string());
                out.push((code.to_string(), name, false));
            }
        }
    }
    out
}

fn read_locale_name(path: &Path) -> Option<String> {
    let txt = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&txt).ok()?;
    v.get("_name").and_then(|n| n.as_str()).map(|s| s.to_string())
}

/// Содержимое пользовательского словаря (как есть — его отдаём браузеру).
pub fn read_locale(code: &str) -> Option<String> {
    if code.is_empty() || code.len() > 64 || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    for dir in locale_dirs() {
        let p = dir.join(format!("{code}.json"));
        if p.is_file() {
            return std::fs::read_to_string(p).ok();
        }
    }
    None
}

/// Положить рядом с программой пример словаря, чтобы было от чего оттолкнуться.
pub fn ensure_locale_example() {
    if let Some(dir) = locale_dirs().last() {
        let example = dir.join("example.json");
        if std::fs::create_dir_all(&dir).is_ok() && !example.exists() {
            let _ = std::fs::write(
                &example,
                "{\n  \"_name\": \"Мой язык\",\n  \"Обзор\": \"Overview\",\n  \"Настройки\": \"Settings\",\n  \"Свободно\": \"Free\"\n}\n",
            );
        }
    }
}
