// Автозапуск КЛИЕНТА с Windows (задача планировщика).
//
// Задача «DiskWarden Autostart»: триггер «вход любого пользователя», группа
// «Пользователи» по SID (S-1-5-32-545 — не зависит от языка системы).
// Ключ --autostart: клиент открывается сразу в трее, не показывая окно.
// Лимит времени снят (PT0S): дефолтные 72 часа планировщика убили бы
// долгоживущий процесс.
//
// RunLevel = LeastPrivilege: клиенту права администратора больше не нужны
// (привилегированные операции выполняет служба). Повышенный клиент не видел
// сетевые диски, подключённые в обычной сессии, — с LeastPrivilege они видны.
//
// Служба не нуждается в этой задаче: её автозапуск — SERVICE_AUTO_START.

#[cfg(feature = "gui")]
use crate::tray::rebuild_tray;
#[cfg(feature = "gui")]
use crate::ipc;

const AUTOSTART_TASK: &str = "DiskWarden Autostart";

#[cfg(windows)]
fn schtasks(args: &[&str]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("schtasks")
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("не удалось запустить schtasks: {e}"))?;
    // вывод schtasks — в кодовой странице консоли; для журнала достаточно факта
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(text)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Записать ошибку автозапуска в журнал службы (если она отвечает) и в stderr.
#[cfg(windows)]
fn report_autostart(ok: bool, detail: &str) {
    if !ok {
        eprintln!("[autostart] {detail}");
        // в headless-сборке клиентского ipc нет — только stderr
        #[cfg(feature = "gui")]
        let _ = ipc::api_call(
            "POST",
            "/api/logs",
            Some(serde_json::json!({ "category": "system", "severity": "warning", "message": format!("Автозапуск: {detail}") })),
        );
    }
}

#[cfg(windows)]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// XML задачи. UTF-16LE с BOM (schtasks /XML требует заявленную кодировку).
#[cfg(windows)]
fn autostart_task_xml(exe: &str, args: &str) -> Vec<u8> {
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger/>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <GroupId>S-1-5-32-545</GroupId>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>{args}</Arguments>
    </Exec>
  </Actions>
</Task>"#,
        exe = xml_escape(exe),
        args = xml_escape(args)
    );
    let mut bytes: Vec<u8> = vec![0xFF, 0xFE]; // BOM UTF-16LE
    bytes.extend(body.encode_utf16().flat_map(|u| u.to_le_bytes()));
    bytes
}

#[cfg(windows)]
fn autostart_args() -> &'static str {
    "--autostart"
}

/// Создать или удалить задачу автозапуска клиента.
#[cfg(windows)]
pub fn autostart_apply(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    if on {
        let xml = autostart_task_xml(&exe, autostart_args());
        let tmp = std::env::temp_dir().join("diskwarden-autostart.xml");
        let res = std::fs::write(&tmp, &xml)
            .map_err(|e| format!("не удалось записать {tmp:?}: {e}"))
            .and_then(|_| {
                let tmp_s = tmp.display().to_string();
                let r = schtasks(&["/Create", "/TN", AUTOSTART_TASK, "/XML", &tmp_s, "/F"]);
                let _ = std::fs::remove_file(&tmp);
                r
            });
        match res {
            Ok(_) => {}
            Err(e) => report_autostart(false, &format!("не создана задача «{AUTOSTART_TASK}»: {e}")),
        }
    } else {
        if let Err(e) = schtasks(&["/Delete", "/TN", AUTOSTART_TASK, "/F"]) {
            // «задача не найдена» при выключенном автозапуске — не ошибка
            if !e.contains("ERROR") && !e.is_empty() {
                report_autostart(false, &format!("не удалена задача «{AUTOSTART_TASK}»: {e}"));
            }
        }
    }
}

#[cfg(not(windows))]
pub fn autostart_apply(_on: bool) {}

/// Существует ли задача и ведёт ли она на текущий exe с ключом --autostart?
/// Устаревшая задача (другой путь после обновления/переноса, старые аргументы
/// или RunLevel) — главная причина «при входе окно открывается развёрнутым».
#[cfg(windows)]
fn task_is_current(exe: &str) -> bool {
    match schtasks(&["/Query", "/TN", AUTOSTART_TASK, "/XML"]) {
        Ok(xml) => xml.contains(&xml_escape(exe)) && xml.contains("--autostart") && xml.contains("LeastPrivilege"),
        Err(_) => false,
    }
}

/// Привести задачу в соответствие с настройкой. Вызывается при старте клиента.
/// Пересоздаёт задачу только если она устарела — без «переписывания при каждом
/// запуске» (такое поведение антивирусы считают подозрительным).
#[cfg(windows)]
fn sync_task_impl(want: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    let exists = schtasks(&["/Query", "/TN", AUTOSTART_TASK]).is_ok();
    if want {
        if !task_is_current(&exe) {
            autostart_apply(true);
        }
    } else if exists {
        autostart_apply(false);
    }
}

/// Привести задачу к настройке службы (GUI-клиент).
#[cfg(all(windows, feature = "gui"))]
pub fn sync_task() {
    if let Some(s) = ipc::settings() {
        sync_task_impl(s.autostart);
    }
}

/// Привести задачу к настройке из локальной БД — режим без окна (Server 2012/2012 R2,
/// `/HEADLESS`, сборка без GUI): своей службы там нет, IPC недоступен.
#[cfg(windows)]
pub fn sync_task_from_db() {
    // отладочная принудительная ветка (DW_FORCE_TIER) не трогает задачу пользователя
    if std::env::var("DW_FORCE_TIER").is_ok() {
        return;
    }
    let conn = crate::db::open();
    let want = crate::db::get_settings(&conn).autostart;
    drop(conn);
    sync_task_impl(want);
}

#[cfg(all(windows, feature = "gui"))]
pub(crate) fn toggle_autostart(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let want = ipc::settings().map(|s| !s.autostart);
        if let Some(want) = want {
            // настройку пишет служба (она же вызовет autostart_apply в СВОЕЙ сессии —
            // но служба работает от LocalSystem и не знает путей клиента, поэтому
            // задачу создаёт клиент, а настройку лишь сохраняет через службу)
            let _ = ipc::api_call("PUT", "/api/settings", Some(serde_json::json!({ "autostart": want, "autostartFromClient": true })));
            autostart_apply(want);
        }
        rebuild_tray(&app);
    });
}
