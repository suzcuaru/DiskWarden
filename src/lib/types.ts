// ─────────────────────────── DTO-типы API ───────────────────────────

export type DiskKind = "local" | "network" | "portable";
export type Health = "healthy" | "warning" | "critical" | "unknown";

export interface HistoryPoint {
  t: number; // timestamp ms
  used: number; // bytes
  tempC?: number | null; // температура на момент замера (если SMART её отдал)
  lifeP?: number | null; // остаток ресурса носителя, % (копится с этой версии)
  powerOnH?: number | null; // 09: наработка, часы (копится с 2.6.0)
  realloc?: number | null; // 05: переназначенные секторы
  pending?: number | null; // C5: нестабильные секторы
  uncorrect?: number | null; // C6: неисправимые секторы
  tbw?: number | null; // байт записано всего (241/F1 и аналоги)
}

export interface ActivityPoint {
  t: number;
  r: number; // байт/с чтение
  w: number; // байт/с запись
  /** нагрузка диска в % (% активного времени, как в диспетчере задач); в старых буферах может отсутствовать */
  u?: number;
}

/** Точка температуры из сэмплера активности (мс, °C) — плотные данные за последние сутки. */
export interface TempPoint {
  t: number;
  v: number;
}

export interface DiskDTO {
  id: string;
  code: string;
  name: string;
  target: string;
  kind: DiskKind;
  protocol: string | null;
  driveType: string;
  model: string;
  serialNumber?: string | null;
  fileSystem: string;
  totalBytes: number;
  usedBytes: number;
  freeBytes: number;
  usagePercent: number;
  smartSupported: boolean;
  /** Источник SMART: ata | wmi | nvme | temperature | unavailable */
  smartSource?: string;
  /** Причина недоступности SMART: virtual_disk | removable | driver | no_data | network | mtp | unsupported_os */
  smartUnavailableReason?: string | null;
  /** Виртуальный диск: гипервизор обычно не передаёт SMART */
  virtualDisk?: boolean;
  /** Скрытый раздел (служебный/другой ОС) — не показываем */
  hidden?: boolean;
  health: Health;
  /** Показатель, из-за которого статус «Внимание/Критично»: имя SMART-атрибута, «Температура», «Занятость». */
  healthCause?: string | null;
  isSystem: boolean;
  temperatureC: number | null; // °C, null если недоступна (сетевые тома)
  latencyMs: number;
  scanSlow: boolean;
  sparkline: HistoryPoint[];
  /** ресурс носителя: SSD/HDD — данные, сеть — null */
  driveLife: DriveLifeDTO | null;
  /** диск подключён сейчас (false — запомненный, сейчас отсутствует) */
  connected?: boolean;
  /** время последнего подключения запомненного диска (мс) */
  lastSeenAt?: number | null;
  /** учётная запись, закреплённая за сетевым диском (netCreds), если известна */
  credUser?: string | null;
  /** сетевой диск без учётной записи — доступ только в режиме просмотра */
  accessLimited?: boolean;
}

export interface SmartDTO {
  attrId: number;
  name: string;
  value: number;
  worst: number;
  threshold: number;
  raw: string;
  status: "ok" | "caution" | "critical";
}

/** Ресурс носителя (полные стандартные SMART-показатели). null — недоступно (сеть/нет данных). */
export interface DriveLifeDTO {
  /** резервная ёмкость, % (SMART 170 / NVMe C0) */
  sparePercent: number | null;
  /** использованный ресурс износа, % (wear leveling) */
  wearPercent: number | null;
  /** остаток жизни, % (SMART 231 SSD Life Left) */
  lifeLeftPercent: number | null;
  /** всего записано, байт (TBW) */
  tbwBytes: number | null;
  /** паспортный ресурс записи, байт */
  ratedTbwBytes: number | null;
  /** наработка, часов (SMART 9) */
  powerOnHours: number | null;
  /** циклы включения (SMART 12) */
  powerCycles: number | null;
  /** аварийные отключения (SMART 174) */
  unsafeShutdowns: number | null;
}

export interface DiskDetailsDTO extends DiskDTO {
  smart: SmartDTO[];
  history: HistoryPoint[];
}

export interface SettingsDTO {
  autostart: boolean;
  startMinimized: boolean;
  confirmCleanup: boolean;
  /** плавные анимации интерфейса (выключение экономит ресурсы) */
  animationsEnabled: boolean;
  rulesPaused: boolean;
  logRetentionDays: number;
  historyIntervalMin: number;
  /** период сэмплирования скорости дисков, с */
  pollActivitySec: number;
  /** период обновления SMART/температуры, с */
  pollTempSec: number;
  /** период опроса /api/state (занятость, место), с */
  pollStateSec: number;
  /** служба продолжает собирать данные, пока приложение закрыто */
  serviceBackground: boolean;
  /** период замеров активности при закрытом приложении (щадящий режим), с */
  serviceIdleActivitySec: number;
  /** период записи занятости при закрытом приложении (щадящий режим), мин */
  serviceIdleHistoryMin: number;
  /** определять съёмные носители (флешки, внешние USB) */
  detectRemovable: boolean;
  watchNetworkChanges: boolean;
  notifyProblems: boolean;
    /** тост при отработке правила очистки/архивации */
    notifyRules: boolean;
    /** отдельный тост перегрева (независимо от notifyProblems) */
    notifyCritTemp: boolean;
  notifyFreeSpace: boolean;
  theme: "dark" | "light" | "system";
  /** масштаб текста интерфейса, px от базовых 16: от -5 до +5 */
  textSizeDelta: number;
  /** состав кнопок в трей-меню */
  trayItemOpen: boolean;
  trayItemQuick: boolean;
  trayItemPause: boolean;
  trayItemLogs: boolean;
  trayItemSettings: boolean;
  trayItemExit: boolean;
  /** что показывать при наведении на значок трея */
  trayHoverInfo: "status" | "disks" | "none";
  /** какие диски показывать в панели трея: все или только проблемные + системный */
  trayDisksMode: "all" | "issues";
  /** порог занятости «внимание» (жёлтый), % */
  usageWarnPercent: number;
  /** порог занятости «тревога» (красный), % */
  usageCritPercent: number;
  /** "system" или код языка (ru, en, код пользовательского словаря) */
  language: string;
  /** интерфейс доступен из локальной сети */
  lanAccess: boolean;
  webPort: number;
  /** фактический порт (другой, если настроенный занят) */
  webPortActual: number;
  webLogin: string;
  webPasswordSet: boolean;
  lanUrls: string[];
  /** веб-интерфейс включён; выключен — только приватный API для DWM (headless) */
  webEnabled: boolean;
  apiEnabled: boolean;
  /** пустой, если нет полного доступа */
  apiKey: string;
  /** локальный API: доступ с этого ПК (localhost) без пароля; выключено — localhost как сеть */
  localApiEnabled: boolean;
  /** белый список IP для веб-доступа; пустой = доступ с любого адреса (из сети всё равно нужен пароль) */
  webWhitelist: string[];
  /** MCP-сервер для ИИ-агентов (POST /api/mcp, только localhost) */
  mcpEnabled: boolean;
  mcpReadOnly: boolean;
  /** адрес сервера DWM (IP или host[:port]) */
  dwmServer: string;
  dwmPort: number;
  /** not_configured | connecting | connected | error: … */
  dwmStatus: string;
  /** проверять обновления автоматически (раз в час) */
  /** фоновый автоанализ места по изменению объёма */
  autoAnalysisEnabled: boolean;
  /** порог изменения объёма (ГБ), запускающий автоанализ */
  autoAnalysisMinChangeGb: number;
  /** максимальная нагрузка фонового анализа, % */
  autoAnalysisMaxLoadPercent: number;
  /** ИИ-подписи папок в анализе места (модель из пака, SmolLM2) */
  llmTagsEnabled: boolean;
  autoUpdateCheck: boolean;
  /** папка локальных обновлений (установщики DiskWarden-Setup-*.exe) */
  updateFolder?: string;
  /* запускать с правами админа (SMART, все диски) */
  runAsAdmin: boolean;
  /** резервные копии базы по расписанию */
  backupAuto: boolean;
  backupFreq: "daily" | "weekly";
  /** день недели для еженедельной копии (0=Пн..6=Вс) */
  backupDay: number;
  /** время копии «ЧЧ:ММ» */
  backupTime: string;
  /** сколько копий хранить */
  backupKeep: number;
  /** сколько дней хранить детальную историю (старше — по дню) */
  historyDays: number;
  /** хранить дневную историю и журнал за прошлый календарный год */
  keepPreviousYear: boolean;
  /** сжимать базу автоматически при достижении размера */
  dbCompactAuto: boolean;
  /** порог автоматического сжатия, МБ */
  dbCompactMb: number;
}

/** Состояние службы DiskWarden (Windows Service Control Manager). */
export interface ServiceStatus {
  installed: boolean;
  running: boolean;
  /** stopped | startPending | stopPending | running | paused | unknown */
  state: string;
  /** auto | manual | disabled | unknown */
  startType: string;
  exitCode: number;
}

export interface MaintenanceDTO {
  dbSizeBytes: number;
  backupDir: string;
  lastBackupAt: number | null;
  backups: { name: string; size: number; at: number }[];
}

export interface EngineStats {
  disks: number;
  localDisks: number;
  networkDisks: number;
  totalBytes: number;
  freeBytes: number;
  activeRules: number;
  logsToday: number;
  engineStartedAt: number;
  nextRunAt: number | null;
  indexedFiles: number;
  /** data.db + wal + shm */
  dbSizeBytes: number;
}

export interface StateDTO {
  version: string;
  /** имя ПК (для шапки веб-версии) */
  hostName?: string;
  disks: DiskDTO[];
  settings: SettingsDTO;
  stats: EngineStats;
}

export type TriggerType = "schedule" | "usage" | "freespace" | "manual";

export interface CleanupRuleDTO {
  id: string;
  name: string;
  diskId: string | null;
  diskName: string | null;
  diskKind: DiskKind | null;
  path: string;
  fileTypes: string;
  olderThanDays: number | null;
  triggerType: TriggerType;
  intervalHours: number | null;
  usagePercent: number | null;
  freeSpaceMb: number | null;
  includeSubfolders: boolean;
  deleteEmptyFolders: boolean;
  enabled: boolean;
  lastRunAt: number | null;
  lastRunResult: string | null;
  nextRunAt: number | null;
  /** files — файлы в папке; junk — системный мусор; duplicates — отчёт о дубликатах */
  kind: RuleKind;
  /** ["*"] — все локальные диски */
  diskIds: string[];
  junkCategories: string[];
  /** архив-правило, выполняемое перед очисткой (legacy) */
  archiveRuleId?: string | null;
  /** встроенная архивация удаляемых файлов */
  archiveEnabled?: boolean;
  archivePath?: string;
  archiveFormat?: string;
  archiveLevel?: number;
  archiveKeep?: number;
  /** дни недели 0=Пн..6=Вс (пусто — каждый день) */
  scheduleDays: number[];
  /** «ЧЧ:ММ» — раз в день в это время; null — интервальный режим */
  scheduleTime: string | null;
}

export type RuleKind = "files" | "junk" | "duplicates";

export interface JunkCategoryDef {
  id: string;
  label: string;
  networkOnly: boolean;
  path: string;
}

export interface ArchiveRuleDTO {
  id: string;
  name: string;
  sourcePath: string;
  targetPath: string;
  fileTypes: string;
  dateSource: "created" | "moved";
  intervalHours: number;
  enabled: boolean;
  lastRunAt: number | null;
  lastRunResult: string | null;
  /** дни недели 0=Пн..6=Вс; пусто — каждый день */
  scheduleDays: number[];
  /** «ЧЧ:ММ» или null — интервальный режим «каждые intervalHours часов» */
  scheduleTime: string | null;
  /** "schedule" — по расписанию; "onconnect" — при подключении устройства */
  triggerType: "schedule" | "onconnect";
  /** disk.id устройства для triggerType="onconnect"; пусто — любое съёмное */
  deviceKey: string;
  /** "move" — переместить; "keep" — оставить оригинал; "delete" — удалить после копирования */
  originalAction: "move" | "keep" | "delete";
  /** "plain" — папка-архив; "zip" — сжатие в один архив */
  archiveMode: "plain" | "zip";
  /** формат архива при сжатии (движок RustyRar) */
  compressFormat: "zip" | "7z" | "tar.gz" | "tar.zst";
  /** имя zip/7z-архива (режим zip); пусто — "archive" */
  archiveName: string;
  /** степень сжатия 1..=9 */
  zipLevel: number;
  /** структура приёмника: подстрока "ymd" (год/месяц/день), "" — плоско */
  structure: string;
  /** "none" | "days" (хранить N дней) | "count" (хранить N последних) */
  retentionMode: "none" | "days" | "count";
  /** значение удержания (дни или количество) */
  retentionValue: number;
  /** тихие часы «ЧЧ:ММ» — не запускать внутри окна; пусто — не задано */
  quietStart: string;
  quietEnd: string;
  /** минимальное свободное место на приёмнике, МБ (0 — не проверять) */
  minFreeMb: number;
  /** версионирование: перезаписанные файлы сохраняются в .dw-versions */
  versioning: boolean;
  /** "count" (хранить N версий файла) | "days" (хранить N дней) */
  versionKeepMode: "count" | "days";
  /** значение хранения версий */
  versionKeepValue: number;
  /** idle | queued | running — живой прогресс выполнения (пишется в БД) */
  runState: "idle" | "queued" | "running";
  /** прогресс 0..100 при running */
  runProgress: number;
  /** режим «Версии»: наблюдаемая папка (пусто — обычное правило архивации) */
  versionSource: string;
  /** триггер версии-режима: "change" (при изменении файлов) | "schedule" */
  versionTrigger: "change" | "schedule";
}

export interface ArchiveVersionEntry {
  /** имя файла версии в .dw-versions ({ts}_{orig}) */
  name: string;
  size: number;
  /** время изменения версии, мс */
  mtime: number;
}

export interface ArchiveVersionsFile {
  /** путь файла относительно приёмника */
  path: string;
  /** текущий размер (null — файла больше нет на месте) */
  size: number | null;
  mtime: number | null;
  /** сохранённые версии, новые сверху */
  versions: ArchiveVersionEntry[];
}

export interface JunkItem {
  path: string;
  size: number;
}

export interface JunkCategoryResult {
  categoryId: string;
  label: string;
  path: string;
  filesFound: number;
  bytes: number;
  samples: string[];
  available: boolean;
  note?: string;
}

export interface DuplicateFile {
  path: string;
  size: number;
  modifiedAt: number;
}

export interface DuplicateGroup {
  id: string;
  hash: string;
  fileName: string;
  files: DuplicateFile[];
  wastedBytes: number;
}

export interface IndexDTO {
  diskId: string;
  diskName: string;
  diskTarget: string;
  diskKind: DiskKind;
  enabled: boolean;
  watchChanges: boolean;
  filesCount: number;
  totalBytes: number;
  dbSizeMb: number;
  lastScanAt: number | null;
  scanDurationSec: number;
  status: string;
}

export interface LogDTO {
  id: string;
  category: string;
  severity: "info" | "success" | "warning" | "error";
  message: string;
  details: string | null;
  createdAt: number;
}

export interface ArchivePreviewDTO {
  ruleName: string;
  sourcePath: string;
  targetPath: string;
  /** "plain" | "zip" */
  archiveMode: "plain" | "zip";
  /** человекочитаемая структура приёмника */
  structureLabel: string;
  files: ArchiveMovedFile[];
}

export interface ArchiveMovedFile {
  name: string;
  size: number;
  fromPath: string;
  toPath: string;
  date: string;
}

export interface ArchiveRunResultDTO {
  movedCount: number;
  movedBytes: number;
  durationMs: number;
  files: ArchiveMovedFile[];
  /** сколько старых архивов удалено удержанием */
  retentionRemoved: number;
  /** сетевой ресурс — правило передано клиенту, результата ещё нет */
  queued?: boolean;
}

// ───────────── Поиск файлов по индексу ─────────────

export interface IndexedFileDTO {
  id: string;
  diskId: string;
  diskName: string;
  diskCode: string;
  name: string;
  path: string;
  ext: string;
  sizeBytes: number;
  modifiedAt: number;
}

export interface IndexSearchDTO {
  query: string;
  total: number;
  truncated: boolean;
  results: IndexedFileDTO[];
}

// ───────────── OCR-индексация и полнотекстовый поиск (SPEC-OCR-INDEX §8.1) ─────────────

/** Источник индексации (GET /api/index/sources). id — строковый, времена — epoch ms. */
export interface IndexSourceDTO {
  id: string;
  kind: "disk" | "folder";
  path: string;
  enabled: boolean;
  auto: boolean;
  status: "idle" | "scanning" | "unavailable";
  error: string | null;
  createdAt: number;
  lastScanAt: number | null;
  files: number;
  pending: number;
  done: number;
  failed: number;
  ocrPending: number;
}

/** Прогресс задачи индексации (GET /api/index/job?id=). */
export interface IndexJobDTO {
  ok: boolean;
  done: boolean;
  phase: "scan" | "extract";
  filesDone: number;
  filesTotal: number;
  currentPath: string | null;
  errors: number;
  summary?: { filesIndexed: number; durationSec: number } | null;
}

/** Глобальное состояние индекса (GET /api/index/status). */
export interface IndexStatusDTO {
  scanning: boolean;
  totals: { files: number; pending: number; done: number; failed: number; ocrPending: number };
}

/** Совпадение полнотекстового поиска; snippet содержит маркеры <mark>…</mark>. */
export interface IndexHitDTO {
  fileId: string;
  name: string;
  path: string;
  ext: string;
  sizeBytes: number;
  modifiedAt: number;
  snippet: string;
  score: number;
  kind: "text";
}

/** Ответ полнотекстового поиска (GET /api/index/full-search). */
export interface IndexFullSearchDTO {
  total: number;
  results: IndexHitDTO[];
}

/** GET /api/index/file-content?id= — текст проиндексированного документа для панели просмотра. */
export interface IndexFileContentDTO {
  fileId: string;
  name: string;
  path: string;
  ext: string;
  sizeBytes: number;
  modifiedAt: number;
  content: string;
  truncated: boolean;
}

/** OCR-пак (GET /api/index/ocr-pack). */
export interface OcrPackDTO {
  installed: boolean;
  version: string | null;
  /** название активной модели из манифеста пака v2 (PACK.json → activeModel) */
  model?: string | null;
  path: string | null;
  missing: string[];
  /** запрошенное устройство инференса: "cpu" | "gpu" */
  device?: string;
  /** устройство, с которым sidecar работает/запустится (gpu без бэкенда → cpu) */
  deviceUsed?: string;
  /** в паке есть GPU-бэкенд llama.cpp (ggml-vulkan/cuda) */
  gpuSupported?: boolean;
  /** режим нагрузки модели: "max" | "medium" | "background" */
  loadMode?: string;
  enabled?: boolean;
}
