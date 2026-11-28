// SQLite-хранилище: настройки (KV), история занятости, правила, журнал, индекс.
// Схема ~1:1 с prisma/schema.prisma, кроме таблицы Disk — диски теперь
// перечисляются с системы живьём, а не хранятся в БД.
use crate::dto::SettingsDTO;
use rusqlite::Connection;
use std::path::PathBuf;
use std::sync::Mutex;

pub struct Db(pub Mutex<Connection>);

/// Папка данных приложения (Windows: %APPDATA%\DiskWarden).
pub fn data_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("APPDATA") {
        return Some(PathBuf::from(p).join("DiskWarden"));
    }
    if let Ok(p) = std::env::var("XDG_DATA_HOME") {
        return Some(PathBuf::from(p).join("diskwarden"));
    }
    None
}

pub fn db_path() -> PathBuf {
    let base = data_dir().unwrap_or_else(|| PathBuf::from("."));
    let _ = std::fs::create_dir_all(&base);
    base.join("data.db")
}

pub fn open() -> Connection {
    let conn = Connection::open(db_path()).expect("не удалось открыть SQLite");
    // WAL + таймаут: параллельные соединения (движок, индексация, API) не конфликтуют
    let _ = conn.busy_timeout(std::time::Duration::from_secs(10));
    let _ = conn.pragma_update(None, "journal_mode", "WAL");
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS DiskHistory (
            id TEXT PRIMARY KEY, diskId TEXT NOT NULL, usedBytes INTEGER NOT NULL, recordedAt INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_hist_disk ON DiskHistory(diskId, recordedAt);
        CREATE TABLE IF NOT EXISTS DiskIndex (
            id TEXT PRIMARY KEY, diskId TEXT UNIQUE NOT NULL, enabled INTEGER NOT NULL DEFAULT 1,
            watchChanges INTEGER NOT NULL DEFAULT 1, filesCount INTEGER NOT NULL DEFAULT 0,
            totalBytes INTEGER NOT NULL DEFAULT 0, dbSizeMb REAL NOT NULL DEFAULT 0,
            lastScanAt INTEGER, scanDurationSec REAL NOT NULL DEFAULT 0, status TEXT NOT NULL DEFAULT 'idle'
        );
        CREATE TABLE IF NOT EXISTS IndexedFile (
            id TEXT PRIMARY KEY, diskId TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
            ext TEXT NOT NULL DEFAULT '', sizeBytes INTEGER NOT NULL DEFAULT 0, modifiedAt INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_if_disk ON IndexedFile(diskId);
        CREATE INDEX IF NOT EXISTS idx_if_name ON IndexedFile(name);
        CREATE TABLE IF NOT EXISTS CleanupRule (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, diskId TEXT, path TEXT NOT NULL,
            fileTypes TEXT NOT NULL DEFAULT '*', olderThanDays INTEGER, triggerType TEXT NOT NULL DEFAULT 'schedule',
            intervalHours INTEGER, usagePercent INTEGER, freeSpaceMb INTEGER,
            includeSubfolders INTEGER NOT NULL DEFAULT 1, deleteEmptyFolders INTEGER NOT NULL DEFAULT 0,
            enabled INTEGER NOT NULL DEFAULT 1, lastRunAt INTEGER, lastRunResult TEXT, createdAt INTEGER NOT NULL,
            scheduleDays TEXT NOT NULL DEFAULT '[]', scheduleTime TEXT
        );
        CREATE TABLE IF NOT EXISTS ArchiveRule (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, sourcePath TEXT NOT NULL, targetPath TEXT NOT NULL,
            fileTypes TEXT NOT NULL DEFAULT '*', dateSource TEXT NOT NULL DEFAULT 'created',
            intervalHours INTEGER NOT NULL DEFAULT 24, enabled INTEGER NOT NULL DEFAULT 1,
            lastRunAt INTEGER, lastRunResult TEXT, createdAt INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS EventLog (
            id TEXT PRIMARY KEY, category TEXT NOT NULL, severity TEXT NOT NULL,
            message TEXT NOT NULL, details TEXT, createdAt INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_log_created ON EventLog(createdAt);
        CREATE TABLE IF NOT EXISTS AppSetting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        "#,
    )
    .expect("миграция SQLite");
    let _ = conn.execute_batch(crate::monauth::MONITOR_TABLE_SQL);
    // новые колонки правил (добавляются, если их ещё нет)
    for stmt in [
        "ALTER TABLE CleanupRule ADD COLUMN kind TEXT NOT NULL DEFAULT 'files'",
        "ALTER TABLE CleanupRule ADD COLUMN diskIds TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE CleanupRule ADD COLUMN junkCategories TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE DiskHistory ADD COLUMN tempC INTEGER",
        "ALTER TABLE DiskHistory ADD COLUMN lifeP INTEGER",
        // SMART-счётчики для графиков вкладки «История» (2.6.0)
        "ALTER TABLE DiskHistory ADD COLUMN powerOnH INTEGER",
        "ALTER TABLE DiskHistory ADD COLUMN realloc INTEGER",
        "ALTER TABLE DiskHistory ADD COLUMN pending INTEGER",
        "ALTER TABLE DiskHistory ADD COLUMN uncorrect INTEGER",
        "ALTER TABLE DiskHistory ADD COLUMN tbw INTEGER",
        // расписание правил: дни недели (JSON, 0=Пн..6=Вс) и время «ЧЧ:ММ» (2.6.0)
        "ALTER TABLE CleanupRule ADD COLUMN scheduleDays TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE CleanupRule ADD COLUMN scheduleTime TEXT",
    ] {
        let _ = conn.execute(stmt, []);
    }
    conn
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ── настройки (KV, семантика getSettingsDTO из api-utils.ts) ──

pub fn get_setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM AppSetting WHERE key=?1", [key], |r| {
        r.get(0)
    })
    .ok()
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) {
    let _ = conn.execute(
        "INSERT INTO AppSetting(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
        [key, value],
    );
}

fn bool_setting(conn: &Connection, key: &str, default: bool) -> bool {
    get_setting(conn, key).map(|v| v == "true").unwrap_or(default)
}

pub fn get_settings(conn: &Connection) -> SettingsDTO {
    let num = |k: &str, d: i64| {
        get_setting(conn, k)
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(d)
    };
    SettingsDTO {
        autostart: bool_setting(conn, "autostart", true),
        startMinimized: bool_setting(conn, "startMinimized", false),
        confirmCleanup: bool_setting(conn, "confirmCleanup", true),
        rulesPaused: bool_setting(conn, "rulesPaused", false),
        logRetentionDays: num("logRetentionDays", 30),
        historyIntervalMin: num("historyIntervalMin", 5).clamp(2, 60),
        pollActivitySec: num("pollActivitySec", 10).clamp(5, 120),
        pollTempSec: num("pollTempSec", 60).clamp(5, 600),
        pollStateSec: num("pollStateSec", 15).clamp(5, 120),
        detectRemovable: bool_setting(conn, "detectRemovable", true),
        watchNetworkChanges: bool_setting(conn, "watchNetworkChanges", false),
        notifyProblems: bool_setting(conn, "notifyProblems", true),
        notifyFreeSpace: bool_setting(conn, "notifyFreeSpace", true),
        theme: get_setting(conn, "theme").unwrap_or_else(|| "dark".into()),
        textSizeDelta: num("textSizeDelta", 0).clamp(-5, 5),
        trayItemOpen: bool_setting(conn, "trayItemOpen", true),
        trayItemQuick: bool_setting(conn, "trayItemQuick", true),
        trayItemPause: bool_setting(conn, "trayItemPause", true),
        trayItemLogs: bool_setting(conn, "trayItemLogs", true),
        trayItemSettings: bool_setting(conn, "trayItemSettings", true),
        trayItemExit: bool_setting(conn, "trayItemExit", true),
        trayHoverInfo: get_setting(conn, "trayHoverInfo").unwrap_or_else(|| "status".into()),
        language: get_setting(conn, "language").unwrap_or_else(|| "system".into()),
        lanAccess: bool_setting(conn, "lanAccess", false),
        webPort: num("webPort", crate::webaccess::DEFAULT_WEB_PORT).clamp(1024, 65535),
        webPortActual: 0,
        webPasswordSet: get_setting(conn, "webPasswordHash").is_some_and(|h| !h.is_empty()),
        lanUrls: vec![],
        apiEnabled: bool_setting(conn, "apiEnabled", false),
        apiKey: get_setting(conn, "apiKey").unwrap_or_default(),
    }
}

pub fn log_event(conn: &Connection, category: &str, severity: &str, message: &str, details: Option<&str>) {
    let _ = conn.execute(
        "INSERT INTO EventLog(id,category,severity,message,details,createdAt) VALUES(?1,?2,?3,?4,?5,?6)",
        rusqlite::params![new_id(), category, severity, message, details, now_ms()],
    );
}
