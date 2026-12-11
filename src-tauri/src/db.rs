// SQLite-хранилище: настройки (KV), история занятости, правила, журнал, индекс.
// Схема ~1:1 с prisma/schema.prisma, кроме таблицы Disk — диски теперь
// перечисляются с системы живьём, а не хранятся в БД.
use crate::dto::SettingsDTO;
use rusqlite::Connection;
use std::path::PathBuf;
use std::sync::Mutex;

pub struct Db(pub Mutex<Connection>);

/// Папка данных приложения. Данные ОБЩИЕ для всех пользователей:
/// Windows — %ProgramData%\DiskWarden (программа ставится perMachine в Program Files).
pub fn data_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("ProgramData") {
        return Some(PathBuf::from(p).join("DiskWarden"));
    }
    if let Ok(p) = std::env::var("APPDATA") {
        return Some(PathBuf::from(p).join("DiskWarden"));
    }
    if let Ok(p) = std::env::var("XDG_DATA_HOME") {
        return Some(PathBuf::from(p).join("diskwarden"));
    }
    None
}

static ENSURE_ONCE: std::sync::Once = std::sync::Once::new();
static MIGRATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Создать папку данных, при первом запуске после обновления перенести базу из
/// старого персонального %APPDATA%\DiskWarden (база + WAL + свои переводы) и
/// открыть группе «Пользователи» (SID S-1-5-32-545, не зависит от языка системы)
/// право на изменение — иначе база в ProgramData была бы записываема только
/// тем пользователем, который её создал.
fn ensure_data_dir(base: &PathBuf) {
    ENSURE_ONCE.call_once(|| {
        let _ = std::fs::create_dir_all(base);
        if let Ok(app) = std::env::var("APPDATA") {
            let old = PathBuf::from(app).join("DiskWarden");
            let new_db = base.join("data.db");
            let old_db = old.join("data.db");
            if old.is_dir() && !new_db.exists() && old_db.exists() {
                for name in ["data.db", "data.db-wal", "data.db-shm"] {
                    let from = old.join(name);
                    if from.exists() {
                        let _ = std::fs::copy(&from, base.join(name));
                    }
                }
                // пользовательские переводы тоже становятся общими
                let old_loc = old.join("locales");
                if old_loc.is_dir() {
                    let new_loc = base.join("locales");
                    let _ = std::fs::create_dir_all(&new_loc);
                    if let Ok(rd) = std::fs::read_dir(&old_loc) {
                        for f in rd.flatten() {
                            if f.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
                                let _ = std::fs::copy(f.path(), new_loc.join(f.file_name()));
                            }
                        }
                    }
                }
                MIGRATED.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let dir = base.to_string_lossy().to_string();
                let _ = std::process::Command::new("icacls")
                    .args([&dir, "/grant", "*S-1-5-32-545:(OI)(CI)M", "/T", "/Q"])
                    .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                    .output();
            }
        }
    });
}

pub fn db_path() -> PathBuf {
    let base = data_dir().unwrap_or_else(|| PathBuf::from("."));
    ensure_data_dir(&base);
    base.join("data.db")
}

pub fn open() -> Connection {
    let conn = Connection::open(db_path()).expect("не удалось открыть SQLite");
    // WAL + таймаут: параллельные соединения (движок, индексация, API) не конфликтуют
    let _ = conn.busy_timeout(std::time::Duration::from_secs(10));
    let _ = conn.pragma_update(None, "journal_mode", "WAL");
    if MIGRATED.swap(false, std::sync::atomic::Ordering::SeqCst) {
        log_event(&conn, "system", "info", "База данных перенесена в общую папку ProgramData — теперь она одна на всех пользователей", None);
    }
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
            lastRunAt INTEGER, lastRunResult TEXT, createdAt INTEGER NOT NULL,
            scheduleDays TEXT NOT NULL DEFAULT '[]', scheduleTime TEXT
        );
        CREATE TABLE IF NOT EXISTS EventLog (
            id TEXT PRIMARY KEY, category TEXT NOT NULL, severity TEXT NOT NULL,
            message TEXT NOT NULL, details TEXT, createdAt INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_log_created ON EventLog(createdAt);
        CREATE TABLE IF NOT EXISTS IgnoredFile (
            path TEXT PRIMARY KEY, createdAt INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS AppSetting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        -- суммаризация: старые замеры сворачиваются в одну строку «диск × день»,
        -- чтобы база не росла бесконечно, а аналитика за месяц/квартал/год осталась
        CREATE TABLE IF NOT EXISTS DiskHistoryDaily (
            diskId TEXT NOT NULL, day INTEGER NOT NULL,
            usedAvg INTEGER NOT NULL, usedMin INTEGER NOT NULL, usedMax INTEGER NOT NULL,
            tempMax INTEGER, tempAvg REAL, lifeP INTEGER, powerOnH INTEGER,
            realloc INTEGER, pending INTEGER, uncorrect INTEGER, tbw INTEGER,
            samples INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(diskId, day)
        );
        CREATE TABLE IF NOT EXISTS EventLogDaily (
            day INTEGER NOT NULL, category TEXT NOT NULL, severity TEXT NOT NULL,
            cnt INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(day, category, severity)
        );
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
        // то же расписание у правил архивации (2.6.0)
        "ALTER TABLE ArchiveRule ADD COLUMN scheduleDays TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE ArchiveRule ADD COLUMN scheduleTime TEXT",
        // правила архивации: запуск при подключении устройства и судьба оригиналов
        "ALTER TABLE ArchiveRule ADD COLUMN triggerType TEXT NOT NULL DEFAULT 'schedule'",
        "ALTER TABLE ArchiveRule ADD COLUMN deviceKey TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE ArchiveRule ADD COLUMN originalAction TEXT NOT NULL DEFAULT 'move'",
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
        auto_update_check: bool_setting(conn, "autoUpdateCheck", true),
        backup_auto: bool_setting(conn, "backupAuto", true),
        backup_freq: {
            let f = get_setting(conn, "backupFreq").unwrap_or_else(|| "daily".into());
            if f == "weekly" { f } else { "daily".into() }
        },
        backup_day: num("backupDay", 6).clamp(0, 6),
        backup_time: get_setting(conn, "backupTime").filter(|v| crate::engine::parse_hm(v).is_some()).unwrap_or_else(|| "03:00".into()),
        backup_keep: num("backupKeep", 7).clamp(1, 60),
        history_days: num("historyDays", 35).clamp(7, 365),
        db_compact_auto: bool_setting(conn, "dbCompactAuto", true),
        db_compact_mb: num("dbCompactMb", 200).clamp(10, 1_000_000),
    }
}

pub fn log_event(conn: &Connection, category: &str, severity: &str, message: &str, details: Option<&str>) {
    let _ = conn.execute(
        "INSERT INTO EventLog(id,category,severity,message,details,createdAt) VALUES(?1,?2,?3,?4,?5,?6)",
        rusqlite::params![new_id(), category, severity, message, details, now_ms()],
    );
}
