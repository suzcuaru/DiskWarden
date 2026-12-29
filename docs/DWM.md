# DWM: удалённое управление через службу

DiskWarden общается с сервером **DWM** (DiskWarden Monitor / центр управления)
**только через службу** `DiskWardenService` (или процесс `--headless`). Окно
приложения не содержит сетевого клиента DWM и не хранит сопряжение: в настройках
приложения указывается лишь адрес сервера DWM. Даже если окно закрыто, служба
продолжает отправлять телеметрию и выполнять команды DWM.

Раньше приложение само опрашивало мониторы (`/api/monitors`, `monauth.rs`); эта
схема осталась в коде только для обратной совместимости локального API и в
новом подключении не используется.

## Настройки

| Ключ в БД (`settings`) | Назначение | По умолчанию |
| --- | --- | --- |
| `dwmServer` | адрес сервера DWM: `IP`, `host`, `host:port` или `http://host:port/` | пусто |
| `dwmPort` | порт DWM, если не указан в `dwmServer` | `8477` |
| `dwmStatus` | состояние связи (пишется службой) | `not_configured` |
| `dwmAgentId` | постоянный UUID этого агента (создаётся службой) | — |

`dwmStatus`:

- `not_configured` — `dwmServer` пуст;
- `connecting` — адрес задан, идёт первое подключение;
- `connected` — последний цикл обмена успешен;
- `error: ...` — последняя ошибка (кратко, без секретов).

Настройки меняются в окне: **Настройки → Сервер DWM** (`#setting-dwm-server`,
статус — `[data-testid=dwm-status]`). В подвале окна (`#footer-dwm`) выводится
индикатор связи, если адрес задан. Отдельного «сопряжения» в приложении нет.

## Протокол (исходящие запросы)

Транспорт — простой HTTP/1.1 поверх `std::net::TcpStream` (без внешних
HTTP-крейтов), таймаут ввода-вывода 6 секунд, `Connection: close`. Поддерживается
`Transfer-Encoding: chunked` в ответах. Цикл — раз в 10 секунд (`TICK`).

1. Служба собирает телеметрию через собственный локальный API
   (`routes::dispatch_api`):
   - `GET /api/v1/overview`
   - `GET /api/v1/disks`
   - `GET /api/v1/logs?limit=100`
2. Отправляет на DWM:

```http
POST http://<dwmServer>/api/agent/telemetry
Content-Type: application/json

{
  "agentId": "<uuid>",
  "host": "<COMPUTERNAME>",
  "version": "2.7.3",
  "receivedAt": 1790000000000,
  "overview": { ... },
  "disks": { ... },
  "logs": { ... }
}
```

3. DWM может вернуть команды (объект с полем `commands` или просто массив):

```json
{
  "commands": [
    { "id": "1", "method": "POST", "path": "/api/v1/rules/run", "body": { } }
  ]
}
```

Разрешены только методы `GET`, `POST`, `PUT`, `DELETE`, `PATCH` и только пути,
начинающиеся с `/api/`. Команда выполняется службой через тот же
`routes::dispatch_api` (с полными правами локального вызова).
4. Результаты отправляются обратно:

```http
POST http://<dwmServer>/api/agent/results
Content-Type: application/json

{
  "agentId": "<uuid>",
  "results": [
    { "id": "1", "status": 200, "body": { ... } }
  ]
}
```

Невалидная команда возвращает `{"id": ..., "status": 400, "body": {"error": "недопустимая команда"}}`.

## Установка службы и первичные настройки

Единый установщик (`installer/DiskWarden.nsi`) на странице «Параметры службы»
спрашивает:

- доступ к веб-интерфейсу из локальной сети (`lanAccess`);
- порт веб-службы (`webPort`, по умолчанию `8477`);
- пароль веб-интерфейса (`webPassword`, хранится только как хэш);
- включить API для DWM (`apiEnabled`);
- включить MCP-сервер (`mcpEnabled`);
- сервер DWM (`dwmServer`);
- белый список IP (`webWhitelist`).

Параметры при свежей установке пишутся в
`%ProgramData%\DiskWarden\install-settings.ini` (`ключ=значение`, по строке,
`#`/`;` — комментарии; при обновлении файл не создаётся — настройки пользователя
сохраняются). При первом старте службы `dwm::apply_install_settings` применяет их
к БД, при необходимости сразу создаёт правило брандмауэра
(`webaccess::set_firewall_rule`) и **удаляет** ini-файл. Пароль преобразуется в
`webPasswordHash` функцией `webaccess::hash_password`.

Установщик ставит две службы: ядро `DiskWardenService` (`--service`) и веб
`DiskWardenWebService` (`--web-service`) — обе из `DiskWardenService.exe`
(сборка без GUI). На Windows 8/8.1 и Server 2012/2012 R2 окно не ставится, режим
только веб-интерфейс (см. `WINDOWS-COMPAT.md`). На Server Core — службы без окна,
трея и WebView2.

## Проверка

- `cargo check` и `cargo check --no-default-features` проходят.
- Для ручной проверки поднимите мок-сервер, принимающий `/api/agent/telemetry` и
  `/api/agent/results`, задайте его адрес в настройках и убедитесь, что в течение
  ~10 секунд приходит первый POST, а `dwmStatus` становится `connected`.
