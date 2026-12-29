# Совместимость с версиями Windows и PawnIO

| Система (x64) | Режим установки | Что ставится |
| --- | --- | --- |
| Windows 10/11, Windows Server 2016+ с рабочим столом | Полный | служба ядра `DiskWardenService`, веб-служба `DiskWardenWebService`, окно `DiskWarden.exe` + трей, WebView2 |
| Windows Server 2016+ Server Core | Служба + веб | `DiskWardenService` + `DiskWardenWebService`; окна, трея и WebView2 нет |
| Windows 8/8.1, Windows Server 2012/2012 R2 | Только веб | `DiskWardenService` + `DiskWardenWebService` (на системе с оболочкой — упрощённый трей); окна нет |
| Windows 7, Server 2008/2008 R2 и старше | Не поддерживается | установщик отказывает с сообщением |

Установщик один — `dst\DiskWarden-Setup-<версия>.exe`. Он сам определяет версию и
редакцию ОС (клиентская/серверная, Server Core) и предлагает соответствующий режим:

- **Полный (Desktop):** в `Program Files\DiskWarden` кладутся `DiskWardenService.exe`
  (ядро + веб-служба, без GUI) и `DiskWarden.exe` (тонкий клиент с окном и треем).
  Регистрируются и запускаются две службы Windows:
  - `DiskWardenService` (`DiskWardenService.exe --service`, LocalSystem) — вся
    логика: диски, SMART, правила, архивация, поиск, база;
  - `DiskWardenWebService` (`DiskWardenService.exe --web-service`) — HTTPS-терминатор
    веб-интерфейса; каждый запрос проксируется в ядро по локальному пайпу IPC.
    Падение или перезапуск веб-службы не затрагивает ядро (и наоборот).
  По желанию ставится WebView2 Runtime и ярлык на рабочем столе. Клиент сам
  заводит задачу автозапуска «DiskWarden Autostart».
- **Server Core:** ставится только `DiskWardenService.exe` и обе службы; окно,
  трей, WebView2 и ярлыки не ставятся. Интерфейс открывается в браузере с другого
  компьютера (или локально по `https://127.0.0.1:8477/`).
- **Только веб (Windows 8/8.1, Server 2012/2012 R2):** то же, что Server Core;
  на системе с оболочкой дополнительно создаётся упрощённая иконка трея
  (задача `DiskWardenTray`, `DiskWardenService.exe --tray`).

На странице настроек установщика (для свежей установки) можно сразу задать
доступ к веб-интерфейсу из локальной сети, пароль, порт (по умолчанию `8477`),
MCP, сервер DWM и белый список IP. Настройки пишутся в
`%ProgramData%\DiskWarden\install-settings.ini` и применяются службой при первом
старте (файл затем удаляется).

Миграция: установщик находит старые установки (`DiskWarden`, `DiskWarden Server`,
старый `DiskWardenService`), останавливает и удаляет прежние службы, чистит старые
папки и ключи реестра, сохраняя базу и настройки в `%ProgramData%\DiskWarden`.
Недостающий Visual C++ Runtime (`ucrtbase.dll`) установщик пытается поставить сам,
скачивая официальный пакет VS 2022 с
`https://aka.ms/vs/17/release/vc_redist.<арх>.exe`.

Обновление из приложения (`Обзор → Проверить обновления`) скачивает
`DiskWarden-Setup-<версия>.exe` и запускает его с `/UPDATE /S`; обычное
интерактивное обновление — запуском нового установщика поверх старого.

## Windows 8/8.1 и Windows Server 2012/2012 R2: только веб-режим

На этих системах недоступно окно: движок, мониторинг, правила и DWM-агент
работают в `DiskWardenService`, а интерфейс открывается в современном браузере
на другом компьютере (WebView2/Edge там не новее 109, а интерфейс собран на
Tailwind v4 и требует Chromium 111+).

После установки:

1. Установщик регистрирует и запускает `DiskWardenService` и `DiskWardenWebService`.
2. Если включён доступ из локальной сети, правило брандмауэра Windows открывает
   выбранный порт (по умолчанию `webPort = 8477`).
3. Веб-интерфейс доступен по адресу `https://<IP-сервера>:<webPort>/`; вход —
   по логину и паролю (логин по умолчанию `admin`). Для API используется ключ из настроек.
4. DWM-агент работает в службе: при указанном `dwmServer` он каждые ~10 секунд
   шлёт телеметрию и выполняет команды DWM даже без окна.

Почему не удаётся сделать окно на этих системах:

- **WebView2 там навсегда версии 109.** Edge/WebView2 109 — последние для
  Windows 8/8.1 и Server 2012/2012 R2; обновлений безопасности нет с октября
  2023 года.
- **Интерфейс требует более новый Chromium.** Tailwind v4 использует
  `oklch()`/`color-mix()`, которых в Chromium 109 нет.
- **Официальная загрузка WebView2 109 больше не предлагается.**

## Windows 7 / Server 2008 R2: не поддерживается

Ни приложение, ни службы не запустятся: стандартная библиотека Rust в текущей
сборке импортирует `WaitOnAddress`, `ProcessPrng`, WinRT-функции (Windows 8+).
Установщик отказывает с понятным сообщением до начала установки.

Попытка собрать службу старым Rust 1.77.2 (последняя версия с Windows 7) не
удалась: `Cargo.lock` проекта требует Cargo новее (зависимости на `edition2024`,
например `deranged 0.5.9`). Для полноценной поддержки Windows 7 пришлось бы
сильно понижать версии всех зависимостей и Tauri/WebView2 — это не делается:
система без обновлений безопасности.

Источники: [Microsoft Edge и WebView2 прекращают поддержку Windows 7 и 8/8.1;
для Server 2012/2012 R2 поддержка до октября 2023](https://blogs.windows.com/msedgedev/2022/12/09/microsoft-edge-and-webview2-ending-support-for-windows-7-and-windows-8-8-1/),
[Распространение WebView2 Runtime](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution),
[Tauri 2.12 — отказ от Windows 7](https://v2.tauri.app/blog/tauri-2.12/),
[Rust — новая базовая версия Windows](https://blog.rust-lang.org/2024/02/26/Windows-7/).

Проверено на реальной Windows 10 x64: сборка, тихая установка/обновление,
подпись Authenticode (`CN=SuzucaRU`). На реальных Windows 8/8.1 и Server
2012/2012 R2 проверка не проводилась (нет стенда); проверены таблицы импорта
exe (`objdump -p`: минимум Windows 8) и компиляция единого установщика.

## Отладка службы и веб-режима на современной системе

```
set DW_NO_ADMIN=1
set DW_PORT=5177
set DW_HEADLESS=1
src-tauri\target\release\diskwarden.exe --headless
```

Интерфейс — https://127.0.0.1:5177/ . В реальной установке ядро запускается
через `--service`, веб-служба — через `--web-service` (обе из
`DiskWardenService.exe`); для отладки без SCM: `--service --console` и
`--web-service --console` (или `--web`). `--headless` (без Tauri) остаётся для
Linux/Docker и отладки.

## PawnIO

[PawnIO](https://github.com/namazso/PawnIO) рассматривался как замена прямым
Win32-вызовам для доступа к железу. **Для DiskWarden он не подходит:**

- Минимальная ОС драйвера по его INF — **Windows 10 1809 / Server 2019**
  (`10.0...17763`); в каталоге подписи — Windows 10 RS5, Server 2019 и Server
  2025. То есть проблему старых ОС он не решает.
- Официальные модули ([PawnIO.Modules](https://github.com/namazso/PawnIO.Modules)) —
  MSR, SMBus, LPC/EC, SMU, вентиляторы и т.п. **Модуля для дисков, ATA/SMART или
  NVMe нет**, поэтому SMART-данные через него не получить.
- Это ещё один kernel-драйвер к установке (от имени администратора), со своей
  поверхностью атаки и лицензией (GPL-2.0+ с особым исключением для программ,
  общающихся только через DeviceIoControl).

SMART в DiskWarden читается напрямую, без сторонних драйверов:
`IOCTL_STORAGE_PREDICT_FAILURE` (ATA), `IOCTL_STORAGE_QUERY_PROPERTY` (NVMe) и
WMI `MSStorageDriver_FailurePredictData`.
