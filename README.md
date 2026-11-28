# DiskWarden

**DiskWarden** — менеджер дисков для Windows: реальные тома и физические диски, SMART-мониторинг, очистка, поиск дубликатов, индексация файлов. Встроенный веб-сервер даёт доступ к интерфейсу из браузера (в том числе из локальной сети, с паролем), есть REST API для интеграций.

Версия: **2.6.0** (dev; релизные артефакты в `dst/` не публикуются — Setup и Portable собираются `build-release.bat` и подписываются Authenticode).

## Возможности

- **Обзор дисков** — физические диски и тома, модель, температура, занятое/свободное место.
- **SMART** — чтение атрибутов через WMI (`MSStorageDriver_FailurePredictData`) и `IOCTL_STORAGE_PREDICT_FAILURE` для SATA, health-log через `IOCTL_STORAGE_QUERY_PROPERTY` для NVMe; остаток ресурса носителя, аварийные отключения, сравнение с CrystalDiskInfo.
- **Очистка** — категории мусора, поиск дубликатов (опция), выбор дисков, результат в модальном окне с итогами.
- **Индексация** — сканирование файлов с отслеживанием изменений (по умолчанию для локальных дисков), поиск по базе.
- **Трей** — значок в системном трее: ЛКМ — главное окно, ПКМ — собственная панель (диски/правила/задачи), Shift+ПКМ — классическое меню.
- **i18n** — русский (источник) и английский; собственные переводы через `locales/*.json`.
- **Веб-доступ и API** — loopback всегда полный доступ; из LAN — только чтение без пароля или полный доступ с паролем; API v1 (`/api/v1/overview|disks|disks/{id}|logs`) с ключом `X-DiskWarden-Key`.

## Технологии

- **Ядро**: Rust + Tauri 2, встроенный HTTP-сервер axum (`/api/*`), SQLite (rusqlite) в `%ProgramData%\DiskWarden\data.db`.
- **Фронтенд**: Next.js (static export в `out/`), React, Tailwind CSS, Radix UI, ui-kit (`ui-kit.tsx`).
- **Только Windows**: WMI и Win32-ioctl, требуется права администратора (манифест `requireAdministrator`).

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
- Версия обновляется в 6 местах: `Cargo.toml`, `tauri.conf.json`, `build-release.bat` (`set VERSION`, cp866), `app-shell.tsx`, `tray-menu.tsx`, `routes.rs`.

## Документация

- [docs/API.md](docs/API.md) — REST API v1
- [docs/WEB-ACCESS.md](docs/WEB-ACCESS.md) — веб-доступ и режим только чтение
- [docs/LOCALIZATION.md](docs/LOCALIZATION.md) — локализация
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

## Лицензия

Проект распространяется под лицензией **Apache License 2.0** — см. [LICENSE](LICENSE).
