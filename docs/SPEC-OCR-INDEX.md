# Спека: OCR-индексация и поиск (DiskWarden 3.x)

Статус: утверждена владельцем 17.12.2026. Приоритет: параллельно с миграцией GUI на CPUI.
Исполнители: агенты (бэкенд + веб-UI). Координатор: главный агент.
Бэкап перед работой: `backup-source.bat` (сделан 2026-12-17, 2.7.3).

## 1. Цель

Полнотекстный поиск по содержимому файлов с OCR: пользователь пишет в поиске что угодно
(даже неточно) — получает данные и файлы, где это встречается, со сниппетами.

Модель OCR: **Xiaomi-OCR-0** (`xiaomi-research/Xiaomi-OCR-0`, Apache-2.0; VLM на базе
Qwen3.5-0.8B). Поставляется **отдельным пакетом-надстройкой** (OCR-пак, ~620 МБ в квантах),
без него индексация работает в текстовом режиме, OCR отключён.

OCR-пак (zip): `llama-server.exe` (llama.cpp, x64), `Xiaomi-OCR-0.Q4_0.gguf` (~501 МБ),
`Xiaomi-OCR-0.mmproj-Q8_0.gguf` (~116 МБ), `PACK.json` `{version, files[], sha256[]}`.

## 2. Источники индексации (`idx_sources`)

| Поле | Тип | Смысл |
|---|---|---|
| id | INTEGER PK | |
| kind | TEXT | `disk` (том целиком) / `folder` (папка, сетевой путь, флешка) |
| path | TEXT | `C:\` / `D:\Docs` / UNC `\\server\share` |
| enabled | INTEGER (тумблер) | индексировать ли источник |
| auto | INTEGER (тумблер) | авто-индексация новых/изменённых файлов |
| created_at | TEXT | |

- Дефолтные исключения (маски, расширяемые в конфиге): `Windows\`, `Program Files*`,
  `$Recycle.Bin`, `System Volume Information`, `%ProgramData%`, `AppData`, `node_modules`,
  `.git`, `target`, `__pycache__`, `*.tmp`, `pagefile*`, `hiberfil*`.
- Один и тот же путь нельзя добавлять дважды (нормализация пути + UNIQUE).
- Скрытые файлы — индексировать (папки из списка исключений — нет).

## 3. Форматы

**Прямое извлечение текста (без OCR, работает всегда):**
- Текстовые: `txt, md, csv, log, json, xml, srt` (детект UTF-8/UTF-16/OEM)
- Office XML: `docx` (word/document.xml), `xlsx` (sharedStrings + листы), `pptx` (слайды) — zip+xml
- PDF **с текстовым слоем** (pdfium, DLL из OCR-пака; без пака — пропуск pdf)

**OCR (только при установленном OCR-паке):**
- PDF без текстового слоя: растеризация страниц ~150 DPI → OCR постранично
- Изображения: `jpg, jpeg, png, bmp, webp, tif, tiff`

**Гард-рейлы:** max размер файла 50 МБ (конфиг), max страниц PDF 50 (конфиг),
неизвестные бинарные форматы — пропуск. Файл > 2 МБ текста — обрезать хвост.

## 4. Инкрементальность (`idx_files`)

| Поле | Смысл |
|---|---|
| id, source_id, path | UNIQUE(source_id, path) |
| name, ext | для листания/фильтров |
| size, mtime | детект изменений |
| state | `pending` → `text_done` / `ocr_queued` → `ocr_done` / `ocr_skipped` (нет пака) / `failed` (+ `error`) |
| updated_at | |

- Изменился `mtime` или `size` → файл снова в очередь (текст заново, OCR заново).
- Удалённый файл → строка удаляется из `idx_files` и FTS.
- Полный перескан источника: при добавлении и по кнопке; в остальных случаях — дельта.

## 5. Авто-индексация

- `notify` (ReadDirectoryChangesW) на каждый источник с `auto=1`; debounce 2 с.
- Сетевые пути: watcher ненадёжен → периодический лёгкий опрос mtime (конфиг, default 15 мин).
- Опрос/скан — всегда фоном, в фоне может стоять пауза в экономном режиме (internal/power).

## 6. OCR-движок

- `llama-server.exe` запускается как sidecar от **клиентского контекста**, порт на
  127.0.0.1 (случайный), ключ не нужен (только localhost). Не более одного экземпляра.
- Старт ленивый (первая OCR-задача), остановка при простое > 5 мин (конфиг).
- Запрос: OpenAI-совместимый `chat/completions`, image в base64, temperature 0,
  фиксированный промпт: «Извлеки весь текст документа как есть, сохраняя структуру.
  Если текста нет — верни пустую строку.» Ответ пишется в FTS как `ocr`-контент.
- Скорость: секунды на страницу CPU — прогресс обязателен, отмена индексации — по кнопке.
- RAM при инференсе ~0.9 ГБ — предупреждение в UI карточки пака.

## 7. Поиск

- SQLite **FTS5, tokenizer=trigram** (`idx_fts(content, file_id UNINDEXED)`) — даёт
  подстрочный и нечёткий поиск, включая опечатки внутри слов.
- Ранжирование: кандидаты из FTS (OR по триграммам) → доранжирование в Rust
  (нормализация ё/е, регистр, коэффициент схожести) + `snippet()` для подсветки.
- Выдача: имя, путь, источник, kind (текст/OCR), сниппет, score.

## 8. API (DTO — только camelCase, `#[serde(rename_all = "camelCase")]`!)

Префикс существующий — `/api/index/...` (роуты регистрируются в `api_routes()` в `routes/mod.rs`).
Старые эндпоинты (`GET /api/index`, `PUT /api/index/{diskId}`, `POST /api/index/{diskId}/scan`,
`GET /api/index/search` — LIKE по именам) НЕ ломать: пометить deprecated и оставить компилироваться,
UI на них больше не ходит. Удаление legacy — в следующей версии.

| Маршрут | Смысл |
|---|---|
| GET /api/index/sources | список источников + счётчики |
| POST /api/index/sources | `{kind, path}` добавить (клиент мапит букву сетевого диска в UNC) |
| PATCH /api/index/sources/{id} | `{enabled?, auto?}` тумблеры |
| DELETE /api/index/sources/{id} | удалить источник **и** его строки индекса |
| POST /api/index/sources/{id}/rescan | полный перескан как job |
| GET /api/index/job?id= | прогресс job'а (образец: `GET /api/cleanup/progress?id=`) |
| POST /api/index/stop | остановить текущий скан/OCR-очередь |
| GET /api/index/status | по источникам: files/pending/done/failed/ocrPending/progress |
| GET /api/index/full-search | `q, limit, offset, sourceId?` — FTS5 + доранжирование, сниппеты |
| GET /api/index/reveal | открыть в проводнике (существует, `explorer_reveal`) |
| GET /api/index/ocr-pack | `{installed, version, path, missing[]}` |
| POST /api/index/ocr-pack/install | `{zipPath}` — распаковать и проверить пак |
| POST /api/index/ocr-pack/remove | убрать пак |

### 8.1 Контракт DTO (фиксирован, не менять без согласования)

```ts
// GET /api/index/sources → IndexSourceDTO[]
{ id, kind: "disk"|"folder", path, enabled, auto,
  status: "idle"|"scanning"|"unavailable", error: string|null,
  createdAt: number, lastScanAt: number|null,
  files: number, pending: number, done: number, failed: number, ocrPending: number }
// POST /api/index/sources            {kind, path} → {ok, id}
// PATCH /api/index/sources/{id}      {enabled?, auto?}
// DELETE /api/index/sources/{id}     → {ok} (удаляет и строки индекса)
// POST /api/index/sources/{id}/rescan → {ok, jobId}
// GET /api/index/job?id= → { ok, done, phase: "scan"|"extract",
//   filesDone, filesTotal, currentPath, errors,
//   summary?: { filesIndexed, durationSec } }
// POST /api/index/stop               → {ok}
// GET /api/index/status → { scanning, totals: {files,pending,done,failed,ocrPending} }
// GET /api/index/full-search?q&limit&offset&sourceId? →
{ total, results: [ { fileId, name, path, ext, sizeBytes, modifiedAt,
                     snippet, score, kind: "text" } ] }
// GET /api/index/ocr-pack → { installed, version: string|null, path: string|null, missing: string[] }
```

id — строковые (db::new_id()), времена — epoch ms (db::now_ms()), `snippet` содержит
маркеры `<mark>…</mark>` вокруг совпадений (фронт рендерит как элементы, не innerHTML).

## 9. Веб-UI (текущий стек, раздел indexing)

- Вкладка «Индексация» = **поиск** (главное): строка, фильтр источника, результаты со
  сниппетами, кнопка «Открыть» (через существующий open-роут).
- Вкладка «Настройки индексации»: тумблеры enabled/auto по источникам, добавить папку
  (dialog выбора пути), прогресс скана, карточка OCR-пака (статус/установить/удалить).
- Правила: i18n все строки, тултипы только InfoHint/TruncateTooltipProvider,
  client-api.ts для всех запросов, стили из токенов, `dw-enter` один на контейнер.

## 10. Кто исполняет: служба

**Решение (по разведке 17.12):** индексатор выполняется в **службе** — как и все текущие
сканы (`/api/index` проксируется клиентом в пайп, службу). Одна пишущая сторона в БД,
никаких новых IPC-схем. Сетевые пути: клиент при добавлении источника конвертирует
букву сетевого диска в UNC (приём `client-disks`); служба читает UNC напрямую; если
чтение не удалось — источник помечается `unavailable` с текстом ошибки (как недоступные
тома в дисках). OCR sidecar `llama-server.exe` запускает служба на 127.0.0.1:<случайный>
— это внешний процесс, падение не роняет службу; `%ProgramData%` службе виден.

## 11. Разведка закрыта (17.12, отчёт агента)

1. Существующая индексация (`ops/index.rs`, `routes/index.rs`, таблицы `DiskIndex` +
   `IndexedFile`) — только имена файлов, полная замена за скан, поиск LIKE-префильтром
   в SQL + ранжирование в Rust. **Legacy**: таблицы не удалять, UI и новые роуты
   переходят на `IdxSource` / `IdxFile` / FTS-таблицу; снос legacy — в следующей версии.
2. **FTS5 уже включён** в bundled rusqlite 0.32 (`SQLITE_ENABLE_FTS5` в build.rs
   libsqlite3-sys) — `CREATE VIRTUAL TABLE ... USING fts5(...)` работает из коробки.
3. Миграции: новые таблицы — `CREATE TABLE IF NOT EXISTS` в обязательном batch `db.rs`;
   новые колонки — только в цикл optional-ALTER. Образец теста — `index_scan_walks_and_replaces`
   (testkit, ENV_LOCK, fake_disk).
4. Прогресса у текущего скана нет (синхронный роут); образец для job'ов — cleanup
   (`GET /api/cleanup/progress?id=`, фронт поллит 400 мс). Сброс зависшего
   `status='scanning'` в `init_core()` уже есть — повторить для новых статусов.
5. Событий бэкенд→фронт нет, весь обмен — polling через `client-api.ts`. OCR-статус — поллинг.
6. `watchChanges` хранится в `DiskIndex`, но не реализован (крейта notify нет) —
   авто-индексация в Ф3 на крейте `notify`.
7. pdfium DLL — из OCR-пака (Ф2), в основной установщик не класть.
8. OneDrive-placeholder: файлы с атрибутом offline не гидрировать — пропускать
   (счётчик `cloudSkipped` в статусе).

## 12. Фазы

- **Ф1** (без пака): sources + инкрементальный скан текстовых/docx/xlsx + FTS + поиск +
  status + веб-UI вкладок. Уже полезно как есть.
- **Ф2**: OCR-пак — установка/проверка, sidecar llama-server, OCR pdf/картинок.
- **Ф3**: авто-индекс watcher, сетевой поллинг, экономный режим, лимиты/конфиг.

## 13. Конвенции и проверки (обязательны)

- Читать `AGENTS.md` до правок. Бэкап сделан 17.12 (2.7.3). Коммиты — только по явной
  просьбе владельца.
- Сборки не запускать (`build-release.bat`) — только проверки:
  `cd src-tauri && cargo check && cargo check --no-default-features && cargo test`,
  `npx tsc --noEmit` (ошибки `dw-monitor\` игнорировать), `node scripts/i18n-check.cjs` → 0.
- Все DTO на фронт — `#[serde(rename_all = "camelCase")]`; все запросы фронта — через
  `client-api.ts`; тултипы — только InfoHint/TruncateTooltipProvider (нативные title
  запрещены); i18n ru/en — все строки через `t()`; языков в манифесте два (ru/en).
- Параллельные треки: агент-бэкенд владеет `src-tauri/**`, агент-фронт владеет `src/**`.
  Не заходить в чужую зону.

## 14. OCR-пак 1.1: собственный установщик и манифест v2 (добавлено 21.12.2026)

### Установщик пака

> **С 2.8.4 устарело:** отдельного установщика OCR-пака больше нет. Доп. софт лежит в `build\pack\` и пакуется сборщиком в `dst\DiskWarden-Pack-<версия>.zip`; установка — из приложения (Настройки → «Пак»: с GitHub, из ZIP или по пути к файлу).

`scripts/build-ocr-pack.ps1` собирает **установщик** `dst/DiskWarden-OCR-Pack-Setup-<версия>.exe`
(NSIS, `installer/DiskWardenOcrPack.nsi` + сгенерированный `installer/ocr-pack-models.nsh`):

- страница выбора модели (радиокнопки); для выбранной модели показываются требования
  и рекомендации — из манифеста (`scripts/ocr-pack-models.json`);
- установка: `llama-server.exe` + файлы выбранной модели → `%ProgramData%\DiskWarden\ocr-pack\`,
  туда же пишется `PACK.json` (манифест v2) — приложение обнаруживает пак сразу,
  статус читается при каждом `GET /api/index/ocr-pack`;
- удаление установщика сносит папку пака целиком.

Источники файлов: `-PackZip dst/ocr-pack.zip` (записи с префиксом `ocr-pack/` тоже ищутся),
`-ModelDir <папка>`, sidecar `-ServerExe` (по умолчанию кэш `dst/ocr-pack/llama-server.exe`;
официальная сборка llama.cpp b13565, CPU x64 — требования «CPU без GPU»).

### Манифест v2 (PACK.json / scripts/ocr-pack-models.json)

```json
{
  "packVersion": "1.1.0",
  "activeModel": "xiaomi-ocr-0",
  "models": [{ "id": "…", "name": "…", "gguf": "….gguf", "mmproj": "….gguf|null",
               "ramGb": 0.9, "requirements": ["…"], "recommendations": ["…"] }],
  "files": ["llama-server.exe", "<gguf>", "<mmproj>"],
  "sha256": ["…", "…", "…"]
}
```

- Ядро (`ops/ocr_pack.rs`) читает `packVersion ?? version` (v1-совместимость) и
  `activeModel`; `missing_files()`/установка работают по списку файлов активной модели,
  а не по константам; `sha256[]` соответствует `files[]` по порядку.
- Установка zip'ом через UI карточки пака сохранена (старый путь не сломан).

### Оценка WeMM-Embedding-Omni (проверено по реальным данным, декабрь 2026)

Точное имя: **`tencent/WeMM-Embedding-Omni-0.9B`** (в заметке «WeMM-Enbebedding-Omni» —
опечатка). Семейство Tencent WeChat Vision Team, Apache-2.0, опубликовано 07.12.2026
(ещё есть -9B, -35B-A3B MoE и WeMM-Embedding-2B). Это **универсальные эмбеддинг-модели**
(текст/изображения/визуальные документы/аудио/видео → общее векторное пространство,
MRL-размерности 64–1024, поиск по косинусной близости, бенчмарки MMEB-v3); стек —
sentence-transformers + PyTorch (CUDA), GGUF-вариант существует
(`WeMM-Embedding-Omni-0.9B-GGUF`).

**Вердикт: в OCR-пак НЕ включена.** Эмбеддинг-кодировщик выдаёт векторы, а не текст —
извлечь текст с картинки она не может (sidecar `llama-server` требует генеративную VLM);
питоновский стек (sentence-transformers/PyTorch) несовместим с llama.cpp-sidecar'ом.
Для OCR остаются генеративные VLM: **Xiaomi-OCR-0** — базовая модель пака (лёгкая,
0,8B, CPU). Перспектива (не в этом паке): более крупные OCR-VLM в отдельных моделях пака.
