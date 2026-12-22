//! DWM (DiskWarden Monitor) — общие модели, схема SQLite, пароли и аудит.
//! Не зависит от axum/Tauri: используется сервером, десктопом и тестами.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SESSION_TTL_MS: i64 = 7 * 24 * 3600 * 1000;
pub const AGENT_ONLINE_MS: i64 = 35 * 1000;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ─────────────────────────── роли ───────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Operator,
    Viewer,
}

impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "admin" => Some(Self::Admin),
            "operator" => Some(Self::Operator),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Operator => "operator",
            Self::Viewer => "viewer",
        }
    }
    /// Права: viewer — просмотр; operator — команды/правила; admin — всё, включая пользователей и коды агентов.
    pub fn can(self, action: &str) -> bool {
        match action {
            "view" => true,
            "command" | "enroll" | "manage_settings" => {
                matches!(self, Self::Admin | Self::Operator)
            }
            "manage_users_admin" => self == Self::Admin,
            _ => false,
        }
    }
}

// ─────────────────────────── пароли и токены ───────────────────────────

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash_password(password: &str, salt: &str) -> String {
    let mut cur = format!("{salt}:{password}").into_bytes();
    for _ in 0..20_000 {
        cur = Sha256::digest(&cur).to_vec();
    }
    cur.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn verify_password(password: &str, salt: &str, expected_hash: &str) -> bool {
    let got = hash_password(password, salt);
    // сравнение с постоянным временем
    if got.len() != expected_hash.len() {
        return false;
    }
    got.bytes().zip(expected_hash.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0
}

pub fn new_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

// ─────────────────────────── схема и миграции ───────────────────────────

pub fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS users (
            id TEXT PRIMARY KEY,
            username TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL,
            salt TEXT NOT NULL,
            role TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS sessions (
            token TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS enroll_tokens (
            token TEXT PRIMARY KEY,
            group_name TEXT NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            used_at INTEGER,
            used_by TEXT,
            created_by TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS agents (
            id TEXT PRIMARY KEY,
            host TEXT NOT NULL DEFAULT '',
            version TEXT NOT NULL DEFAULT '',
            os TEXT NOT NULL DEFAULT '',
            ip TEXT NOT NULL DEFAULT '',
            group_name TEXT NOT NULL DEFAULT '',
            secret_hash TEXT NOT NULL DEFAULT '',
            approved INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            last_seen INTEGER NOT NULL DEFAULT 0,
            telemetry TEXT NOT NULL DEFAULT '{}'
        );
        CREATE TABLE IF NOT EXISTS commands (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            agent_id TEXT NOT NULL,
            method TEXT NOT NULL,
            path TEXT NOT NULL,
            body TEXT NOT NULL DEFAULT '{}',
            status TEXT NOT NULL DEFAULT 'queued',
            result_status INTEGER,
            result_body TEXT,
            created_at INTEGER NOT NULL,
            created_by TEXT NOT NULL,
            sent_at INTEGER,
            done_at INTEGER
        );
        CREATE TABLE IF NOT EXISTS audit_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            at INTEGER NOT NULL,
            user_id TEXT,
            username TEXT NOT NULL DEFAULT '',
            action TEXT NOT NULL,
            target TEXT NOT NULL DEFAULT '',
            details TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_agents_last_seen ON agents(last_seen);
        CREATE INDEX IF NOT EXISTS idx_commands_agent_status ON commands(agent_id, status);
        CREATE INDEX IF NOT EXISTS idx_audit_at ON audit_log(at);
        "#,
    )
}

/// Создать первого администратора, если пользователей ещё нет. Возвращает true, если создан.
pub fn ensure_admin(conn: &Connection, password: &str) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
    if n > 0 {
        return Ok(false);
    }
    let salt = new_token()[..16].to_string();
    let hash = hash_password(password, &salt);
    conn.execute(
        "INSERT INTO users(id, username, password_hash, salt, role, created_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![uuid::Uuid::new_v4().to_string(), "admin", hash, salt, Role::Admin.as_str(), now_ms()],
    )?;
    Ok(true)
}

pub fn audit(
    conn: &Connection,
    user_id: Option<&str>,
    username: &str,
    action: &str,
    target: &str,
    details: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO audit_log(at, user_id, username, action, target, details) VALUES(?1,?2,?3,?4,?5,?6)",
        params![now_ms(), user_id, username, action, target, details],
    )?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    pub id: String,
    pub username: String,
    pub role: Role,
}

#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub role: Role,
}

impl From<AuthUser> for UserInfo {
    fn from(u: AuthUser) -> Self {
        Self { id: u.id, username: u.username, role: u.role }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_roundtrip() {
        let h = hash_password("secret-пароль", "salt");
        assert!(verify_password("secret-пароль", "salt", &h));
        assert!(!verify_password("wrong", "salt", &h));
        assert!(!verify_password("secret-пароль", "other", &h));
    }

    #[test]
    fn schema_and_first_admin() {
        let c = Connection::open_in_memory().unwrap();
        init_schema(&c).unwrap();
        assert!(ensure_admin(&c, "admin123").unwrap());
        assert!(!ensure_admin(&c, "admin123").unwrap());
        let role: String = c
            .query_row("SELECT role FROM users WHERE username='admin'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(role, "admin");
    }

    #[test]
    fn role_matrix() {
        assert!(Role::Viewer.can("view"));
        assert!(!Role::Viewer.can("command"));
        assert!(Role::Operator.can("command"));
        assert!(Role::Operator.can("enroll"));
        assert!(!Role::Operator.can("manage_users_admin"));
        assert!(Role::Admin.can("manage_users_admin"));
    }
}
