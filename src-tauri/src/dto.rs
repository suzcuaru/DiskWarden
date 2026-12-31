// DTO-типы API — 1:1 с src/lib/types.ts фронтенда.
// camelCase-поля — сознательный контракт API (1:1 с src/lib/types.ts), имена не менять.
#![allow(non_snake_case)]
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
    /// Источник SMART: ata | wmi | nvme | temperature | unavailable
    pub smartSource: String,
    /// Причина недоступности SMART: virtual_disk | removable | driver | no_data | network | unsupported_os
    pub smartUnavailableReason: Option<String>,
    /// Виртуальный диск (гипервизор не пробрасывает SMART)
    pub virtualDisk: bool,
    #[serde(default)]
    pub hidden: bool,
    pub health: String,
    pub healthCause: Option<String>,
    pub isSystem: bool,
    pub temperatureC: Option<i64>,
    pub latencyMs: f64,
    pub scanSlow: bool,
    pub sparkline: Vec<HistoryPoint>,
    pub driveLife: Option<DriveLifeDTO>,
    pub connected: bool,
    pub lastSeenAt: Option<i64>,
    /// Учётная запись, закреплённая за сетевым диском (netCreds), если известна
    #[serde(default)]
    pub credUser: Option<String>,
    /// Сетевой диск без учётной записи — доступ только в режиме просмотра
    #[serde(default)]
    pub accessLimited: bool,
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
    /// плавные анимации интерфейса (выключение экономит ресурсы)
    pub animationsEnabled: bool,
    pub rulesPaused: bool,
    pub logRetentionDays: i64,
    pub historyIntervalMin: i64,
    /// период сэмплирования скорости дисков, с
    pub pollActivitySec: i64,
    /// служба собирает данные и при закрытом приложении (фоновый режим)
    pub serviceBackground: bool,
    /// период сэмплирования скорости дисков без открытого приложения (экономный режим), с
    pub serviceIdleActivitySec: i64,
    /// период замеров занятости/SMART без открытого приложения (экономный режим), мин
    pub serviceIdleHistoryMin: i64,
    /// период обновления SMART/температуры (TTL кэша), с
    pub pollTempSec: i64,
    /// период опроса /api/state интерфейсом (занятость, место), с
    pub pollStateSec: i64,
    /// определять съёмные носители (флешки, внешние USB)
    pub detectRemovable: bool,
    pub watchNetworkChanges: bool,
    pub notifyProblems: bool,
    /// тост при отработке правила очистки/архивации
    pub notifyRules: bool,
    /// отдельный тост перегрева (независимо от notifyProblems)
    pub notifyCritTemp: bool,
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
    /// какие диски показывать в панели трея: "all" или только "issues" (проблемные + системный)
    pub trayDisksMode: String,
    /// порог занятости «внимание» (жёлтый), % — шкала отображения интерфейса
    pub usageWarnPercent: i64,
    /// порог занятости «тревога» (красный), %
    pub usageCritPercent: i64,
    /// "system" или код языка (ru, en или код пользовательского файла)
    pub language: String,
    /// интерфейс доступен из локальной сети
    pub lanAccess: bool,
    /// порт из настроек и фактический (если настроенный занят — другой)
    pub webPort: i64,
    pub webPortActual: i64,
    /// логин для входа в веб-панель (по умолчанию admin)
    pub webLogin: String,
    pub webPasswordSet: bool,
    /// адреса вида http://192.168.1.10:8477
    pub lanUrls: Vec<String>,
    /// простой локальный API: доступ с 127.0.0.1 без пароля (выключен — localhost отвечает как сеть)
    pub local_api_enabled: bool,
    /// веб-интерфейс включён; false = режим «только DWM» (статика и прочий API закрыты)
    pub web_enabled: bool,
    /// белый список IP/CIDR для доступа к веб-интерфейсу из сети (пустой = без ограничения)
    pub web_whitelist: Vec<String>,
    /// MCP-сервер включён вручную (endpoint /api/mcp, только localhost)
    pub mcp_enabled: bool,
    pub mcp_read_only: bool,
    /// API для внешних программ
    pub apiEnabled: bool,
    /// ключ API (пустой, если у запроса нет полного доступа)
    pub apiKey: String,
    /// адрес (IP или host[:port]) сервера DWM — задаётся в настройках приложения
    pub dwm_server: String,
    /// порт сервера DWM (если не указан в адресе)
    pub dwm_port: i64,
    /// состояние связи службы с сервером DWM: not_configured/connecting/connected/error
    pub dwm_status: String,
    /// проверять обновления автоматически (раз в час)
    pub auto_update_check: bool,
    /// папка локальных обновлений: установщики DiskWarden-Setup-*.exe
    pub update_folder: String,
    /// фоновый авто-анализ места: включён, порог изменения объёма (ГБ) и потолок нагрузки (%)
    pub auto_analysis_enabled: bool,
    pub auto_analysis_min_change_gb: i64,
    pub auto_analysis_max_load_percent: i64,
    /// ИИ-подписи папок в анализе места (модель из пака)
    pub llm_tags_enabled: bool,
    /// запускать клиент с правами администратора (для SMART на всех дисках)
    pub run_as_admin: bool,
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
    /// хранить дневную историю и журнал за прошлый календарный год (иначе только текущий год)
    pub keep_previous_year: bool,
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
    /// имя ПК (для шапки веб-версии)
    pub hostName: String,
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
    /// архив-правило, выполняемое перед очисткой (legacy)
    #[serde(default)]
    pub archiveRuleId: Option<String>,
    /// встроенная архивация удаляемых файлов (kind = "files")
    #[serde(default)]
    pub archiveEnabled: bool,
    #[serde(default)]
    pub archivePath: String,
    /// "zip" — архив ZIP; "copy" — без сжатия, копия в папку
    #[serde(default)]
    pub archiveFormat: String,
    /// степень сжатия 0–9 (0 — без сжатия) для ZIP
    #[serde(default)]
    pub archiveLevel: i64,
    /// сколько последних архивов хранить (0 — все)
    #[serde(default)]
    pub archiveKeep: i64,
}

#[allow(dead_code)] // вызывается serde при Deserialize (rule.kind)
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
    /// "plain" — папка-архив; "zip" — один zip-архив
    pub archiveMode: String,
    /// структура приёмника: подстрока "ymd" (год/месяц/день), "" — плоско
    pub structure: String,
    /// имя zip-архива (режим zip); пусто — "archive"
    pub archiveName: String,
    /// степень сжатия 1..=9 (режим zip)
    pub zipLevel: i64,
    /// "none" | "days" (хранить N дней) | "count" (хранить N последних)
    pub retentionMode: String,
    /// значение удержания (дни или количество); 0 — без очистки
    pub retentionValue: i64,
    /// формат сжатия: zip | 7z | tar.gz | tar.zst (движок RustyRar)
    pub compressFormat: String,
    /// тихие часы «HH:MM»–«HH:MM»: внутри окна правило не запускается (пусто — нет окна)
    pub quietStart: String,
    pub quietEnd: String,
    /// минимальное свободное место на приёмнике, МБ (0 — не проверять)
    pub minFreeMb: i64,
    /// версионирование: копии перезаписанных файлов в .dw-versions (откат)
    pub versioning: bool,
    /// "count" (N последних версий на файл) | "days" (хранить N дней)
    pub versionKeepMode: String,
    pub versionKeepValue: i64,
    /// живой прогресс: idle | queued | running (пишется в БД, переживает перезагрузку страницы)
    pub runState: String,
    /// 0..=100
    pub runProgress: i64,
    /// режим «Версии»: наблюдаемая папка (пусто — обычное правило архивации)
    pub versionSource: String,
    /// триггер версии: "schedule" (по расписанию) | "change" (при изменении файлов)
    pub versionTrigger: String,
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

#[allow(dead_code)]
#[derive(Clone, Serialize)]
pub struct DuplicateFile {
    pub path: String,
    pub size: i64,
    pub modifiedAt: i64,
}

#[allow(dead_code)] // зеркало типов фронтенда (types.ts): дубликаты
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
    pub sourcePath: String,
    pub targetPath: String,
    /// "plain" | "zip"
    pub archiveMode: String,
    /// человекочитаемая структура приёмника («Год\Месяц\День» или «без вложенных папок»)
    pub structureLabel: String,
    pub files: Vec<ArchiveMovedFile>,
}

/// Одна сохранённая версия файла в каталоге .dw-versions.
#[derive(Clone, Serialize)]
pub struct ArchiveVersionEntry {
    /// имя файла версии: «ГГГГММДД-ЧЧММСС_original.ext»
    pub name: String,
    pub size: i64,
    pub mtime: i64,
}

/// Файл приёмника, у которого есть сохранённые версии (версионирование).
#[derive(Clone, Serialize)]
pub struct ArchiveVersionsFile {
    /// относительный путь внутри приёмника
    pub path: String,
    /// текущий файл (если ещё существует): размер и время изменения
    pub size: i64,
    pub mtime: i64,
    /// версии, новые сверху
    pub versions: Vec<ArchiveVersionEntry>,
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

// ── Ф1 контент-индексации (спека docs/SPEC-OCR-INDEX.md §8.1 — контракт фиксирован) ──

/// Источник индексации + счётчики по его файлам (GET /api/index/sources).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexSourceDTO {
    pub id: String,
    pub kind: String, // "disk" | "folder"
    pub path: String,
    pub enabled: bool,
    pub auto: bool,
    pub status: String, // "idle" | "scanning" | "unavailable"
    pub error: Option<String>,
    pub created_at: i64,
    pub last_scan_at: Option<i64>,
    pub files: i64,
    pub pending: i64,
    pub done: i64,
    pub failed: i64,
    pub ocr_pending: i64,
}

/// Итог завершённого скана (GET /api/index/job?id=, поле summary).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexJobSummaryDTO {
    pub files_indexed: i64,
    pub duration_sec: f64,
}

/// Прогресс job'а скана (GET /api/index/job?id=) — контракт 8.1.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexJobDTO {
    pub ok: bool,
    pub done: bool,
    pub phase: String, // "scan" | "extract"
    pub files_done: i64,
    pub files_total: i64,
    pub current_path: String,
    pub errors: i64,
    pub summary: Option<IndexJobSummaryDTO>,
}

/// Один результат полнотекстового поиска (GET /api/index/full-search).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexFullSearchResultDTO {
    pub file_id: String,
    pub name: String,
    pub path: String,
    pub ext: String,
    pub size_bytes: i64,
    pub modified_at: i64,
    /// фрагмент с маркерами <mark>…</mark> (фронт рендерит как элементы)
    pub snippet: String,
    pub score: f64,
    pub kind: String, // "text" (OCR — Ф2)
}

/// Ответ GET /api/index/full-search — контракт 8.1.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullSearchDTO {
    pub total: i64,
    pub results: Vec<IndexFullSearchResultDTO>,
}
/// Ответ GET /api/index/file-content?id= — проиндексированный текст документа
/// для боковой панели просмотра результатов поиска.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexFileContentDTO {
    pub file_id: String,
    pub name: String,
    pub path: String,
    pub ext: String,
    pub size_bytes: i64,
    pub modified_at: i64,
    pub content: String,
    /// текст обрезан до PREVIEW_MAX_CHARS
    pub truncated: bool,
}

/// OCR-пак (Ф2, спека §1/§6/§8): статус надстройки + sidecar llama-server.
/// Базовые поля 8.1 (installed/version/path/missing) не меняются, расширение минимально.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrPackDTO {
    pub installed: bool,
    pub version: Option<String>,
    /// название активной модели из манифеста v2 (PACK.json → activeModel), None — классический Xiaomi-OCR-0
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub path: Option<String>,
    pub missing: Vec<String>,
    /// предупреждение для карточки пака: RAM при инференсе ~0.9 ГБ (§6)
    pub ram_warning_gb: f64,
    /// sidecar llama-server сейчас работает
    pub running: bool,
    /// фактический порт sidecar на 127.0.0.1 (None — не запущен)
    pub port: Option<u16>,
    /// "ok" | "missing" (пак неполный) | "not-installed"
    pub status: String,
    /// человеческое пояснение статуса: чего не хватает
    pub message: Option<String>,
    /// тумблер OCR: пак участвует в сканах и в автозапуске sidecar
    pub enabled: bool,
    /// запрошенное устройство инференса: "cpu" | "gpu" (настройка ocrDevice)
    pub device: String,
    /// устройство, с которым sidecar работает/запустится (gpu без бэкенда → cpu)
    pub device_used: String,
    /// в паке есть GPU-бэкенд llama.cpp (ggml-vulkan/cuda)
    pub gpu_supported: bool,
    /// режим нагрузки модели: "max" | "medium" | "background" (настройка ocrLoadMode)
    pub load_mode: String,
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
    /// Источник SMART: ata | wmi | nvme | temperature | unavailable
    #[serde(default)]
    pub smart_source: String,
    /// Причина недоступности SMART: virtual_disk | removable | driver | no_data | network | unsupported_os
    #[serde(default)]
    pub smart_unavailable_reason: Option<String>,
    /// Виртуальный диск (гипервизор не пробрасывает SMART)
    #[serde(default)]
    pub virtual_disk: bool,
    /// Скрытый раздел (служебный/другой ОС)
    #[serde(default)]
    pub hidden: bool,
    pub health: String,
    /// Из-за чего статус «Внимание/Критично»: имя SMART-атрибута, «Температура», «Занятость».
    /// serde(default): старый клиент может прислать JSON без поля по IPC.
    #[serde(default)]
    pub health_cause: Option<String>,
    pub latency_ms: f64,
    pub drive_life: Option<DriveLifeDTO>,
    /// Идентификатор носителя: M:<маркер из корня> | S:<серийник> | F:<модель-ФС-объём> | N:<имя-объём>
    #[serde(default)]
    pub fingerprint: String,
}
