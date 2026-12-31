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

/// Создать папку данных, при первом запуске после обновления перенести базу из
/// старого персонального %APPDATA%\DiskWarden (база + WAL + свои переводы) и
/// открыть группе «Пользователи» (SID S-1-5-32-545, не зависит от языка системы)
/// право на изменение — иначе база в ProgramData была бы записываема только
/// тем пользователем, который её создал.
fn ensure_data_dir(base: &PathBuf) {
    let _ = std::fs::create_dir_all(base);
    if let Ok(app) = std::env::var("APPDATA") {
        let old = PathBuf::from(app).join("DiskWarden");
        let new_db = base.join("data.db");
        let old_db = old.join("data.db");
        // Перенос базы из персональной папки в общую — один раз при настройке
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
        }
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

pub fn db_path() -> PathBuf {
    let base = data_dir().unwrap_or_else(|| PathBuf::from("."));
    ensure_data_dir(&base);
    base.join("data.db")
}

pub fn open() -> Connection {
    let path = db_path();
    // Миграция старой незашифрованной базы на SQLCipher (один раз при обновлении)
    crate::dbkey::migrate_if_plain(&path);
    let conn = Connection::open(&path).expect("не удалось открыть SQLite");
    // Ключ шифрования (серийный номер системного диска / id системы) — первым оператором
    crate::dbkey::apply_key(&conn);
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
        -- Ф1 контент-индексации (спека docs/SPEC-OCR-INDEX.md §2/§4): источники,
        -- файлы и полнотекстовый индекс (FTS5, tokenizer=trigram). Legacy-таблицы
        -- DiskIndex/IndexedFile не трогаем — снос в следующей версии.
        CREATE TABLE IF NOT EXISTS IdxSource (
            id TEXT PRIMARY KEY, kind TEXT NOT NULL DEFAULT 'folder', path TEXT UNIQUE NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1, auto INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'idle', error TEXT,
            createdAt INTEGER NOT NULL, lastScanAt INTEGER
        );
        CREATE TABLE IF NOT EXISTS IdxFile (
            id TEXT PRIMARY KEY, sourceId TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
            ext TEXT NOT NULL DEFAULT '', sizeBytes INTEGER NOT NULL DEFAULT 0, modifiedAt INTEGER NOT NULL,
            state TEXT NOT NULL DEFAULT 'pending', error TEXT, updatedAt INTEGER NOT NULL,
            UNIQUE(sourceId, path)
        );
        CREATE INDEX IF NOT EXISTS idx_idxfile_src ON IdxFile(sourceId);
        CREATE VIRTUAL TABLE IF NOT EXISTS IdxFts USING fts5(content, fileId UNINDEXED, tokenize='trigram');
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

        CREATE TABLE IF NOT EXISTS SpaceCache(diskId TEXT PRIMARY KEY, scannedAt INTEGER NOT NULL, json TEXT NOT NULL);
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
        CREATE TABLE IF NOT EXISTS RememberedDisk (
            diskId TEXT PRIMARY KEY, code TEXT NOT NULL, name TEXT NOT NULL, target TEXT NOT NULL,
            kind TEXT NOT NULL, protocol TEXT, driveType TEXT NOT NULL DEFAULT '',
            model TEXT NOT NULL DEFAULT '', serialNumber TEXT NOT NULL DEFAULT '',
            fileSystem TEXT NOT NULL DEFAULT '', totalBytes INTEGER NOT NULL DEFAULT 0,
            usedBytes INTEGER NOT NULL DEFAULT 0, freeBytes INTEGER NOT NULL DEFAULT 0,
            usagePercent REAL NOT NULL DEFAULT 0, smartSupported INTEGER NOT NULL DEFAULT 0,
            health TEXT NOT NULL DEFAULT 'unknown', healthCause TEXT,
            isSystem INTEGER NOT NULL DEFAULT 0, temperatureC INTEGER,
            latencyMs REAL NOT NULL DEFAULT 0, driveLife TEXT,
            firstSeenAt INTEGER NOT NULL, lastSeenAt INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS ClientJob (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                targetId TEXT NOT NULL,
                reason TEXT,
                createdAt INTEGER NOT NULL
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
    // журнал: база была переведена на шифрование при этом запуске
    if crate::dbkey::MIGRATED.swap(false, std::sync::atomic::Ordering::SeqCst) {
        log_event(&conn, "system", "info", "База данных переведена на шифрование (ключ — серийный номер системного диска / id системы)", None);
    }
    // новые колонки правил (добавляются, если их ещё нет)
    for stmt in [
        "ALTER TABLE CleanupRule ADD COLUMN kind TEXT NOT NULL DEFAULT 'files'",
        "ALTER TABLE CleanupRule ADD COLUMN diskIds TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE CleanupRule ADD COLUMN junkCategories TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE CleanupRule ADD COLUMN archiveRuleId TEXT",
        "ALTER TABLE DiskHistory ADD COLUMN tempC INTEGER",
        "ALTER TABLE DiskHistory ADD COLUMN lifeP INTEGER",
        // SMART-счётчики для графиков вкладки «История» (2.6.0)
        "ALTER TABLE DiskHistory ADD COLUMN powerOnH INTEGER",
        "ALTER TABLE DiskHistory ADD COLUMN realloc INTEGER",
        "ALTER TABLE SpaceCache ADD COLUMN freeBytes INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE ClientJob ADD COLUMN payload TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE RememberedDisk ADD COLUMN fingerprint TEXT NOT NULL DEFAULT ''",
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
        // переработка архивации: тип (plain — по файлам, zip — сжатие в архив),
        // структура хранения (подмножество «ymd»), имя zip-архива и его уровень
        "ALTER TABLE ArchiveRule ADD COLUMN archiveMode TEXT NOT NULL DEFAULT 'plain'",
        "ALTER TABLE ArchiveRule ADD COLUMN structure TEXT NOT NULL DEFAULT 'ymd'",
        "ALTER TABLE ArchiveRule ADD COLUMN archiveName TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE ArchiveRule ADD COLUMN zipLevel INTEGER NOT NULL DEFAULT 6",
        // удержание архивов: none | days (сколько дней) | count (сколько штук)
        "ALTER TABLE ArchiveRule ADD COLUMN retentionMode TEXT NOT NULL DEFAULT 'none'",
        "ALTER TABLE ArchiveRule ADD COLUMN retentionValue INTEGER NOT NULL DEFAULT 0",
        // формат сжатия (zip|7z|tar.gz|tar.zst) — движок RustyRar
        "ALTER TABLE ArchiveRule ADD COLUMN compressFormat TEXT NOT NULL DEFAULT 'zip'",
        // условия: тихие часы (не запускать внутри окна «HH:MM»–«HH:MM») и мин. свободное место на приёмнике
        "ALTER TABLE ArchiveRule ADD COLUMN quietStart TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE ArchiveRule ADD COLUMN quietEnd TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE ArchiveRule ADD COLUMN minFreeMB INTEGER NOT NULL DEFAULT 0",
        // версионирование («локальный git попроще»): копии перезаписанных файлов в .dw-versions
        "ALTER TABLE ArchiveRule ADD COLUMN versioning INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE ArchiveRule ADD COLUMN versionKeepMode TEXT NOT NULL DEFAULT 'count'",
        "ALTER TABLE ArchiveRule ADD COLUMN versionKeepValue INTEGER NOT NULL DEFAULT 10",
        // версионирование как самостоятельный режим: наблюдаемая папка и триггер запуска
        // (change — отслеживание изменений файлов с опросом; schedule — по расписанию)
        "ALTER TABLE ArchiveRule ADD COLUMN versionSource TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE ArchiveRule ADD COLUMN versionTrigger TEXT NOT NULL DEFAULT 'schedule'",
        // живой прогресс выполнения правила (переживает перезагрузку страницы — пишется в БД)
        "ALTER TABLE ArchiveRule ADD COLUMN runState TEXT NOT NULL DEFAULT 'idle'",
        "ALTER TABLE ArchiveRule ADD COLUMN runProgress INTEGER NOT NULL DEFAULT 0",
        // встроенная архивация в правилах очистки (2.7.4)
        "ALTER TABLE CleanupRule ADD COLUMN archiveEnabled INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE CleanupRule ADD COLUMN archivePath TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE CleanupRule ADD COLUMN archiveFormat TEXT NOT NULL DEFAULT 'zip'",
        "ALTER TABLE CleanupRule ADD COLUMN archiveLevel INTEGER NOT NULL DEFAULT 6",
        // сколько архивов хранить (0 — без ограничения)
        "ALTER TABLE CleanupRule ADD COLUMN archiveKeep INTEGER NOT NULL DEFAULT 5",
    ] {
        let _ = conn.execute(stmt, []);
    }
    conn
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Поставить задачу для клиента (правило над сетевым путём выполняется в сессии пользователя).
#[allow(dead_code)]
pub fn enqueue_client_job(conn: &rusqlite::Connection, kind: &str, target_id: &str, reason: &str) {
    enqueue_client_job_payload(conn, kind, target_id, reason, "");
}
/// То же с произвольной нагрузкой (JSON) — например, сериализованный диск для анализа на клиенте.
#[allow(dead_code)] // API очереди клиентских задач — используется службой через IPC-схему БД
pub fn enqueue_client_job_payload(conn: &rusqlite::Connection, kind: &str, target_id: &str, reason: &str, payload: &str) {
    let exists: bool = conn
        .query_row(
            "SELECT 1 FROM ClientJob WHERE kind=?1 AND targetId=?2 LIMIT 1",
            rusqlite::params![kind, target_id],
            |_| Ok(true),
        )
        .unwrap_or(false);
    if !exists {
        let _ = conn.execute(
            "INSERT INTO ClientJob(id,kind,targetId,reason,createdAt,payload) VALUES(?1,?2,?3,?4,?5,?6)",
            rusqlite::params![new_id(), kind, target_id, reason, now_ms(), payload],
        );
    }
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
        animationsEnabled: bool_setting(conn, "animationsEnabled", true),
        rulesPaused: bool_setting(conn, "rulesPaused", false),
        logRetentionDays: num("logRetentionDays", 30),
        historyIntervalMin: num("historyIntervalMin", 5).clamp(2, 60),
        pollActivitySec: num("pollActivitySec", 5).clamp(1, 120),
        serviceBackground: bool_setting(conn, "serviceBackground", true),
        serviceIdleActivitySec: num("serviceIdleActivitySec", 60).clamp(5, 900),
        serviceIdleHistoryMin: num("serviceIdleHistoryMin", 15).clamp(5, 180),
        pollTempSec: num("pollTempSec", 60).clamp(5, 600),
        pollStateSec: num("pollStateSec", 15).clamp(5, 120),
        detectRemovable: bool_setting(conn, "detectRemovable", true),
        watchNetworkChanges: bool_setting(conn, "watchNetworkChanges", false),
        notifyProblems: bool_setting(conn, "notifyProblems", true),
        notifyRules: bool_setting(conn, "notifyRules", false),
        notifyCritTemp: bool_setting(conn, "notifyCritTemp", false),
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
        trayDisksMode: {
            let m = get_setting(conn, "trayDisksMode").unwrap_or_else(|| "all".into());
            if m == "issues" { m } else { "all".into() }
        },
        usageWarnPercent: num("usageWarnPercent", 70).clamp(5, 95),
        usageCritPercent: num("usageCritPercent", 85).clamp(6, 100),
        language: get_setting(conn, "language").unwrap_or_else(|| "system".into()),
        lanAccess: bool_setting(conn, "lanAccess", false),
        webPort: num("webPort", crate::webaccess::DEFAULT_WEB_PORT).clamp(1024, 65535),
        webPortActual: 0,
        webLogin: {
            let v = get_setting(conn, "webLogin").unwrap_or_default();
            if v.trim().is_empty() { crate::webaccess::DEFAULT_WEB_LOGIN.to_string() } else { v }
        },
        webPasswordSet: get_setting(conn, "webPasswordHash").is_some_and(|h| !h.is_empty()),
        lanUrls: vec![],
        local_api_enabled: bool_setting(conn, "localApiEnabled", true),
        // Веб-панель всегда включена (тумблер убран из настроек):
        // мониторы DWM подключаются по dwmServer независимо, а веб закрыт авторизацией.
        web_enabled: true,
        web_whitelist: serde_json::from_str(&get_setting(conn, "webWhitelist").unwrap_or_default()).unwrap_or_default(),
        mcp_enabled: bool_setting(conn, "mcpEnabled", false),
        mcp_read_only: bool_setting(conn, "mcpReadOnly", true),
        // API для мониторов DWM включается автоматически, как только задан адрес сервера (tумблер убран).
        apiEnabled: bool_setting(conn, "apiEnabled", false)
            || get_setting(conn, "dwmServer").map(|v| !v.trim().is_empty()).unwrap_or(false),
        apiKey: get_setting(conn, "apiKey").unwrap_or_default(),
        dwm_server: get_setting(conn, "dwmServer").unwrap_or_default(),
        dwm_port: num("dwmPort", crate::webaccess::DEFAULT_WEB_PORT).clamp(1, 65535),
        dwm_status: {
            let srv = get_setting(conn, "dwmServer").unwrap_or_default();
            if srv.trim().is_empty() {
                "not_configured".into()
            } else {
                get_setting(conn, "dwmStatus").unwrap_or_else(|| "connecting".into())
            }
        },
        auto_update_check: bool_setting(conn, "autoUpdateCheck", true),
        update_folder: get_setting(conn, "updateFolder").unwrap_or_default(),
        auto_analysis_enabled: bool_setting(conn, "autoAnalysisEnabled", false),
        llm_tags_enabled: bool_setting(conn, "llmTagsEnabled", true),
        auto_analysis_min_change_gb: num("autoAnalysisMinChangeGb", 5).clamp(1, 1000),
        auto_analysis_max_load_percent: num("autoAnalysisMaxLoadPercent", 10).clamp(2, 50),
        run_as_admin: bool_setting(conn, "run_as_admin", true),
        backup_auto: bool_setting(conn, "backupAuto", true),
        backup_freq: {
            let f = get_setting(conn, "backupFreq").unwrap_or_else(|| "daily".into());
            if f == "weekly" { f } else { "daily".into() }
        },
        backup_day: num("backupDay", 6).clamp(0, 6),
        backup_time: get_setting(conn, "backupTime").filter(|v| crate::engine::parse_hm(v).is_some()).unwrap_or_else(|| "03:00".into()),
        backup_keep: num("backupKeep", 7).clamp(1, 60),
        history_days: num("historyDays", 35).clamp(7, 365),
        keep_previous_year: bool_setting(conn, "keepPreviousYear", true),
        db_compact_auto: bool_setting(conn, "dbCompactAuto", true),
        db_compact_mb: num("dbCompactMb", 1_000_000).clamp(10, 1_000_000),
    }
}

pub fn log_event(conn: &Connection, category: &str, severity: &str, message: &str, details: Option<&str>) {
    // Дедупликация спама: одинаковое событие той же важности в течение минуты не пишем повторно.
    let now = now_ms();
    let dup: bool = conn
        .query_row(
            "SELECT 1 FROM EventLog WHERE category=?1 AND severity=?2 AND message=?3 AND createdAt>?4 LIMIT 1",
            rusqlite::params![category, severity, message, now - 60_000],
            |_| Ok(true),
        )
        .unwrap_or(false);
    if dup {
        return;
    }
    let _ = conn.execute(
        "INSERT INTO EventLog(id,category,severity,message,details,createdAt) VALUES(?1,?2,?3,?4,?5,?6)",
        rusqlite::params![new_id(), category, severity, message, details, now],
    );
}

// ───────────── тест-обвязка (компилируется только в тестовых сборках) ─────────────

#[cfg(test)]
pub(crate) mod testkit {
    use crate::dto::RealDisk;
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// Глобальный блокиратор для тестов, меняющих переменные окружения процесса
    /// (ProgramData / WINDIR) — иначе параллельные тесты будут конфликтовать
    pub static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// Уникальный временный каталог (безопасен для параллельных тестов)
    pub fn tmp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("dw-test-{tag}-{pid}-{nanos}"));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    /// Выставить переменную окружения и восстановить прежнюю после f
    pub fn with_env(key: &str, val: &str, f: impl FnOnce()) {
        let old = std::env::var(key).ok();
        std::env::set_var(key, val);
        f();
        match old {
            Some(v) => std::env::set_var(key, v),
            None => std::env::remove_var(key),
        }
    }

    /// Установить время изменения файла (мс от эпохи) — для «старых» файлов
    #[cfg(windows)]
    pub fn set_mtime(p: &std::path::Path, ms: i64) {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{CloseHandle, FILETIME, GENERIC_WRITE};
        use windows::Win32::Storage::FileSystem::{CreateFileW, SetFileTime, FILE_FLAG_BACKUP_SEMANTICS, OPEN_EXISTING};
        let w: Vec<u16> = p.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        let h = match unsafe {
            CreateFileW(
                PCWSTR(w.as_ptr()),
                GENERIC_WRITE.0,
                windows::Win32::Storage::FileSystem::FILE_SHARE_READ | windows::Win32::Storage::FileSystem::FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        } {
            Ok(h) => h,
            Err(_) => return,
        };
        if h.is_invalid() {
            return;
        }
        // интервалы по 100 нс от 1601-01-01; смещение от unix-эпохи: 11 644 473 600 000 с
        let ft100 = (ms.saturating_add(11_644_473_600_000) as u64).saturating_mul(10_000);
        let ft = FILETIME {
            dwLowDateTime: (ft100 & 0xFFFF_FFFF) as u32,
            dwHighDateTime: (ft100 >> 32) as u32,
        };
        let _ = unsafe { SetFileTime(h, None, None, Some(&ft)) };
        // хендл не закрывается автоматически: открытый хендл без FILE_SHARE_DELETE
        // блокирует последующий DeleteFile (удаление файлов в тестах)
        let _ = unsafe { CloseHandle(h) };
    }

    #[cfg(unix)]
    pub fn set_mtime(p: &std::path::Path, ms: i64) {
        use std::os::unix::ffi::OsStrExt;
        let ts = [
            libc::Timespec { tv_sec: ms.div_euclid(1000), tv_nsec: (ms.rem_euclid(1000) as i64) * 1_000_000 },
            libc::Timespec { tv_sec: ms.div_euclid(1000), tv_nsec: 0 },
        ];
        let bytes = p.as_os_str().as_bytes();
        unsafe {
            libc::utimensat(libc::AT_FDCWD, bytes.as_ptr() as *const std::os::raw::c_char, ts.as_ptr(), 0);
        }
    }

    /// Фейковый RealDisk для тестов, не трогающих реальную систему
    pub fn fake_disk(id: &str, code: &str, target: &str, kind: &str) -> RealDisk {
        RealDisk {
            id: id.to_string(),
            code: code.to_string(),
            name: code.to_string(),
            target: target.to_string(),
            kind: kind.to_string(),
            protocol: None,
            drive_type: "hdd".to_string(),
            model: String::new(),
            serial: String::new(),
            file_system: "NTFS".to_string(),
            total_bytes: 1_000_000_000,
            free_bytes: 500_000_000,
            is_system: false,
            temperature_c: None,
            smart_supported: false,
            smart_source: "unavailable".into(),
            smart_unavailable_reason: Some("no_data".into()),
            virtual_disk: false,
            hidden: false,
            health: "good".to_string(),
            health_cause: None,
            latency_ms: 0.0,
            drive_life: None,
            fingerprint: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;
    use rusqlite::Connection;

    fn mem_with_settings() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT NOT NULL);").unwrap();
        c
    }

    #[test]
    fn settings_kv_roundtrip() {
        let c = mem_with_settings();
        assert!(get_setting(&c, "no-such-key").is_none());
        set_setting(&c, "theme", "light");
        assert_eq!(get_setting(&c, "theme").as_deref(), Some("light"));
        // upsert: повторная запись перезаписывает значение
        set_setting(&c, "theme", "dark");
        assert_eq!(get_setting(&c, "theme").as_deref(), Some("dark"));
    }

    #[test]
    fn settings_defaults() {
        let c = mem_with_settings();
        let s = get_settings(&c);
        assert_eq!(s.historyIntervalMin, 5);
        assert_eq!(s.theme, "dark");
        assert_eq!(s.logRetentionDays, 30);
        assert_eq!(s.backup_time, "03:00");
        assert_eq!(s.webPort, crate::webaccess::DEFAULT_WEB_PORT);
        assert_eq!(s.history_days, 35);
        assert_eq!(s.backup_keep, 7);
        assert_eq!(s.textSizeDelta, 0);
        assert_eq!(s.language, "system");
        assert_eq!(s.backup_freq, "daily");
        assert!(s.autostart && s.confirmCleanup && s.notifyProblems && s.notifyFreeSpace);
        assert!(!s.rulesPaused && !s.apiEnabled && !s.lanAccess);
        assert!(!s.webPasswordSet);
        assert!(s.lanUrls.is_empty());
        assert_eq!(s.webPortActual, 0);
    }

    #[test]
    fn settings_clamps_and_bad_values() {
        let c = mem_with_settings();
        set_setting(&c, "historyIntervalMin", "1"); // clamp(2,60)
        set_setting(&c, "textSizeDelta", "9"); // clamp(-5,5)
        set_setting(&c, "backupDay", "9"); // clamp(0,6)
        set_setting(&c, "dbCompactMb", "5"); // clamp(10,…)
        set_setting(&c, "backupFreq", "weekly");
        set_setting(&c, "backupTime", "99:99"); // невалидное время → дефолт
        set_setting(&c, "webPasswordHash", "hash");
        let s = get_settings(&c);
        assert_eq!(s.historyIntervalMin, 2);
        assert_eq!(s.textSizeDelta, 5);
        assert_eq!(s.backup_day, 6);
        assert_eq!(s.db_compact_mb, 10);
        assert_eq!(s.backup_freq, "weekly");
        assert_eq!(s.backup_time, "03:00");
        assert!(s.webPasswordSet);
        // мусор вместо числа → дефолт
        set_setting(&c, "historyIntervalMin", "abc");
        assert_eq!(get_settings(&c).historyIntervalMin, 5);
        // неизвестное значение freq → daily
        set_setting(&c, "backupFreq", "something");
        assert_eq!(get_settings(&c).backup_freq, "daily");
    }

    #[test]
    fn new_id_and_now_ms() {
        let a = new_id();
        let b = new_id();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
        let t = now_ms();
        assert!((chrono::Utc::now().timestamp_millis() - t).abs() < 5_000);
    }

    #[test]
    fn log_event_writes_row() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE EventLog (id TEXT PRIMARY KEY, category TEXT NOT NULL, severity TEXT NOT NULL, message TEXT NOT NULL, details TEXT, createdAt INTEGER NOT NULL);",
        )
        .unwrap();
        log_event(&c, "cleanup", "success", "тест", Some("{\"x\":1}"));
        let row: (String, String, String, Option<String>, i64) = c
            .query_row("SELECT category, severity, message, details, createdAt FROM EventLog", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap();
        assert_eq!(row.0, "cleanup");
        assert_eq!(row.1, "success");
        assert_eq!(row.2, "тест");
        assert_eq!(row.3.as_deref(), Some("{\"x\":1}"));
        assert!(row.4 > 0);
    }

    #[test]
    fn open_creates_schema_and_is_idempotent() {
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let base = testkit::tmp_dir("db-open");
        // ensure_data_dir — Once: каталог создаём сами (иначе второй тест с
        // оверрайдом получит open() без каталога). APPDATA — на несуществующий
        // путь, чтобы не триггерить перенос из настоящего профиля.
        std::fs::create_dir_all(base.join("DiskWarden")).unwrap();
        let fake_appdata = base.join("appdata-none");
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &fake_appdata.to_string_lossy(), || {
                let conn = open();
                assert!(base.join("DiskWarden").join("data.db").exists());
                // все таблицы схемы созданы
                for t in [
                    "DiskHistory", "DiskIndex", "IndexedFile", "CleanupRule", "ArchiveRule",
                    "EventLog", "IgnoredFile", "AppSetting", "DiskHistoryDaily", "EventLogDaily",
                    "IdxSource", "IdxFile", "IdxFts",
                ] {
                    let n: i64 = conn
                        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1", [t], |r| r.get(0))
                        .unwrap();
                    assert_eq!(n, 1, "таблица {t} не создана");
                }
                // колонки из optional-ALTER-миграций присутствуют
                for (table, col) in [
                    ("CleanupRule", "kind"),
                    ("CleanupRule", "diskIds"),
                    ("CleanupRule", "junkCategories"),
                    ("CleanupRule", "scheduleDays"),
                    ("DiskHistory", "powerOnH"),
                    ("DiskHistory", "tbw"),
                    ("ArchiveRule", "originalAction"),
                ] {
                    let n: i64 = conn
                        .query_row("SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name=?2", [table, col], |r| r.get(0))
                        .unwrap();
                    assert_eq!(n, 1, "колонка {table}.{col} отсутствует");
                }
                // второй open() идемпотентен: CREATE IF NOT EXISTS + optional ALTER не падают
                let conn2 = open();
                let n: i64 = conn2
                    .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table'", [], |r| r.get(0))
                    .unwrap();
                assert!(n >= 10);
                // KV и журнал на реальной базе
                set_setting(&conn, "theme", "light");
                assert_eq!(get_setting(&conn, "theme").as_deref(), Some("light"));
                log_event(&conn, "system", "info", "тест миграции", None);
                let n: i64 = conn.query_row("SELECT COUNT(*) FROM EventLog", [], |r| r.get(0)).unwrap();
                assert!(n >= 1);
            });
        });
        let _ = std::fs::remove_dir_all(&base);
    }
}
