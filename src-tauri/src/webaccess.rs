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
pub const DEFAULT_WEB_LOGIN: &str = "admin";
pub const MAX_LOGIN_ATTEMPTS: u32 = 5;
pub const LOGIN_BLOCK_SECS: u64 = 5 * 60 * 60;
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

/// Защита входа от подбора: счётчик неудач и блокировка на 5 часов.
/// Хранится только в памяти — перезапуск приложения/службы сбрасывает блокировку.
#[derive(Default)]
pub struct LoginGuard {
    inner: Mutex<HashMap<String, LoginState>>,
}
#[derive(Clone, Default)]
struct LoginState {
    fails: u32,
    blocked_until: Option<Instant>,
}
pub enum LoginAttempt {
    /// Вход разрешён (блокировки нет).
    Allowed,
    /// Заблокировано; seconds — сколько ещё ждать.
    Blocked(u64),
}
impl LoginGuard {
    fn key(ip: &str) -> String { ip.to_string() }
    pub fn check(&self, ip: &str) -> LoginAttempt {
        let Ok(mut m) = self.inner.lock() else { return LoginAttempt::Allowed };
        let key = Self::key(ip);
        if let Some(state) = m.get_mut(&key) {
            if let Some(until) = state.blocked_until {
                let now = Instant::now();
                if until > now {
                    return LoginAttempt::Blocked((until - now).as_secs().max(1));
                }
                m.remove(&key);
            }
        }
        LoginAttempt::Allowed
    }
    /// Зафиксировать неудачную попытку. Возвращает (осталось попыток, блокировка в секундах).
    pub fn fail(&self, ip: &str) -> (u32, Option<u64>) {
        let Ok(mut m) = self.inner.lock() else { return (0, None) };
        let key = Self::key(ip);
        let state = m.entry(key.clone()).or_default();
        state.fails = state.fails.saturating_add(1);
        if state.fails >= MAX_LOGIN_ATTEMPTS {
            state.blocked_until = Some(Instant::now() + Duration::from_secs(LOGIN_BLOCK_SECS));
            return (0, Some(LOGIN_BLOCK_SECS));
        }
        (MAX_LOGIN_ATTEMPTS - state.fails, None)
    }
    pub fn success(&self, ip: &str) {
        if let Ok(mut m) = self.inner.lock() {
            m.remove(&Self::key(ip));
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

// ───────────────────────── белый список IP веб-доступа ─────────────────────────
// Элементы: одиночный адрес ("192.168.1.5", "::1") или CIDR ("10.0.0.0/24", "fd00::/8").
// Пустой список — доступ не ограничен (пароль по-прежнему обязателен из сети);
// правило применяется только к адресам ИЗ сети: 127.0.0.1 блокировать нельзя,
// иначе пользователь запирает сам себя (см. docs/WEB-ACCESS.md).

/// Разобрать элемент белого списка в (адрес, длина префикса: None = одиночный адрес).
pub fn parse_whitelist_entry(entry: &str) -> Option<(std::net::IpAddr, Option<u8>)> {
    let entry = entry.trim();
    if entry.is_empty() {
        return None;
    }
    let (ip_part, prefix) = match entry.split_once('/') {
        Some((ip, p)) => {
            let bits: u8 = p.trim().parse().ok()?;
            (ip, Some(bits))
        }
        None => (entry, None),
    };
    let ip: std::net::IpAddr = ip_part.trim().parse().ok()?;
    let max = match ip {
        std::net::IpAddr::V4(_) => 32u8,
        std::net::IpAddr::V6(_) => 128,
    };
    match prefix {
        None => Some((ip, None)),
        Some(bits) if bits <= max => {
            // биты хоста должны быть нулевыми: "10.0.0.5/8" — ошибка конфига,
            // а не молча-работающая запись (см. mask/prefix_ok ниже)
            let mask = host_mask(ip, bits);
            if (to_bits(ip) & !mask) != 0 {
                None
            } else {
                Some((ip, Some(bits)))
            }
        }
        _ => None,
    }
}

/// Адрес как u128 (V4 — через u32).
fn to_bits(ip: std::net::IpAddr) -> u128 {
    match ip {
        std::net::IpAddr::V4(v4) => u128::from(u32::from(v4)),
        std::net::IpAddr::V6(v6) => u128::from(v6),
    }
}

/// Сетевая маска префикса: единицы слева, `bits` — длина префикса.
fn host_mask(ip: std::net::IpAddr, bits: u8) -> u128 {
    let width: u32 = match ip {
        std::net::IpAddr::V4(_) => 32,
        std::net::IpAddr::V6(_) => 128,
    };
    if bits == 0 {
        return 0;
    }
    let shift = width - u32::from(bits);
    let ones = if shift >= 128 { 0 } else { u128::MAX << shift };
    match ip {
        std::net::IpAddr::V4(_) => ones & 0xFFFF_FFFF,
        std::net::IpAddr::V6(_) => ones,
    }
}

pub fn valid_whitelist_entry(entry: &str) -> bool {
    parse_whitelist_entry(entry).is_some()
}

/// Проверить адрес по белому списку. Пустой список — разрешено всем.
fn prefix_ok(ip: &std::net::IpAddr, base: &std::net::IpAddr, prefix: u8) -> bool {
    let (ip_bits, base_bits, max) = match (ip, base) {
        (std::net::IpAddr::V4(a), std::net::IpAddr::V4(b)) => (u128::from(a.to_bits()), u128::from(b.to_bits()), 32u32),
        (std::net::IpAddr::V6(a), std::net::IpAddr::V6(b)) => (a.to_bits(), b.to_bits(), 128u32),
        // разные семейства адресов — не совпадают
        _ => return false,
    };
    let bits = u128::from(prefix.min(max as u8));
    if bits == 0 {
        return true;
    }
    let shift = u128::from(max) - bits;
    (ip_bits >> shift) == (base_bits >> shift)
}

pub fn ip_allowed(ip: std::net::IpAddr, list: &[String]) -> bool {
    if list.is_empty() {
        return true;
    }
    list.iter().any(|e| match parse_whitelist_entry(e) {
        Some((base, None)) => base == ip,
        Some((base, Some(prefix))) => prefix_ok(&ip, &base, prefix),
        None => false,
    })
}

#[cfg(test)]
mod whitelist_tests {
    use super::*;
    use std::net::IpAddr;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn parse_entries() {
        assert_eq!(parse_whitelist_entry("192.168.1.10"), Some((ip("192.168.1.10"), None)));
        assert_eq!(parse_whitelist_entry("10.0.0.0/8"), Some((ip("10.0.0.0"), Some(8))));
        assert_eq!(parse_whitelist_entry("::1"), Some((ip("::1"), None)));
        assert_eq!(parse_whitelist_entry("fd00::/8"), Some((ip("fd00::"), Some(8))));
        // мусор и недопустимые префиксы — None
        assert_eq!(parse_whitelist_entry("не-адрес"), None);
        assert_eq!(parse_whitelist_entry("10.0.0.0/33"), None);
        assert_eq!(parse_whitelist_entry("10.0.0.5/8"), None); // биты хоста не обнулены
        assert_eq!(parse_whitelist_entry("fd00::/129"), None);
    }

    #[test]
    fn allowed_semantics() {
        // пустой список = доступ с любого адреса (задокументированное поведение)
        assert!(ip_allowed(ip("203.0.113.9"), &[]));
        let list = vec!["192.168.1.10".to_string(), "10.0.0.0/8".to_string()];
        assert!(ip_allowed(ip("192.168.1.10"), &list));
        assert!(ip_allowed(ip("10.1.2.3"), &list));
        assert!(!ip_allowed(ip("192.168.1.11"), &list));
        assert!(!ip_allowed(ip("11.0.0.1"), &list));
        // невалидные записи игнорируются, валидные в том же списке работают
        let mixed = vec!["мусор".to_string(), "10.0.0.0/8".to_string()];
        assert!(ip_allowed(ip("10.9.9.9"), &mixed));
        // IPv6: точное совпадение и префикс
        let v6 = vec!["fd00::/8".to_string()];
        assert!(ip_allowed(ip("fdab::1"), &v6));
        assert!(!ip_allowed(ip("fe80::1"), &v6));
    }
}

/// Адреса вида https://192.168.1.10:8477, по которым интерфейс доступен в сети.
pub fn lan_urls(port: u16) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        // «подключение» к внешнему адресу заставляет систему выбрать интерфейс по умолчанию
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(a) = sock.local_addr() {
                out.push(format!("https://{}:{}", a.ip(), port));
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
