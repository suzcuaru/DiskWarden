// Аутентификация мониторов (DWM) — SSH-подобная схема без файлов-ключей:
//  - обе стороны имеют пары Ed25519; приватный ключ DW хранится в БД,
//    зашифрованным DPAPI (расшифровать может только этот пользователь на этом ПК);
//  - сопряжение: монитор присылает свой открытый ключ (POST /api/v1/pair),
//    пользователь подтверждает в интерфейсе — ключ попадает в таблицу MonitorKey;
//  - доверие к серверу: DW отдаёт свой открытый ключ в ping/pair, монитор
//    запоминает отпечаток (аналог known_hosts), при смене предупреждает;
//  - каждый запрос подписан: X-DW-Monitor-Id / Timestamp / Nonce / Signature;
//    сервер отклоняет повторные nonce (анти-replay) и устаревшие метки времени.
#![allow(dead_code)]

use ed25519_dalek::Verifier;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Допустимое расхождение часов и срок жизни nonce.
const TIMESTAMP_TOLERANCE_MS: i64 = 30_000;
const NONCE_TTL: Duration = Duration::from_secs(5 * 60);

// ───────────────────────── hex-хелперы ─────────────────────────

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Отпечаток открытого ключа — первые 16 байт SHA-256 в виде "AB:CD:…".
pub fn fingerprint(pub_hex: &str) -> String {
    let key = from_hex(pub_hex).unwrap_or_default();
    let d = Sha256::digest(&key);
    to_hex(&d[..16]).to_uppercase().as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(":")
}

// ───────────────────────── DPAPI ─────────────────────────

#[cfg(windows)]
fn dpapi_protect(data: &[u8]) -> Vec<u8> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut _ };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(&input, None, None, None, None, 0, &mut out).is_err() {
            return vec![];
        }
        let slice = std::slice::from_raw_parts(out.pbData, out.cbData as usize);
        let v = slice.to_vec();
        let _ = LocalFree(windows::Win32::Foundation::HLOCAL(out.pbData.cast()));
        v
    }
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut _ };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&input, None, None, None, None, 0, &mut out).ok()?;
        let slice = std::slice::from_raw_parts(out.pbData, out.cbData as usize);
        let v = slice.to_vec();
        let _ = LocalFree(windows::Win32::Foundation::HLOCAL(out.pbData.cast()));
        Some(v)
    }
}

#[cfg(not(windows))]
fn dpapi_protect(data: &[u8]) -> Vec<u8> {
    data.to_vec()
}

#[cfg(not(windows))]
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    Some(data.to_vec())
}

// ───────────────────────── ключ сервера (DW) ─────────────────────────

/// Пара ключей DW: приватный ключ (сид) в AppSetting под DPAPI, создается при первом обращении.
/// Возвращает (hex открытого ключа, ключ подписи).
pub fn host_keypair(conn: &Connection) -> (String, ed25519_dalek::SigningKey) {
    if let Some(stored) = crate::db::get_setting(conn, "hostPrivKey") {
        if let Some(seed) = dpapi_unprotect(&from_hex(&stored).unwrap_or_default()) {
            if seed.len() == 32 {
                let sk = ed25519_dalek::SigningKey::from_bytes(&seed.try_into().unwrap());
                return (to_hex(&sk.verifying_key().to_bytes()), sk);
            }
        }
    }
    // генерация новой пары
    let mut seed = [0u8; 32];
    getrandom_fill(&mut seed);
    let sk = ed25519_dalek::SigningKey::from_bytes(&seed);
    crate::db::set_setting(conn, "hostPrivKey", &to_hex(&dpapi_protect(&seed)));
    (to_hex(&sk.verifying_key().to_bytes()), sk)
}

fn getrandom_fill(buf: &mut [u8]) {
    // OS-источник энтропии (getrandom под капотом rand_core)
    use rand_core::RngCore;
    rand_core::OsRng.fill_bytes(buf);
}

// ───────────────────────── сопряжённые мониторы ─────────────────────────

#[derive(Clone)]
pub struct MonitorKey {
    pub id: String,
    pub name: String,
    pub pub_key: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
}

/// Открытый ключ монитора — он же его идентификатор.
pub fn monitor_by_pub(conn: &Connection, pub_hex: &str) -> Option<MonitorKey> {
    conn.query_row(
        "SELECT id,name,pubKey,createdAt,lastSeenAt FROM MonitorKey WHERE pubKey=?1 AND approved=1",
        [pub_hex],
        |r| {
            Ok(MonitorKey {
                id: r.get(0)?,
                name: r.get(1)?,
                pub_key: r.get(2)?,
                created_at: r.get(3)?,
                last_seen_at: r.get(4)?,
            })
        },
    )
    .ok()
}

/// Заявки на сопряжение: id → (имя, ключ, отпечаток, момент). В памяти — после
/// перезапуска заявка просто отправляется заново.
pub struct PendingPairs {
    inner: Mutex<HashMap<String, (String, String, i64)>>, // id → (name, pub_hex, created)
}

impl Default for PendingPairs {
    fn default() -> Self {
        Self { inner: Mutex::new(HashMap::new()) }
    }
}

impl PendingPairs {
    pub fn add(&self, name: &str, pub_hex: &str) -> String {
        let id = crate::db::new_id();
        if let Ok(mut m) = self.inner.lock() {
            m.insert(id.clone(), (name.to_string(), pub_hex.to_string(), crate::db::now_ms()));
        }
        id
    }

    pub fn take(&self, id: &str) -> Option<(String, String)> {
        self.inner.lock().ok()?.remove(id).map(|(n, k, _)| (n, k))
    }

    pub fn list(&self) -> Vec<(String, String, String, i64)> {
        self.inner
            .lock()
            .map(|m| {
                m.iter()
                    .map(|(id, (n, k, t))| (id.clone(), n.clone(), k.clone(), *t))
                    .collect()
            })
            .unwrap_or_default()
    }
}

// ───────────────────────── проверка подписи запроса ─────────────────────────

/// Кэш использованных nonce: чистится от протухших при каждой вставке.
#[derive(Default)]
pub struct NonceCache {
    inner: Mutex<HashMap<String, Instant>>,
}

impl NonceCache {
    /// true — nonce впервые; false — повтор (отклоняем запрос).
    pub fn insert_if_new(&self, nonce: &str) -> bool {
        let Ok(mut m) = self.inner.lock() else { return false };
        m.retain(|_, t| t.elapsed() < NONCE_TTL);
        m.insert(nonce.to_string(), Instant::now()).is_none()
    }
}

/// Строка подписи: method\npath?query\ntimestamp\nnonce\nsha256hex(body)
pub fn sign_string(method: &str, path_with_query: &str, timestamp: &str, nonce: &str, body_hash: &str) -> Vec<u8> {
    format!("{method}\n{path_with_query}\n{timestamp}\n{nonce}\n{body_hash}").into_bytes()
}

pub fn body_hash_hex(body: &[u8]) -> String {
    to_hex(&Sha256::digest(body))
}

/// Результат проверки подписанного запроса монитором.
pub enum MonAuth {
    Ok(MonitorKey),
    /// Запрос подписан, но подпись/время/nonce неверны — отклоняем.
    Bad(&'static str),
}

/// Полная проверка заголовков подписанного запроса.
pub fn verify_request(
    conn: &Connection,
    nonces: &NonceCache,
    method: &str,
    path_with_query: &str,
    headers: &axum::http::HeaderMap,
    body: &[u8],
) -> MonAuth {
    use axum::http::header::HeaderName;
    let get = |name: &'static str| -> String {
        headers
            .get(HeaderName::from_static(name))
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let mon_id = get("x-dw-monitor-id");
    let ts = get("x-dw-timestamp");
    let nonce = get("x-dw-nonce");
    let sig = get("x-dw-signature");
    if mon_id.is_empty() || ts.is_empty() || nonce.is_empty() || sig.is_empty() {
        return MonAuth::Bad("нет заголовков подписи");
    }
    let Ok(ts_ms) = ts.parse::<i64>() else { return MonAuth::Bad("неверная метка времени") };
    if (crate::db::now_ms() - ts_ms).abs() > TIMESTAMP_TOLERANCE_MS {
        return MonAuth::Bad("метка времени вне допуска");
    }
    let Some(key_bytes) = from_hex(&mon_id).filter(|k| k.len() == 32) else {
        return MonAuth::Bad("неверный идентификатор монитора");
    };
    let vk = match ed25519_dalek::VerifyingKey::from_bytes(&key_bytes.try_into().unwrap()) {
        Ok(v) => v,
        Err(_) => return MonAuth::Bad("неверный ключ"),
    };
    let Some(sig_bytes) = from_hex(&sig).filter(|s| s.len() == 64) else {
        return MonAuth::Bad("неверная подпись");
    };
    let sig = match ed25519_dalek::Signature::from_slice(&sig_bytes) {
        Ok(s) => s,
        Err(_) => return MonAuth::Bad("неверная подпись"),
    };
    let msg = sign_string(method, path_with_query, &ts, &nonce, &body_hash_hex(body));
    if vk.verify(&msg, &sig).is_err() {
        return MonAuth::Bad("подпись не сошлась");
    }
    // подпись верна — теперь сопряжение и анти-replay
    let Some(mk) = monitor_by_pub(conn, &mon_id) else {
        return MonAuth::Bad("монитор не сопряжён");
    };
    if !nonces.insert_if_new(&format!("{mon_id}:{nonce}")) {
        return MonAuth::Bad("повтор nonce");
    }
    let _ = conn.execute("UPDATE MonitorKey SET lastSeenAt=?1 WHERE id=?2", rusqlite::params![crate::db::now_ms(), mk.id]);
    MonAuth::Ok(mk)
}

// ───────────────────────── таблица ─────────────────────────

pub const MONITOR_TABLE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS MonitorKey (
        id TEXT PRIMARY KEY, name TEXT NOT NULL, pubKey TEXT UNIQUE NOT NULL,
        approved INTEGER NOT NULL DEFAULT 1, createdAt INTEGER NOT NULL, lastSeenAt INTEGER
    );
"#;

/// Список сопряжённых мониторов для UI.
pub fn list_monitors(conn: &Connection) -> Vec<MonitorKey> {
    let mut stmt = match conn.prepare("SELECT id,name,pubKey,createdAt,lastSeenAt FROM MonitorKey WHERE approved=1 ORDER BY createdAt") {
        Ok(s) => s,
        Err(_) => return vec![],
    };
    stmt.query_map([], |r| {
        Ok(MonitorKey {
            id: r.get(0)?,
            name: r.get(1)?,
            pub_key: r.get(2)?,
            created_at: r.get(3)?,
            last_seen_at: r.get(4)?,
        })
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};
    use ed25519_dalek::Signer;
    use rusqlite::Connection;

    fn mem_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MONITOR_TABLE_SQL).unwrap();
        conn.execute_batch("CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT NOT NULL);").unwrap();
        conn
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(to_hex(&[0xde, 0xad, 0xbe, 0xef]), "deadbeef");
        assert_eq!(from_hex("deadbeef").unwrap(), vec![0xde, 0xad, 0xbe, 0xef]);
        assert_eq!(from_hex("DEADBEEF").unwrap(), vec![0xde, 0xad, 0xbe, 0xef]);
        assert!(from_hex("").unwrap().is_empty());
        assert!(from_hex("abc").is_none()); // нечётная длина
        assert!(from_hex("zz").is_none()); // не hex-символы
        assert!(from_hex("de-ad").is_none()); // дефис не hexdigit
    }

    #[test]
    fn fingerprint_format_and_determinism() {
        let fp = fingerprint(&to_hex(&[1u8; 32]));
        // 16 байт SHA-256 → 32 hex-символа → 16 групп по 2 через ':'
        assert_eq!(fp.split(':').count(), 16);
        assert!(fp.chars().all(|c| c.is_ascii_hexdigit() || c == ':'));
        assert!(fp.chars().all(|c| c == ':' || c.is_ascii_digit() || c.is_uppercase()));
        assert_eq!(fp, fingerprint(&to_hex(&[1u8; 32]))); // детерминирован
        assert_ne!(fp, fingerprint(&to_hex(&[2u8; 32]))); // другой ключ → другой отпечаток
    }

    #[test]
    fn body_hash_and_sign_string() {
        // известный вектор: sha256("")
        assert_eq!(body_hash_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        let s = sign_string("GET", "/api/x?a=1", "123", "nonce", "hash");
        assert_eq!(String::from_utf8(s).unwrap(), "GET\n/api/x?a=1\n123\nnonce\nhash");
    }

    #[test]
    fn host_keypair_persist_and_stable() {
        let conn = mem_conn();
        let (pub1, _) = host_keypair(&conn);
        assert_eq!(pub1.len(), 64); // 32 байт в hex
        assert_eq!(from_hex(&pub1).unwrap().len(), 32);
        // повторное обращение — та же пара (ключ прочитан из БД под DPAPI)
        let (pub2, _) = host_keypair(&conn);
        assert_eq!(pub1, pub2);
    }

    #[test]
    fn pending_pairs_add_take_list() {
        let p = PendingPairs::default();
        let id = p.add("мон", "abc");
        assert_eq!(p.list().len(), 1);
        let (n, k) = p.take(&id).unwrap();
        assert_eq!(n, "мон");
        assert_eq!(k, "abc");
        assert!(p.take(&id).is_none()); // повторный take — пусто
        assert_eq!(p.list().len(), 0);
        assert!(p.take("nope").is_none());
    }

    #[test]
    fn nonce_cache_first_vs_repeat() {
        let c = NonceCache::default();
        assert!(c.insert_if_new("n1")); // впервые
        assert!(!c.insert_if_new("n1")); // повтор — отклоняем
        assert!(c.insert_if_new("n2"));
    }

    #[test]
    fn monitor_by_pub_and_list() {
        let conn = mem_conn();
        let pubk = to_hex(&[7u8; 32]);
        conn.execute(
            "INSERT INTO MonitorKey(id,name,pubKey,approved,createdAt) VALUES ('m1','мон',?1,1,?2)",
            rusqlite::params![pubk, crate::db::now_ms()],
        )
        .unwrap();
        let mk = monitor_by_pub(&conn, &pubk).unwrap();
        assert_eq!(mk.id, "m1");
        assert_eq!(mk.name, "мон");
        assert!(monitor_by_pub(&conn, &to_hex(&[8u8; 32])).is_none()); // не сопряжён
        assert_eq!(list_monitors(&conn).len(), 1);
    }

    #[test]
    fn verify_request_ok_and_replay() {
        let conn = mem_conn();
        // пара монитора (идентификатор = открытый ключ)
        let sk = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
        let pub_hex = to_hex(&sk.verifying_key().to_bytes());
        conn.execute(
            "INSERT INTO MonitorKey(id,name,pubKey,approved,createdAt) VALUES ('m1','мон',?1,1,?2)",
            rusqlite::params![pub_hex, crate::db::now_ms()],
        )
        .unwrap();

        let method = "POST";
        let path = "/api/v1/pair";
        let ts = crate::db::now_ms().to_string();
        let nonce = "abc123";
        let body = b"{\"x\":1}";
        let msg = sign_string(method, path, &ts, &nonce, &body_hash_hex(body));
        let sig_hex = to_hex(&sk.sign(&msg).to_bytes());

        let mut h = HeaderMap::new();
        h.insert("x-dw-monitor-id", HeaderValue::from_str(&pub_hex).unwrap());
        h.insert("x-dw-timestamp", HeaderValue::from_str(&ts).unwrap());
        h.insert("x-dw-nonce", HeaderValue::from_str(nonce).unwrap());
        h.insert("x-dw-signature", HeaderValue::from_str(&sig_hex).unwrap());

        let nonces = NonceCache::default();
        match verify_request(&conn, &nonces, method, path, &h, body) {
            MonAuth::Ok(mk) => assert_eq!(mk.id, "m1"),
            MonAuth::Bad(e) => panic!("ожидали Ok, получили Bad: {e}"),
        }
        // повторный nonce → анти-replay отклоняет
        match verify_request(&conn, &nonces, method, path, &h, body) {
            MonAuth::Bad(e) => assert!(e.contains("nonce"), "ожидали повтор nonce, получили: {e}"),
            MonAuth::Ok(_) => panic!("ожидали Bad (повтор nonce)"),
        }
    }

    #[test]
    fn verify_request_bad_cases() {
        let conn = mem_conn();
        let nonces = NonceCache::default();
        // нет заголовков
        let empty = HeaderMap::new();
        assert!(matches!(verify_request(&conn, &nonces, "GET", "/x", &empty, b""), MonAuth::Bad(_)));
        // метка времени вне допуска (очень старая)
        let mut h = HeaderMap::new();
        h.insert("x-dw-monitor-id", HeaderValue::from_str(&to_hex(&[1u8; 32])).unwrap());
        h.insert("x-dw-timestamp", HeaderValue::from_str("1").unwrap());
        h.insert("x-dw-nonce", HeaderValue::from_str("n").unwrap());
        h.insert("x-dw-signature", HeaderValue::from_str(&to_hex(&[2u8; 64])).unwrap());
        assert!(matches!(verify_request(&conn, &nonces, "GET", "/x", &h, b""), MonAuth::Bad(_)));
        // неверный идентификатор монитора (не 32 байта)
        let mut h2 = HeaderMap::new();
        h2.insert("x-dw-monitor-id", HeaderValue::from_str(&to_hex(&[1u8; 16])).unwrap());
        h2.insert("x-dw-timestamp", HeaderValue::from_str(&crate::db::now_ms().to_string()).unwrap());
        h2.insert("x-dw-nonce", HeaderValue::from_str("n2").unwrap());
        h2.insert("x-dw-signature", HeaderValue::from_str(&to_hex(&[2u8; 64])).unwrap());
        assert!(matches!(verify_request(&conn, &nonces, "GET", "/x", &h2, b""), MonAuth::Bad(_)));
    }
}
