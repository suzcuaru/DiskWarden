// DTO-типы API — 1:1 с src/lib/types.ts фронтенда.
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize)]
pub struct HistoryPoint {
    pub t: i64,
    pub used: i64,
    pub tempC: Option<i64>,
    pub lifeP: Option<i64>,
    // SMART-счётчики на момент записи (копятся с 2.6.0; None — атрибута нет)
    pub powerOnH: Option<i64>, // 09: наработка, часы
    pub realloc: Option<i64>,  // 05: переназначенные секторы
    pub pending: Option<i64>,  // C5: нестабильные секторы
    pub uncorrect: Option<i64>,// C6: неисправимые секторы
    pub tbw: Option<i64>,      // байт записано всего (241/F1 и аналоги)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DriveLifeDTO {
    pub sparePercent: Option<i64>,
    pub wearPercent: Option<i64>,
    pub lifeLeftPercent: Option<i64>,
    pub tbwBytes: Option<i64>,
    pub ratedTbwBytes: Option<i64>,
    pub powerOnHours: Option<i64>,
    pub powerCycles: Option<i64>,
    pub unsafeShutdowns: Option<i64>,
}

#[derive(Clone, Serialize)]
pub struct DiskDTO {
    pub id: String,
    pub code: String,
    pub name: String,
    pub target: String,
    pub kind: String,
    pub protocol: Option<String>,
    pub driveType: String,
    pub model: String,
    pub serialNumber: String,
    pub fileSystem: String,
    pub totalBytes: i64,
    pub usedBytes: i64,
    pub freeBytes: i64,
    pub usagePercent: f64,
    pub smartSupported: bool,
    pub health: String,
    pub isSystem: bool,
    pub temperatureC: Option<i64>,
    pub latencyMs: f64,
    pub scanSlow: bool,
    pub sparkline: Vec<HistoryPoint>,
    pub driveLife: Option<DriveLifeDTO>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SmartDTO {
    pub attrId: i64,
    pub name: String,
    pub value: i64,
    pub worst: i64,
    pub threshold: i64,
    pub raw: String,
    pub status: String,
}

#[derive(Clone, Serialize)]
pub struct DiskDetailsDTO {
    #[serde(flatten)]
    pub disk: DiskDTO,
    pub smart: Vec<SmartDTO>,
    pub history: Vec<HistoryPoint>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDTO {
    pub autostart: bool,
    pub startMinimized: bool,
    pub confirmCleanup: bool,
    pub rulesPaused: bool,
    pub logRetentionDays: i64,
    pub historyIntervalMin: i64,
    /// период сэмплирования скорости дисков, с
    pub pollActivitySec: i64,
    /// период обновления SMART/температуры (TTL кэша), с
    pub pollTempSec: i64,
    /// период опроса /api/state интерфейсом (занятость, место), с
    pub pollStateSec: i64,
    /// определять съёмные носители (флешки, внешние USB)
    pub detectRemovable: bool,
    pub watchNetworkChanges: bool,
    pub notifyProblems: bool,
    pub notifyFreeSpace: bool,
    pub theme: String,
    pub textSizeDelta: i64,
    pub trayItemOpen: bool,
    pub trayItemQuick: bool,
    pub trayItemPause: bool,
    pub trayItemLogs: bool,
    pub trayItemSettings: bool,
    pub trayItemExit: bool,
    pub trayHoverInfo: String,
    /// "system" или код языка (ru, en или код пользовательского файла)
    pub language: String,
    /// интерфейс доступен из локальной сети
    pub lanAccess: bool,
    /// порт из настроек и фактический (если настроенный занят — другой)
    pub webPort: i64,
    pub webPortActual: i64,
    pub webPasswordSet: bool,
    /// адреса вида http://192.168.1.10:8477
    pub lanUrls: Vec<String>,
    /// API для внешних программ
    pub apiEnabled: bool,
    /// ключ API (пустой, если у запроса нет полного доступа)
    pub apiKey: String,
    /// проверять обновления автоматически (раз в час)
    pub auto_update_check: bool,
    /// резервные копии базы по расписанию
    pub backup_auto: bool,
    /// "daily" | "weekly"
    pub backup_freq: String,
    /// день недели для еженедельной копии (0=Пн..6=Вс)
    pub backup_day: i64,
    /// время копии «ЧЧ:ММ»
    pub backup_time: String,
    /// сколько копий хранить
    pub backup_keep: i64,
    /// сколько дней хранить детальную историю (старше — по дню в DiskHistoryDaily)
    pub history_days: i64,
    /// сжимать базу автоматически при достижении размера
    pub db_compact_auto: bool,
    /// порог автоматического сжатия, МБ
    pub db_compact_mb: i64,
}

#[derive(Clone, Serialize)]
pub struct EngineStats {
    pub disks: i64,
    pub localDisks: i64,
    pub networkDisks: i64,
    pub totalBytes: i64,
    pub freeBytes: i64,
    pub activeRules: i64,
    pub logsToday: i64,
    pub engineStartedAt: i64,
    pub nextRunAt: Option<i64>,
    pub indexedFiles: i64,
    /// data.db + wal + shm
    pub dbSizeBytes: i64,
}

#[derive(Clone, Serialize)]
pub struct StateDTO {
    pub version: String,
    pub disks: Vec<DiskDTO>,
    pub settings: SettingsDTO,
    pub stats: EngineStats,
}

#[derive(Clone, Serialize)]
pub struct CleanupRuleDTO {
    pub id: String,
    pub name: String,
    pub diskId: Option<String>,
    pub diskName: Option<String>,
    pub diskKind: Option<String>,
    pub path: String,
    pub fileTypes: String,
    pub olderThanDays: Option<i64>,
    pub triggerType: String,
    pub intervalHours: Option<i64>,
    pub usagePercent: Option<i64>,
    pub freeSpaceMb: Option<i64>,
    pub includeSubfolders: bool,
    pub deleteEmptyFolders: bool,
    pub enabled: bool,
    pub lastRunAt: Option<i64>,
    pub lastRunResult: Option<String>,
    pub nextRunAt: Option<i64>,
    /// расписание: дни недели (0=Пн..6=Вс, пусто — каждый день) и время «ЧЧ:ММ»
    /// (None — интервальный режим «каждые intervalHours часов»)
    pub scheduleDays: Vec<i64>,
    pub scheduleTime: Option<String>,
    /// "files" — удалять файлы по шаблону в папке; "junk" — чистить системный мусор;
    /// "duplicates" — искать дубликаты и записывать отчёт в журнал (ничего не удаляет)
    #[serde(default = "default_rule_kind")]
    pub kind: String,
    /// к каким дискам относится правило ("*" — все локальные)
    #[serde(default)]
    pub diskIds: Vec<String>,
    /// категории мусора для kind = "junk" (пусто — безопасный набор)
    #[serde(default)]
    pub junkCategories: Vec<String>,
}

fn default_rule_kind() -> String {
    "files".into()
}

#[derive(Clone, Serialize)]
pub struct ArchiveRuleDTO {
    pub id: String,
    pub name: String,
    pub sourcePath: String,
    pub targetPath: String,
    pub fileTypes: String,
    pub dateSource: String,
    pub intervalHours: i64,
    pub enabled: bool,
    pub lastRunAt: Option<i64>,
    pub lastRunResult: Option<String>,
    /// расписание: дни недели (0=Пн..6=Вс, пусто — каждый день) и время «ЧЧ:ММ»
    /// (None — интервальный режим «каждые intervalHours часов»)
    pub scheduleDays: Vec<i64>,
    pub scheduleTime: Option<String>,
    /// "schedule" — по расписанию; "onconnect" — при подключении устройства
    pub triggerType: String,
    /// идентификатор устройства (disk.id) для triggerType="onconnect"; пусто — любое съёмное
    pub deviceKey: String,
    /// "move" — переместить; "keep" — скопировать, оставить оригинал; "delete" — скопировать и удалить
    pub originalAction: String,
}

#[derive(Clone, Serialize)]
pub struct JunkCategoryResult {
    pub categoryId: String,
    pub label: String,
    pub path: String,
    pub filesFound: i64,
    pub bytes: i64,
    pub samples: Vec<String>,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct DuplicateFile {
    pub path: String,
    pub size: i64,
    pub modifiedAt: i64,
}

#[derive(Clone, Serialize)]
pub struct DuplicateGroup {
    pub id: String,
    pub hash: String,
    pub fileName: String,
    pub files: Vec<DuplicateFile>,
    pub wastedBytes: i64,
}

#[derive(Clone, Serialize)]
pub struct IndexDTO {
    pub diskId: String,
    pub diskName: String,
    pub diskTarget: String,
    pub diskKind: String,
    pub enabled: bool,
    pub watchChanges: bool,
    pub filesCount: i64,
    pub totalBytes: i64,
    pub dbSizeMb: f64,
    pub lastScanAt: Option<i64>,
    pub scanDurationSec: f64,
    pub status: String,
}

#[derive(Clone, Serialize)]
pub struct LogDTO {
    pub id: String,
    pub category: String,
    pub severity: String,
    pub message: String,
    pub details: Option<String>,
    pub createdAt: i64,
}

#[derive(Clone, Serialize)]
pub struct ArchiveMovedFile {
    pub name: String,
    pub size: i64,
    pub fromPath: String,
    pub toPath: String,
    pub date: String,
}

#[derive(Clone, Serialize)]
pub struct ArchivePreviewDTO {
    pub ruleName: String,
    pub globalIndex: String,
    pub yearIndex: String,
    pub monthIndex: String,
    pub dayIndex: String,
    pub year: i64,
    pub month: String,
    pub day: i64,
    pub files: Vec<ArchiveMovedFile>,
}

#[derive(Clone, Serialize)]
pub struct IndexedFileDTO {
    pub id: String,
    pub diskId: String,
    pub diskName: String,
    pub diskCode: String,
    pub name: String,
    pub path: String,
    pub ext: String,
    pub sizeBytes: i64,
    pub modifiedAt: i64,
}

#[derive(Clone, Serialize)]
pub struct IndexSearchDTO {
    pub query: String,
    pub total: i64,
    pub truncated: bool,
    pub results: Vec<IndexedFileDTO>,
}

// ── внутреннее представление реального диска (живое перечисление) ──
// Serialize/Deserialize нужны для передачи сетевых томов от клиента службе:
// служба (LocalSystem) не видит net use из пользовательской сессии.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct RealDisk {
    pub id: String,
    pub code: String,
    pub name: String,
    pub target: String,       // "C:\" или "\\\\NAS\\Media"
    pub kind: String,         // local | network
    pub protocol: Option<String>,
    pub drive_type: String,   // nvme | ssd | hdd | share
    pub model: String,
    pub serial: String,
    pub file_system: String,
    pub total_bytes: i64,
    pub free_bytes: i64,
    pub is_system: bool,
    pub temperature_c: Option<i64>,
    pub smart_supported: bool,
    pub health: String,
    pub latency_ms: f64,
    pub drive_life: Option<DriveLifeDTO>,
}
