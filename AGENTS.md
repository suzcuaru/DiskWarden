# AGENTS.md — DiskWarden

Инструкция для ИИ-агентов (ZCode, Claude Code, Copilot и др.), работающих с этим репозиторием.
Читать до любых изменений. Отвечать пользователю на русском.

## Что это

DiskWarden — менеджер дисков для Windows (и Linux в headless/GUI): мониторинг, SMART, очистка мусора, правила, архивация, поиск.
Стек: ядро на **Rust** (`src-tauri/`, Tauri 2 + встроенный axum-сервер `/api/*`, SQLite через rusqlite), интерфейс на **Next.js** (`src/`, static export в `out/`, Tailwind v4, recharts).
Репозиторий публичный: https://github.com/suzcuaru/DiskWarden (Apache-2.0).

## Два главных батника — использовать их, а не ручные команды

Оба файла лежат в корне репозитория. Формат обязателен: **cp866 + CRLF** (cmd не читает UTF-8 с кириллицей).
Править их только побайтово/построчно (python `read_bytes().decode('cp866')`), не через текстовые якоря с бэкслешами — heredoc их искажает.

### `build-release.bat` — сборка релиза

```bat
build-release.bat            :: полная сборка в dst\
build-release.bat /nosign    :: без подписи
build-release.bat /clean     :: чистая пересборка Rust (удаляет target\release)
```

Что делает по шагам:
1. Читает версию из файла `VERSION` (единственный источник — вручную ничего не менять; `node scripts/sync-version.cjs` синхронизирует `Cargo.toml`, `tauri.conf.json`, `README.md`).
2. Проверяет окружение (cargo, node, `npm install` при отсутствии `node_modules`).
3. Интерфейс: `tsc`, `scripts/i18n-check.cjs`, `npx next build --webpack`.
4. Ядро (2 сборки из одного бина `diskwarden`): GUI-клиент — `npx @tauri-apps/cli@2 build --no-bundle` → стейдж `%TEMP%\dw-release-stage\DiskWarden.exe`; служба без GUI — `cargo build --release --no-default-features` (с PATH на perl `C:\Users\Suzuc\tools\msys64\usr\bin` для SQLCipher/OpenSSL) → стейдж `DiskWardenService.exe`. Один сервисный exe хостит обе службы (`--service` и `--web-service`); GUI-клиент — только оболочка.
5. Единый установщик NSIS: `makensis` (`%LOCALAPPDATA%\tauri\NSIS\makensis.exe`) по `installer\DiskWarden.nsi` (defines `/DDWVER /DDW_OUT /DDW_EXE` — GUI-клиент, `/DDW_SVC_EXE` — сервисный exe, `/DDW_ASSETS /DDW_LICENSE /DDW_README`). Установщик сам определяет редакцию ОС и ставит нужный профиль (Desktop: окно + веб; Server Core: служба + веб без окна/трея/WebView2; Win8/8.1 и Server 2012/2012 R2: только веб). Веб-интерфейс вшит в exe (`ui_assets.rs`, rust-embed) — папка `ui/` установщикам не нужна.
6. Кладёт в `dst/`: `DiskWarden-Setup-<версия>.exe`, папку `DiskWarden-Portable-<версия>\` (`DiskWarden.exe` + `DiskWardenService.exe` + `README.txt`) и `DiskWarden-Pack-<версия>.zip`.
7. Подпись Authenticode: сертификат `CN=SuzucaRU` из хранилища `CurrentUser\My` (signtool ищется по всем версиям Windows SDK). Пароль сертификата **в файле не хранится**.

Когда запускать: после «ок» пользователя на готовые изменения — перед публикацией/релизом. Не запускать без запроса (долго, ~5–10 минут).

**После сборки подпись проверять только так** (не верить строкам лога):
```powershell
Get-AuthenticodeSignature dst\DiskWarden-Setup-<версия>.exe
# и у обоих exe из портативной папки, развёрнутой во %TEMP%
```
Ожидаемый результат: `Status = Valid`, `Subject = CN=SuzucaRU`.

Ловушки:
- Запущенный `DiskWarden.exe` блокирует линковку (`os error 5`); отладочный клиент из `target\debug` держит `WebView2Loader.dll` — тогда cargo падает с `os error 32`. Свои отладочные экземпляры закрывать перед ЛЮБОЙ cargo-командой (`tasklist | grep -i diskwarden`). **Чужой** (повышенный) экземпляр пользователя не трогать — попросить закрыть.
- **Службы и клиент** общаются по пайпу `\\.\pipe\diskwarden-ipc` (`ipc/`), без сетевого порта. Ядро и вся логика — в службе `DiskWardenService` (`DiskWardenService.exe --service`, LocalSystem); веб — отдельная служба `DiskWardenWebService` (`DiskWardenService.exe --web-service`): терминирует HTTPS и проксирует каждый запрос в ядро по IPC (`/api/internal/web-request` → `routes::dispatch_web`), падение веба не роняет ядро. Клиент (`DiskWarden.exe`) и трей — тонкая оболочка, запускаются без прав администратора; прямого доступа к БД и логики в них нет. Управление службами из клиента — только через `svcctl.rs` (права на запуск/остановку выданы группе «Пользователи» установщиком службы). Паники службы пишутся в `%ProgramData%\DiskWarden\panic.log`; при аварийном завершении SCM перезапускает службу. Присутствие клиента служба видит по heartbeat (`presence.rs`) — без него переходит в щадящий режим.
- `tasklist` в батнике только предупреждает, никого не убивает.

### `backup-source.bat` — резервная копия исходного кода

```bat
backup-source.bat            :: backup\DiskWarden-src-<версия>-<дата>-<время>.zip
backup-source.bat /git       :: дополнительно git-архив HEAD (без незакоммиченных правок)
backup-source.bat /keep N    :: хранить N последних архивов (по умолчанию 30)
```

Что попадает: `src/`, `src-tauri/` (без `target/`), `dw-monitor/`, `docs/`, `scripts/`, `public/`, конфиги, иконки, сами батники, этот файл.
Что **не** попадает: `node_modules`, `target`, `out`, `.next`, `dst`, `backup`, логи, `*.pfx`/`*.p12` и любые секреты (~1 МБ итог).
Архивы именуются с версией и временем — не затирают друг друга; старые удаляются ротацией.

Когда запускать: **перед** `build-release.bat`, перед крупным рефакторингом и по явной просьбе пользователя («сделай бэкап»). Это дешёвая (~10 с) страховка — лишней не бывает.

## Правила работы в репозитории

- **Коммиты и пуш — только по явной просьбе пользователя.** Идентичность в git уже настроена (`suzcuaru <suzcuaru@users.noreply.github.com>`) — глобальную `user.name/email` НЕ настраивать и не менять.
- **Публичный репозиторий**: никогда не коммитить `suzucaru.pfx`, ключи, пароли, `dst/`, `target/`, `node_modules/`, `backup/` (всё в `.gitignore` — проверять `git status` перед коммитом).
- **Версия** задаётся в одном файле — `VERSION` в корне репозитория. После правки запускать `node scripts/sync-version.cjs` (обновляет `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `README.md`, `src-tauri/Cargo.lock`; `build.rs` падает при расхождении с Cargo.toml). Код берёт версию через `env!("DW_VERSION")` в `routes/mod.rs`, `build-release.bat` читает `VERSION` напрямую. `package.json` → `version` (1.4.2) — версия **фронтенд-пакета**, не приложения; её не трогать.
- `package.json` → `version` (1.4.2) — версия **фронтенд-пакета**, не приложения; её не трогать.

## Проверка перед отчётом (минимум)

```bat
cd src-tauri && cargo check && cargo check --no-default-features && cd ..
npx tsc --noEmit            :: ошибки из dw-monitor\ — соседний проект, игнорировать; считать только src\
node scripts\i18n-check.cjs :: не переведено: 0
npx next build --webpack
```
После добавления новых Tailwind arbitrary-классов: `rmdir .next` и полная пересборка, иначе CSS закэшируется.

## Отладка без прав администратора

Манифест по умолчанию `requireAdministrator` (для SMART). Для отладочного запуска:
```bat
cd src-tauri
set DW_NO_ADMIN=1 && set DW_PORT=5177 && set DW_HEADLESS=1
cargo run --bin diskwarden -- --headless
```
Интерфейс — http://127.0.0.1:5177/ . Это **реальная база данных пользователя** (`%ProgramData%\DiskWarden\data.db`) — ничего не удалять/не сбрасывать без просьбы. `cargo run` без `--bin` падает: в проекте 4 бинарника.

## Структура кода (после рефакторинга 29.11.2026)

```
src-tauri/src/
  main.rs        вход + init_core + main_gui
  headless.rs    режим без окна
  autostart.rs   автозапуск через планировщик
  tray.rs        трей и окно
  routes/        mod.rs = AppState, gate, router() — ВСЕ маршруты в одном месте
                 auth/ disks/ system/ mon/ cleanup/ archive/ index/ space/ logs/ dto
  ops/           mod.rs = константы, форматтеры, категории; cleanup/ dups/ space/ index/ archive/ pack
src/components/app/
  sections/      по вкладке на каталог: overview, disk/, rules/, settings/, cleanup/, archive, indexing, logs, space-analyzer
  ui-kit.tsx     единая точка импорта примитивов (Panel, PageHeader, Badge, ProgressBar, …)
src/lib/
  client-api.ts  fetchJson / fetchJsonOk — ВСЕ запросы к /api только через них
  i18n.tsx       t(), plural(), lazy()
```

## Частые ловушки (из практики)

- **serde DTO**: любое `#[derive(Serialize)]`, уходящее на фронт, — с `#[serde(rename_all = "camelCase")]`, иначе фронт читает `undefined` (дважды ловили: SpaceScan, DiskJunk).
- **Миграции SQLite**: новые колонки — только в цикл optional-ALTER в `db.rs` (`let _ = conn.execute(...)`). `ALTER` в обязательном `execute_batch` паникует при втором старте.
- **`lazy()` в i18n**: функция-значение на верхнем уровне карты вызывается при чтении. Вложенные объекты — тоже. Плоские карты функций работают.
- **RingProgress** скрывает `center` в режиме `running` — текст в кольцо передавать только в долевом режиме.
- **Браузерная проверка (IAB)**: клики надёжнее через `evaluate(() => document.getElementById(id).click())`; скриншот сразу после переключения вкладки часто отдаёт старый кадр — верить замерам `getBoundingClientRect`, повторный снимок через 2 с.
- **Батники**: `:sign`-подпрограммы объявлять после `exit /b`, иначе выполнение проваливается в них второй раз с пустыми переменными. Круглые скобки в тексте внутри `if (...)` ломают разбор.
- **Tauri CLI** не установлен локально — вызывать `npx @tauri-apps/cli@2 build` (не `npx tauri`: «could not determine executable to run»).
- **Обработчик URI-протокола — только асинхронный.** Запросы `/api/*` и статику принимает `register_asynchronous_uri_scheme_protocol` и отвечает из отдельного потока (`client_shell::handle`). Синхронный хендлер выполняется в главном (STA) потоке WebView2: долгий IPC (скан мусора идёт минутами) или `WebviewWindowBuilder::build()` внутри него намертво вешают клиент — окно «Анализ места» не создаётся, прогресс скана стоит на 0 %, «выход» не работает. Локальные маршруты, создающие окна (`/api/app/space`, `/api/app/open`), тоже обязаны вызываться не из UI-потока.
- **signtool**: в SDK есть `arm\signtool.exe` — на x64 Windows он не запускается. Искать только в `\x64\`-подкаталогах версий SDK (в батнике так и сделано).
- Внутри `.bat` утилиты cmd писать с явным путём: `%SystemRoot%\System32\find.exe` — иначе `find` резолвится в unix-`find` из Git Bash.
- Внутри скобочного блока `else ( … )` команда `call :sub || exit /b 1` **не выходит** из скрипта — батник вернёт 0 при ошибке. Критичные шаги писать линейно: `call :sub` → `if errorlevel 1 goto fail`, а метку `:fail` ставить в конце файла после `exit /b 0` (если поставить посередине — выполнение провалится в неё).
- Подпись по хранилищу: `signtool sign /fd SHA256 /n "SuzucaRU" /tr http://timestamp.digicert.com /td SHA256 <file>` — работает без пароля. Вызывать из `.bat`/`cmd`: из Git Bash аргументы `/fd`, `/n` MSYS превращает в пути, и signtool пишет ложное «No file digest algorithm specified».
- Релизный exe собран с `requireAdministrator` — из обычного shell не запускается (это не дефект). Проверять содержимое сборки по строкам в бинаре (`grep -a -c "маршрут" …exe`) и по маркерам в `out/_next/static`.
- При правке `.bat` через python-heredoc бэкслеши искажаются (`\f` → form-feed перед `find.exe`, `\D` и т.п.). Пути собирать конкатенацией с `chr(92)`, якоря брать ASCII, после правки проверять `"\x0c" not in raw`.
- `npx tsc --noEmit` без `-p` включает `dw-monitor/` (gitignored, в репо отсутствует) — его ошибки не считать.
- **Уровни ОС — `os_support.rs`.** Профили: `DesktopFull` (Windows 10/11, Server 2016+ с оболочкой — служба + веб-служба + окно/трей/WebView2), `ServerCore` (Server 2016+ Core — служба + веб-служба, без окна/трея/WebView2), `LegacyWebOnly` (Windows 8/8.1, Server 2012/2012 R2 — **только веб-режим**: окна нет, WebView2 там не новее 109, а Tailwind v4 требует Chromium 111+), `Unsupported` (Windows 7 и старше — exe не грузится: std импортирует `WaitOnAddress`, `ProcessPrng`, WinRT). Единый установщик (`DiskWarden.nsi`) сам определяет профиль: Desktop (`AtLeastWin10` без Server Core) ставит оба exe и WebView2; Server Core — только `DiskWardenService.exe`; Win8/Server2012 — только веб-режим (плюс упрощённый трей; Win7 блокируется сообщением). VC Runtime доустанавливает макрос `DW_ENSURE_VC_RUNTIME` (common.nsh), WebView2 — макрос `DW_ENSURE_WEBVIEW2` (common.nsh, только Desktop). Доступ из сети без окна — `DiskWardenService.exe --lan on` (от администратора); в трее — меню «Открыть в браузере» / «Выход» (`legacy_tray.rs` / `server_tray.rs`, чистый Win32, без WebView2). Отладить ветку на современной системе: `DW_FORCE_TIER=legacy`. Фон — `docs/WINDOWS-COMPAT.md` (там же разбор PawnIO).
- **Языки:** манифест `src/locales/languages.json` — источник списка языков программы. `build.rs` генерирует `src-tauri/nsis-languages/*.nsh` (gitignored) — генерация осталась от Tauri-шаблона, установщиками больше не используется (не удалять: build.rs падает без манифеста). Установщики (`installer/*.nsi`) сами выбирают язык по `GetUserDefaultUILanguage` (1049 → русский, иначе английский), LangString-и RU/EN внутри скриптов.
- **Сетевые диски:** служба (LocalSystem, сессия 0) не видит `net use` пользователя — клиент перечисляет свои сетевые тома и шлёт их по пайпу на внутренний путь `/api/internal/client-disks` (только IPC, в HTTP-роутере его нет); `disks::set_client_disks()` мержит их в `enumerate()`. Недоступный том не выбрасывается: при ошибке `GetDiskFreeSpaceEx` показывается с нулевыми размерами, `health=unknown` и пометкой «недоступен». `RealDisk` обязан сохранять `Serialize + Deserialize` — без них сломается IPC.
- **Автозапуск:** задачу «DiskWarden Autostart» синхронизирует только GUI-клиент `sync_task()` (настройка из службы по IPC) — служба и веб-служба БД напрямую для этого не читают. В веб-режиме без GUI трей ставит установщик задачей «DiskWardenTray» (`DiskWardenService.exe --tray`). `DW_FORCE_TIER` подавляет синхронизацию, чтобы отладка не трогала задачу пользователя.
- **Импорты exe не должны быть новее Windows 8**, иначе программа перестанет грузиться на Server 2012/2012 R2. После добавления Win32-вызовов или обновления Tauri проверять `dumpbin /imports` (есть в VS Build Tools): Windows-10-only функции должны отсутствовать.
- **IOCTL-коды — только именованные константы из крейта `windows`.** `0x74080` — это `SMART_GET_VERSION` (только версия, без таблицы атрибутов), а не `IOCTL_STORAGE_PREDICT_FAILURE` (`0x2D1100`): с такой «магией» путь ATA молча не работал, всё падало в WMI.
- **Установщики — `installer/`:** единый `DiskWarden.nsi` + `common.nsh` (макросы `DW_ENSURE_VC_RUNTIME`, `DW_ENSURE_WEBVIEW2`, `DW_STOP_OLD_SERVICE`) + `README.txt` (кладётся рядом с exe). Все — UTF-8 **с BOM** (кодировка определяется по BOM на любой версии NSIS 3; без BOM чтение UTF-8 зависит от версии makensis). Кириллица в строках — только как UTF-16 для WinAPI (`wide()`), LangString-и для страниц. Синтаксис проверять makensis'ом с dummy-стейджем (`/DDW_EXE` и `/DDW_SVC_EXE` — файлы-заглушки), не запуская полную сборку. В NSIS нет флага `MB_ICONWARNING` — использовать `MB_ICONEXCLAMATION`/`MB_ICONSTOP`. Установщик мигрирует со старых установок (`DiskWarden`/`DiskWardenServer`/служба `DiskWardenService`): снимает старые службы и ключи, данные `%ProgramData%\DiskWarden` сохраняет.
- Скилы агента лежат в `.opencode/skills/` (gitignored, личные), MCP — в `opencode.jsonc`.
- **Hover-подсказки — только кастомные.** Нативные `title`/`tooltip` в UI не использовать вообще (по просьбе пользователя): пояснения — `InfoHint`, обрезанный текст — `TruncateTooltipProvider`, кнопки панели трея — CSS-подсказка `IconBtn` (tray-view.tsx), ячейки сеток-хитмап — паттерн `data-tip` + fixed-tooltip (heatmap.tsx, MonthHeatmapGrid). `aria-label` оставлять для доступности.
- **Пак компонентов (2.8.4).** Доп. софт лежит в `build\pack\` (PACK.json, OCR-модель gguf, llama-server.exe + DLL, rustyrar.exe — Sujalx77/Rustyrar v0.3.1); сборщик упаковывает его в `dst\DiskWarden-Pack-<версия>.zip` через `tar.exe -a` (**Compress-Archive вешался на ~500 МБ — не использовать**). Отдельного установщика OCR-пака больше нет. В приложении — вкладка «Пак» в настройках: `/api/pack/status`, `/api/pack/install` (с GitHub), `/api/pack/install-zip` (ZIP с диска/путь в вебе). Файлы пака в git не хранятся (gitignored, кроме README).
- **Сборка и dst.** `build-release.bat` перед сборкой чистит `dst\`; в `dst\` — единый `DiskWarden-Setup-<v>.exe`, папка `DiskWarden-Portable-<v>` (`DiskWarden.exe` + `DiskWardenService.exe` + `README.txt`; zip портативки НЕ делается), `DiskWarden-Pack-<v>.zip`. В установщиках нет картинок: не добавлять `MUI_WELCOMEFINISHPAGE_BITMAP`/`MUI_HEADERIMAGE*` в `installer/*.nsi` и `installerIcon`/`headerImage`/`sidebarImage` в `tauri.conf.json`. Обновление из приложения: `update.rs` качает `DiskWarden-Setup-<tag>.exe` (старые имена Desktop/Server — запасной вариант) и запускает `/UPDATE /S` — установщик сам подхватывает маркер `update.flag`.
- **Политика SMART/температуры (2.8.4).** Панель SMART, прогноз ресурса и график температуры показываются только для локальных дисков и внешних USB; сетевые, виртуальные, флешки и устройства этих данных не отдают (если вдруг пришли реальные числа — показать). `hasTemp` — строго `typeof === "number"`. Типы: локальный, внешний USB, флешка, устройство (MTP), сетевой, виртуальный.
- **Очистка из вкладки диска (2.8.4).** JunkModal показывает мусор только выбранного диска; системный/известный мусор — только если `disk.isSystem`. Кнопки «Создать правило» в шапке диска нет; «Анализ места» всегда на всю ширину.
- **Архивация (2.8.4).** Табличный вид по умолчанию + переключатель «Список»; диалог правила — вкладки Основное / Архивация / Структура / Условия / «Версии · бета». «Версии» — отдельный режим (отключает остальные вкладки, задаёт папку и триггер change|schedule; колонки `versionSource`/`versionTrigger`, состояние в `.state.json`, фоновый опрос 60 с). Кнопка «Индекс MD» удалена.
- **Сеть/OCR (2.8.4).** Сетевые тома пользователя клиент шлёт службе по IPC; для доступа к сетевым путям из службы — переключатель EnableLinkedConnections (`/api/net/linked` в «Сеть и доступ»). У OCR-модели три режима нагрузки (Максимальный/Умеренный/Фоновый), панель называется «Распознавание текста» и не показывает путь/версию пака. «Сеть и доступ» и вкладка «Пак» живут в настройках.
- **Анимации появления — короткие и без «волны».** Один compositor-only класс `.dw-enter` (globals.css, ~90мс, opacity+transform, guard prefers-reduced-motion) на контейнере секции в app-shell и на корне окна трея. Вложенные dw-enter (секция + под-вкладка) дают волну — не дублировать. Старые animate-in/fade-in убраны из-за лага первого открытия.

<!-- BEGIN:nextjs-agent-rules -->

## This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` (resolved from this file's directory; in monorepos the `next` package may not be visible from the repo root) before writing any code. Heed deprecation notices.

This block is written and re-added by `next dev` — verify at `node_modules/next/dist/server/lib/generate-agent-files.js`. Removing it from a diff only re-creates the uncommitted change; committing it with your work keeps the tree clean.

<!-- END:nextjs-agent-rules -->
