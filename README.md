# DiskWarden

**DiskWarden** — менеджер дисков для Windows: реальные тома и физические диски, SMART-мониторинг, очистка, поиск дубликатов, индексация файлов. Встроенный веб-сервер даёт доступ к интерфейсу из браузера (в том числе из локальной сети, с паролем), есть REST API для интеграций.

Версия: **2.8.3** (dev; релизные артефакты в `dst/` не публикуются — Setup и Portable собираются `build-release.bat` и подписываются Authenticode).

## Возможности

- **Обзор дисков** — физические диски и тома, модель, температура, занятое/свободное место.
- **SMART** — чтение атрибутов через WMI (`MSStorageDriver_FailurePredictData`) и `IOCTL_STORAGE_PREDICT_FAILURE` для SATA, health-log через `IOCTL_STORAGE_QUERY_PROPERTY` для NVMe; остаток ресурса носителя, аварийные отключения, сравнение с CrystalDiskInfo.
- **Очистка** — категории мусора, поиск дубликатов (опция), выбор дисков, результат в модальном окне с итогами.
- **Индексация** — сканирование файлов с отслеживанием изменений (по умолчанию для локальных дисков), поиск по базе.
- **Трей** — значок в системном трее: ЛКМ — главное окно, ПКМ — собственная панель (диски/правила/задачи), Shift+ПКМ — классическое меню.
- **i18n** — русский (источник) и английский; собственные переводы через `locales/*.json`. Установщик многоязычный: список языков берётся из `src/locales/languages.json`, язык выбирается по системе.
- **Веб-доступ и API** — loopback всегда полный доступ; из LAN — только чтение без пароля или полный доступ с паролем; API v1 (`/api/v1/overview|disks|disks/{id}|logs`) с ключом `X-DiskWarden-Key`.

## Технологии

- **Ядро**: Rust + Tauri 2, встроенный HTTP-сервер axum (`/api/*`), SQLite (rusqlite) в `%ProgramData%\DiskWarden\data.db`.
- **Фронтенд**: Next.js (static export в `out/`), React, Tailwind CSS, Radix UI, ui-kit (`ui-kit.tsx`).
- **Только Windows**: WMI и Win32-ioctl; привилегированные операции выполняет служба `DiskWardenService` (LocalSystem), клиент запускается без UAC (`asInvoker`).

## Сборка и разработка

```bat
:: зависимости фронтенда
npm install

:: сборка фронтенда (static export в out/)
npx next build --webpack

:: сборка приложения (debug)
cd src-tauri && cargo build

:: релиз (Setup + Portable в dst/)
build-release.bat
```

Полезное:

- `DW_PORT` / `DW_HTTP_PORT` — фиксировать порт встроенного сервера (для тестов).
- `DW_NO_ADMIN=1` — манифест asInvoker для отладки без повышения.
- `cargo run --bin smart_probe` — сырой дамп SMART; `dump-smart.py` — через API диска на порту 8811.
- `DW_SMART_DEBUG=1` — лог `[smart]` в stderr.
- Версия задаётся в одном файле — `VERSION` (корень репозитория); `node scripts/sync-version.cjs` разносит её в `Cargo.toml`, `tauri.conf.json`, `README.md` и `Cargo.lock`, код берёт её через `build.rs` (`DW_VERSION`), установщик — напрямую из `VERSION`.

## Документация

- [docs/API.md](docs/API.md) — REST API v1
- [docs/WEB-ACCESS.md](docs/WEB-ACCESS.md) — веб-доступ и режим только чтение
- [docs/LOCALIZATION.md](docs/LOCALIZATION.md) — локализация
- [docs/WINDOWS-COMPAT.md](docs/WINDOWS-COMPAT.md) — поддерживаемые версии Windows, PawnIO
- [docs/AV.md](docs/AV.md) — если антивирус ругается на программу

## Структура

```
src/            — фронтенд (Next.js)
src-tauri/      — ядро Rust (Tauri, SMART, axum, SQLite)
rust/lib/       — порт чистых функций (rust-anything)
scripts/        — утилиты (i18n-check и др.)
docs/           — документация
dst/            — релизные артефакты
out/            — static export фронтенда
```

## Сборка из исходников

Требуется Node.js 22+, Rust (stable, MSVC) и Tauri 2 prerequisites.

```cmd
npm ci
npx next build --webpack          &:: статический экспорт фронтенда в out/
cd src-tauri && cargo build --release && cd ..   &:: ядро (двойной запуск через build-release.bat)
build-release.bat                 &:: Setup + Portable в dst/, подпись Authenticode
```

Проверки: `npx tsc --noEmit -p .`, `node scripts/i18n-check.cjs`. Сборка фронтенда — только через `--webpack` (Turbopack не используется).

## Режимы и платформы

- **Windows x64/x86** — установщик NSIS (Program Files, для всех пользователей) и портативная версия.
- **Linux GUI** — deb/AppImage (Tauri, WebKitGTK).
- **Linux headless** — бинарник без GUI: только axum-сервер с веб-интерфейсом и фоновый движок
  (сборка `cargo build --release --no-default-features`; веб-интерфейс — папка `ui/` рядом с бинарником).

### Поддерживаемые версии Windows

| Система | Окно программы | Работа без окна (веб-интерфейс) |
| --- | --- | --- |
| Windows 10/11 (x64/x86), Windows Server 2016/2019/2022 | да | да |
| Windows 8/8.1, Windows Server 2012/2012 R2 | нет | да |
| Windows 7 / Server 2008 R2 и старше | нет | нет (exe не загрузится) |

На Server Core (без оболочки) — тоже режим без окна. На Windows 8/8.1 и
Server 2012/2012 R2 установщик ставит программу без WebView2 (включая ярлыки,
иконки и трей), а программа работает в локальном веб-режиме: интерфейс
открывается в браузере, значок в трее остаётся. Для доступа из сети —
`DiskWarden.exe --lan on` (от имени администратора). Подробности и разбор
PawnIO — в [docs/WINDOWS-COMPAT.md](docs/WINDOWS-COMPAT.md).

### Работа без GUI (Windows)

Программа умеет работать как сервис без окна — только веб-интерфейс:

- установка: `DiskWarden-Setup-<вер>.exe /S /HEADLESS` — установщик закроет старую версию,
  поставит новую, запустит её без окна и откроет браузер с веб-интерфейсом;
- вручную: `DiskWarden.exe --headless` (ключ), переменная `DW_HEADLESS=1` или маркер-файл
  `%ProgramData%\DiskWarden\headless.flag` (его и пишет установщик);
- `--open` — после старта сервера открыть браузер сам;
- возврат к оконному режиму: удалить `headless.flag` и запустить программу.

## CI/CD

GitHub Actions собирают релизы автоматически: `.github/workflows/release.yml` — по тегу `v*`
(Setup x64/x86 + Portable x64/x86, Linux deb/AppImage + headless-архив, публикация GitHub Release);
`.github/workflows/ci.yml` — проверки на каждый push (tsc/i18n/next build, cargo check Windows,
Linux headless и Linux GUI). Подпись Authenticode остаётся локальной (сертификат не покидает машину).

## Лицензия

Проект распространяется под лицензией **Apache License 2.0** — см. [LICENSE](LICENSE).
