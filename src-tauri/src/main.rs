// DiskWarden — Rust-ядро (Tauri): окно, трей, движок, встроенный axum-сервер.
//
//  - окно открывается СРАЗУ после загрузки интерфейса (startMinimized по желанию);
//  - пер-мониторный DPI-скейлинг (Tauri/WebView2) — корректный масштаб на любых экранах;
//  - ЛКМ по значку трея показывает окно, ПКМ — меню (состав из «Настроек»);
//  - закрытие окна сворачивает в трей, приложение продолжает работать;
//  - автозапуск с Windows синхронизируется с настройкой autostart.
//
// РЕЖИМ БЕЗ ИНТЕРФЕЙСА (headless): `--headless`, env DW_HEADLESS=1, маркер-файл
// headless.flag из установщика (вариант «без GUI») или сборка без фичи «gui» —
// тогда работают только axum-сервер с веб-интерфейсом и фоновый движок.
#![windows_subsystem = "windows"]

mod activity;
mod db;
mod disks;
mod dto;
mod engine;
mod monauth;
#[cfg(feature = "gui")]
mod notify;
mod ops;
mod routes;
mod service;
mod update;
#[cfg(windows)]
#[path = "service/smart_core.rs"]
mod smart_core;
mod smart;
mod webaccess;
#[cfg(all(windows, feature = "gui"))]
mod tray_panel;

#[cfg(feature = "gui")]
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
#[cfg(feature = "gui")]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
#[cfg(feature = "gui")]
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use rusqlite::Connection;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

static EXITING: AtomicBool = AtomicBool::new(false);

/// Период опроса SMART/температур (окно кэша счётчиков) — Windows-only.
pub fn set_poll_ttl(sec: u64) {
    #[cfg(windows)]
    smart_core::set_ttl(sec);
    #[cfg(not(windows))]
    let _ = sec;
}

// ─────────────── headless: обнаружение и запуск без интерфейса ───────────────

/// Headless запрошен? Ключ `--headless`, переменная DW_HEADLESS=1 или
/// маркер-файл headless.flag (его пишет установщик в варианте «без GUI»).
fn headless_requested() -> bool {
    if std::env::args().any(|a| a == "--headless") {
        return true;
    }
    if std::env::var("DW_HEADLESS").map(|v| v == "1").unwrap_or(false) {
        return true;
    }
    if let Some(dir) = db::data_dir() {
        if dir.join("headless.flag").exists() {
            return true;
        }
    }
    false
}

/// Открыть в браузере по умолчанию (после старта headless-сервера).
fn open_in_browser(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Папка интерфейса для headless-запуска (без AppHandle): dev-режим ../out,
/// портативная — ui рядом с exe, установленная — ресурсы установщика ui/.
fn headless_ui_dir() -> std::path::PathBuf {
    if cfg!(debug_assertions) {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../out");
        if p.is_dir() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let ui = dir.join("ui");
            if ui.is_dir() {
                return ui;
            }
        }
    }
    std::path::PathBuf::from("ui")
}

/// Общая инициализация ядра для обоих режимов: настройки-интервалы,
/// сброс зависшей индексации, фоновый движок. Возвращает соединение... — нет,
/// соединение закрываем: движок и сервер открывают свои.
fn init_core() {
    let conn = db::open();
    if db::get_setting(&conn, "engineStartedAt").is_none() {
        db::set_setting(&conn, "engineStartedAt", &db::now_ms().to_string());
        db::log_event(&conn, "system", "info", "DiskWarden 2.0 (Rust) запущен — диски определяются с системы", None);
    }
    // периоды опроса метрик из настроек — до запуска фоновых потоков
    let s0 = db::get_settings(&conn);
    activity::set_interval(s0.pollActivitySec as u64);
    set_poll_ttl(s0.pollTempSec as u64);
    disks::set_detect_removable(s0.detectRemovable);
    // сброс зависшего статуса индексации (если приложение завершилось во время скана)
    let _ = conn.execute("UPDATE DiskIndex SET status='idle' WHERE status='scanning'", []);
    drop(conn);
}

fn main_headless() {
    init_core();
    db::log_event(&db::open(), "system", "info", "Запущен режим без интерфейса — работа через веб", None);
    // фоновый движок: замеры, правила, retention
    let db_arc = Arc::new(db::Db(std::sync::Mutex::new(db::open())));
    engine::spawn(db_arc);
    // сэмплер скорости чтения/записи (на Linux — заглушки)
    activity::spawn();

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let rt_handle = rt.handle().clone();
    let open_browser = std::env::args().any(|a| a == "--open");
    rt_handle.spawn(async move {
        let state = Arc::new(routes::AppState {
            db: db::Db(std::sync::Mutex::new(db::open())),
            ui_dir: headless_ui_dir(),
            started_at: db::now_ms(),
            app: None,
            sessions: Default::default(),
            pending: Default::default(),
            nonces: Default::default(),
            port: Default::default(),
        });
        match routes::serve(state).await {
            Ok(port) => {
                let url = format!("http://127.0.0.1:{port}/");
                db::log_event(&db::open(), "system", "info", &format!("Веб-интерфейс доступен на {url}"), None);
                println!("DiskWarden headless: {url}");
                if open_browser {
                    open_in_browser(&url);
                }
            }
            Err(e) => eprintln!("server error: {e}"),
        }
        std::future::pending::<()>().await;
    });
    // сервер живёт в фоновых задачах рантайма — просто не даём main завершиться
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

fn main() {
    // без фичи «gui» — всегда headless; с фичей — по запросу (ключ/env/маркер)
    if cfg!(feature = "gui") && !headless_requested() {
        #[cfg(feature = "gui")]
        main_gui();
    } else {
        main_headless();
    }
}

// ─────────────── GUI-режим (окно + трей) — только с фичей «gui» ───────────────

#[cfg(feature = "gui")]
struct TrayRefs {
    m_open: MenuItem<tauri::Wry>,
    m_quick: MenuItem<tauri::Wry>,
    m_pause: MenuItem<tauri::Wry>,
    m_logs: MenuItem<tauri::Wry>,
    m_settings: MenuItem<tauri::Wry>,
    m_exit: MenuItem<tauri::Wry>,
    m_autostart: CheckMenuItem<tauri::Wry>,
}

#[cfg(feature = "gui")]
fn show_window(app: &tauri::AppHandle, section: Option<&str>) {
    show_window_for(app, section, None);
}

/// Показать главное окно и открыть в нём вкладку; при `disk_code` — карточку диска.
#[cfg(feature = "gui")]
fn show_window_for(app: &tauri::AppHandle, section: Option<&str>, disk_code: Option<&str>) {
    // панель трея — Windows-механика
    #[cfg(windows)]
    tray_panel::hide_panel(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        // навигация — через мост window.__dwOpen в app-shell: он открывает вкладку
        // (и карточку диска по коду) независимо от того, что сейчас отрисовано.
        // Старый способ — клики по DOM (nav-*, disk-card-*) — терялся, если вкладка
        // ещё не отрисована или была открыта вкладка другого диска.
        let sanitize = |v: &str| -> String {
            v.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect()
        };
        let args = match (section, disk_code) {
            (Some(s), Some(c)) => format!("'{}','{}'", sanitize(s), sanitize(c)),
            (Some(s), None) => format!("'{}'", sanitize(s)),
            (None, Some(c)) => format!("'overview','{}'", sanitize(c)),
            (None, None) => return,
        };
        // ретрай до 5 с: окно могло показаться раньше, чем загрузилась страница
        let js = format!(
            "(function(){{var n=0,t=setInterval(function(){{if(window.__dwOpen){{window.__dwOpen({args});clearInterval(t);}}if(++n>50)clearInterval(t);}},100);}})();"
        );
        let _ = w.eval(&js);
    }
}

#[cfg(feature = "gui")]
fn ui_dir(app: &tauri::AppHandle) -> std::path::PathBuf {
    // dev-режим: сборка фронта рядом
    if cfg!(debug_assertions) {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../out");
        if p.is_dir() {
            return p;
        }
    }
    // портативная версия: папка ui рядом с exe
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let ui = dir.join("ui");
            if ui.is_dir() {
                return ui;
            }
        }
    }
    app.path()
        .resource_dir()
        .map(|d| d.join("ui"))
        .unwrap_or_else(|_| std::path::PathBuf::from("ui"))
}

#[cfg(feature = "gui")]
fn toggle_pause(app: &tauri::AppHandle) {
    let conn = db::open();
    let cur = db::get_settings(&conn).rulesPaused;
    db::set_setting(&conn, "rulesPaused", &(!cur).to_string());
    db::log_event(
        &conn,
        "system",
        "info",
        if cur { "Правила очистки возобновлены" } else { "Правила очистки поставлены на паузу" },
        None,
    );
    let _ = app.emit("dw-settings-changed", ());
    rebuild_tray(app);
}

#[cfg(feature = "gui")]
fn run_quick_clean(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let conn = db::open();
        let disks = disks::enumerate();
        let sys = disks.iter().find(|d| d.is_system).cloned();
        ops::quick_cleanup(&conn, sys.as_ref());
        let _ = app.emit("dw-state-changed", ());
        rebuild_tray(&app);
    });
}

// ───────────────────────── автозапуск с Windows ─────────────────────────
// Через планировщик задач: задача с триггером «вход ЛЮБОГО пользователя» и
// группой «Пользователи» (по SID S-1-5-32-545 — не зависит от языка системы)
// стартует программу в сессии вошедшего пользователя с наивысшими правами —
// без запроса UAC при каждом входе. Через XML, потому что CLI schtasks /SC
// ONLOGON без /RU регистрирует триггер только на вход текущего пользователя.
// Задача запускает программу с ключом --autostart — она открывается сразу
// в трее, не показывая окно. Лимит времени выполнения снят (PT0S): дефолтные
// 72 часа планировщика убили бы долгоживущий процесс.
const AUTOSTART_TASK: &str = "DiskWarden Autostart";

#[cfg(windows)]
fn schtasks(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks")
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn autostart_registered() -> bool {
    schtasks(&["/Query", "/TN", AUTOSTART_TASK])
}

#[cfg(windows)]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Задача «стартовать при входе любого пользователя». XML пишется во временный
/// файл в UTF-16LE с BOM (schtasks /XML требует заявленную кодировку).
/// Аргументы запуска зависят от режима: --autostart, а в варианте без GUI
/// ещё и --headless (маркер-файл читается и без аргумента, но ключ надёжнее).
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
      <RunLevel>HighestAvailable</RunLevel>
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

/// Аргументы задачи автозапуска: headless-вариант стартует без окна.
#[cfg(windows)]
fn autostart_args() -> &'static str {
    if headless_requested() {
        "--autostart --headless"
    } else {
        "--autostart"
    }
}

#[cfg(windows)]
pub fn autostart_apply(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    if on {
        // основной путь: XML-задача «на вход любого пользователя»
        let xml = autostart_task_xml(&exe, autostart_args());
        let ok = (|| -> bool {
            let tmp = std::env::temp_dir().join("diskwarden-autostart.xml");
            if std::fs::write(&tmp, &xml).is_err() {
                return false;
            }
            let tmp_s = tmp.display().to_string();
            let ok = schtasks(&["/Create", "/TN", AUTOSTART_TASK, "/XML", &tmp_s, "/F"]);
            let _ = std::fs::remove_file(&tmp);
            ok
        })();
        if !ok {
            // запасной путь: CLI-задача на вход текущего пользователя (старое поведение)
            schtasks(&[
                "/Create", "/TN", AUTOSTART_TASK, "/SC", "ONLOGON", "/RL", "HIGHEST", "/F",
                &format!("/TR \"{exe}\" {}", autostart_args()),
            ]);
        }
    } else {
        schtasks(&["/Delete", "/TN", AUTOSTART_TASK, "/F"]);
    }
}

#[cfg(not(windows))]
fn autostart_registered() -> bool {
    false
}

#[cfg(not(windows))]
pub fn autostart_apply(_on: bool) {}

#[cfg(feature = "gui")]
fn toggle_autostart(app: &tauri::AppHandle) {
    let conn = db::open();
    let want = !db::get_settings(&conn).autostart;
    db::set_setting(&conn, "autostart", &want.to_string());
    drop(conn);
    autostart_apply(want);
    rebuild_tray(app);
}

#[cfg(feature = "gui")]
fn fmt_gb(b: i64) -> String {
    // адаптивные единицы (см. ops::fmt_gb): «свободно 0.0 ГБ» вводило в заблуждение
    let v = b as f64;
    let (gb, mb, kb) = (1024.0 * 1024.0 * 1024.0, 1024.0 * 1024.0, 1024.0);
    if v >= gb * 1024.0 {
        format!("{:.1} ТБ", v / (gb * 1024.0))
    } else if v >= gb {
        format!("{:.1} ГБ", v / gb)
    } else if v >= mb {
        format!("{:.1} МБ", v / mb)
    } else if v >= kb {
        format!("{:.1} КБ", v / kb)
    } else {
        format!("{b} Б")
    }
}

#[cfg(feature = "gui")]
fn pct_of(d: &dto::RealDisk) -> f64 {
    if d.total_bytes <= 0 {
        0.0
    } else {
        (d.total_bytes - d.free_bytes) as f64 * 100.0 / d.total_bytes as f64
    }
}

/// Подсказка трея — как настроено (trayHoverInfo).
#[cfg(feature = "gui")]
fn build_tooltip(conn: &Connection) -> String {
    let settings = db::get_settings(conn);
    let disks = disks::enumerate();
    match settings.trayHoverInfo.as_str() {
        "none" => "DiskWarden".into(),
        "disks" if !disks.is_empty() => {
            let mut sorted = disks.clone();
            sorted.sort_by(|a, b| pct_of(a).partial_cmp(&pct_of(b)).unwrap());
            let freest = &sorted[0];
            let busiest = &sorted[sorted.len() - 1];
            let hot = disks
                .iter()
                .filter_map(|d| d.temperature_c.map(|t| (d, t)))
                .max_by_key(|(_, t)| *t);
            let free_total: i64 = disks.iter().map(|d| d.free_bytes).sum();
            let mut t = format!(
                "Свободно всего: {} · Сильнее всех занят: {} {:.0}%",
                fmt_gb(free_total),
                busiest.name,
                pct_of(busiest)
            );
            if freest.id != busiest.id {
                t += &format!(" · Свободнее всех: {} {:.0}%", freest.name, pct_of(freest));
            }
            if let Some((d, temp)) = hot {
                t += &format!(" · Самый тёплый: {} {temp} °C", d.name);
            }
            t.chars().take(127).collect()
        }
        _ => {
            let warn = disks
                .iter()
                .filter(|d| d.health == "warning" || d.health == "critical")
                .count();
            format!(
                "DiskWarden: {} дисков, предупреждений: {warn}, правила {}",
                disks.len(),
                if settings.rulesPaused { "на паузе" } else { "активны" }
            )
        }
    }
}

#[cfg(feature = "gui")]
fn rebuild_tray(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<TrayRefs>() else { return };
    let conn = db::open();
    let s = db::get_settings(&conn);
    let _ = state.m_open.set_enabled(s.trayItemOpen);
    let _ = state.m_quick.set_enabled(s.trayItemQuick);
    let _ = state.m_pause.set_enabled(s.trayItemPause);
    let _ = state.m_logs.set_enabled(s.trayItemLogs);
    let _ = state.m_settings.set_enabled(s.trayItemSettings);
    let _ = state.m_exit.set_enabled(s.trayItemExit);
    let _ = state.m_pause.set_text(if s.rulesPaused { "Возобновить правила" } else { "Пауза правил" });
    let _ = state.m_autostart.set_checked(s.autostart);
    if let Some(tray) = app.tray_by_id("main") {
        // одна короткая строка: родная подсказка Windows не должна перекрывать панель
        let _ = tray.set_tooltip(Some("DiskWarden"));
    }
}

#[cfg(feature = "gui")]
fn main_gui() {
    // backend-рантайм: сервер
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let rt_handle = rt.handle().clone();

    init_core();

    // фоновый движок: замеры, правила, retention
    let db_arc = Arc::new(db::Db(std::sync::Mutex::new(db::open())));
    engine::spawn(db_arc);

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_window(app, None);
        }))
        .setup(move |app| {
            // ── сервер со статикой UI (порт выбирается свободный) ──
            let (port_tx, port_rx) = std::sync::mpsc::channel::<u16>();
            let handle = rt_handle.clone();
            let app_handle = app.handle().clone();
            handle.spawn(async move {
                let ui = ui_dir(&app_handle);
                let state = Arc::new(routes::AppState {
                    db: db::Db(std::sync::Mutex::new(db::open())),
                    ui_dir: ui,
                    started_at: db::now_ms(),
                    app: Some(app_handle.clone()),
                    sessions: Default::default(),
                    pending: Default::default(),
                    nonces: Default::default(),
                    port: Default::default(),
                });
                match routes::serve(state).await {
                    Ok(port) => {
                        let _ = port_tx.send(port);
                    }
                    Err(e) => eprintln!("server error: {e}"),
                }
                std::future::pending::<()>().await;
            });
            let port = port_rx.recv().expect("server port");
            let url: tauri::Url = format!("http://127.0.0.1:{port}/").parse().unwrap();
            #[cfg(windows)]
            {
                tray_panel::set_base_url(format!("http://127.0.0.1:{port}"));
            }

            // окно панели трея создаём заранее скрытым — первый правый клик открывает мгновенно
            #[cfg(windows)]
            tray_panel::init(app.handle());

            // ── окно: показывается сразу после загрузки UI ──
            let start_minimized = std::env::args().any(|a| a == "--autostart") || {
                let c = db::open();
                db::get_settings(&c).startMinimized
            };
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("DiskWarden")
                .decorations(false)
                .inner_size(1280.0, 820.0)
                .min_inner_size(960.0, 640.0)
                .resizable(true)
                .center()
                .visible(false)
                .on_page_load(move |w, _| {
                    // фикс №1: окно гарантированно показывается после загрузки интерфейса
                    if !EXITING.load(Ordering::SeqCst) && !start_minimized {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                })
                .build()?;

            // ── трей ──
            let open = MenuItem::with_id(app, "open", "Открыть панель", true, None::<&str>)?;
            let quick = MenuItem::with_id(app, "quick", "Быстрая очистка", true, None::<&str>)?;
            let pause = MenuItem::with_id(app, "pause", "Пауза правил", true, None::<&str>)?;
            let logs = MenuItem::with_id(app, "logs", "Журнал событий", true, None::<&str>)?;
            let settings = MenuItem::with_id(app, "settings", "Настройки", true, None::<&str>)?;
            let sep1 = tauri::menu::PredefinedMenuItem::separator(app)?;
            let autostart = CheckMenuItem::with_id(app, "autostart", "Автозапуск с Windows", true, false, None::<&str>)?;
            let sep2 = tauri::menu::PredefinedMenuItem::separator(app)?;
            let exit = MenuItem::with_id(app, "exit", "Выход", true, None::<&str>)?;

            let menu = Menu::with_items(
                app,
                &[&open, &quick, &pause, &logs, &settings, &sep1, &autostart, &sep2, &exit],
            )?;

            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray32.png"))?;
            // Windows: классическое меню не привязано к значку — обычный ПКМ открывает
            // панель, меню только по Shift + ПКМ (см. tray_panel::on_event);
            // Linux/macOS: то же меню показывается как родное меню значка.
            #[cfg(windows)]
            {
                let _ = tray_panel::NATIVE_MENU.set(menu.clone());
            }
            let tray = TrayIconBuilder::with_id("main")
                .icon(icon)
                .tooltip("DiskWarden")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "open" => show_window(app, Some("overview")),
                    "quick" => run_quick_clean(app),
                    "pause" => toggle_pause(app),
                    "logs" => show_window(app, Some("logs")),
                    "settings" => show_window(app, Some("settings")),
                    "autostart" => toggle_autostart(app),
                    "exit" => {
                        EXITING.store(true, Ordering::SeqCst);
                        app.exit(0);
                    }
                    _ => {}
                })
                // фикс №3: ЛКМ по значку трея открывает окно
                .on_tray_icon_event(|tray, event| {
                    #[cfg(windows)]
                    tray_panel::on_event(tray, event.clone());
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_window(tray.app_handle(), None);
                    }
                })
                .build(app)?;

            // на Linux/macOS меню значка — штатный механизм (Windows показывает свою панель)
            #[cfg(not(windows))]
            let _ = tray.set_menu(Some(menu.clone()));

            app.manage(TrayRefs {
                m_open: open,
                m_quick: quick,
                m_pause: pause,
                m_logs: logs,
                m_settings: settings,
                m_exit: exit,
                m_autostart: autostart,
            });
            rebuild_tray(app.handle());

            // автозапуск при старте НЕ трогается: задача планировщика создаётся и удаляется
            // только когда пользователь переключает настройку (поведение «переписать
            // автозапуск при каждом запуске» эвристика защиты принимает за вредоносное)

            // опрос настроек для трея (аналог poll() из Electron-версии)
            let poll_app = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                rebuild_tray(&poll_app);
            });

            // Windows-уведомления: мало места, проблемы SMART, перегрев
            notify::spawn(app.handle().clone());
            // сэмплер скорости чтения/записи для живого графика
            activity::spawn();

            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(windows)]
            match event {
                tauri::WindowEvent::Focused(false) if window.label() == "tray-panel" => tray_panel::on_focus_lost(window.app_handle()),
                tauri::WindowEvent::CloseRequested { api, .. } if window.label().starts_with("tray-") => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                _ => {}
            }
            // закрытие окна = свернуть в трей, движок продолжает работу
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if !EXITING.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("ошибка запуска DiskWarden");
}
