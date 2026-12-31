// DiskWarden — один exe, два режима (Tauri 2 + Rust).
//
//   без аргументов      тонкий клиент: окно, трей, настройки. Ничего не
//                       мониторит сам — только показывает данные службы.
//   --service           служба Windows (LocalSystem): движок, база, мониторинг,
//                       правила по расписанию. Отвечает клиенту по named pipe.
//   --headless          режим без интерфейса (сервер + движок, без SCM) —
//                       Linux, Docker, отладка.
//
//  Клиент и служба общаются ТОЛЬКО через именованный пайп — TCP-портов нет.
//  Сетевой слушатель появляется исключительно у службы и только если включён
//  «доступ из локальной сети».
//
//  - окно открывается СРАЗУ после загрузки интерфейса (startMinimized по желанию);
//  - ЛКМ по значку трея показывает окно, ПКМ — панель, Shift+ПКМ — меню;
//  - закрытие окна сворачивает в трей; клиент можно закрыть — служба продолжает работу;
//  - автозапуск клиента с Windows — задача планировщика (autostart.rs).
#![windows_subsystem = "windows"]

mod activity;
mod autostart;
#[cfg(feature = "gui")]
mod client_routes;
#[cfg(all(windows, feature = "gui"))]
mod client_disks;
#[cfg(feature = "gui")]
mod client_shell;
mod db;
mod dbkey;
mod disks;
mod dto;
mod dwm;
mod engine;
mod headless;
#[cfg(windows)]
pub mod ipc;
#[cfg(windows)]
mod legacy_tray;
#[cfg(windows)]
mod server_tray;
mod maintenance;
mod mcp;
/// Размер файлов базы (data.db + WAL) — для обслуживания и настроек.
pub fn db_size_bytes() -> i64 {
    routes::db_size_bytes()
}
mod monauth;
#[cfg(windows)]
mod mtp;
#[cfg(feature = "gui")]
mod notify;


// Сборка без GUI: событие правила кладём в очередь службы (её заберёт клиент).
#[cfg(not(feature = "gui"))]
pub mod notify {
    pub fn rule_run(title: &str, body: &str) {
        crate::notify_bus::push_rule(title, body);
    }
}
pub mod notify_bus;
mod ops;
mod os_support;
mod presence;
mod routes;
#[cfg(windows)]
pub mod service_host;
#[cfg(windows)]
#[path = "service/smart_core.rs"]
mod smart_core;
mod smart;
mod svcctl;
mod ui_assets;
mod update;
mod webaccess;
mod space_cats;
mod tls;
mod netcreds;
mod web_login;
#[cfg(windows)]
pub mod web_host;
#[cfg(all(windows, feature = "gui"))]
mod tray_panel;
#[cfg(feature = "gui")]
mod tray;

#[cfg(feature = "gui")]
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
#[cfg(feature = "gui")]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
#[cfg(feature = "gui")]
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use std::sync::atomic::AtomicBool;
// Ordering нужна только обработчикам окна/трея (gui-сборка)
#[cfg(feature = "gui")]
use std::sync::atomic::Ordering;
#[cfg(feature = "gui")]
use std::sync::Arc;

// API модулей для внешних вызовов
pub use autostart::autostart_apply;
#[cfg(feature = "gui")]
pub(crate) use tray::show_window_for;
#[cfg(feature = "gui")]
use autostart::toggle_autostart;
#[cfg(feature = "gui")]
use tray::{rebuild_tray, run_quick_clean, show_window, toggle_pause, TrayRefs};
use headless::{headless_requested, main_headless};

pub(crate) static EXITING: AtomicBool = AtomicBool::new(false);

/// Период опроса SMART/температур (окно кэша счётчиков) — Windows-only.
pub fn set_poll_ttl(sec: u64) {
    #[cfg(windows)]
    smart_core::set_ttl(sec);
    #[cfg(not(windows))]
    let _ = sec;
}

/// Паники — в panic.log рядом с базей. Файл, а не EventLog: паника может
/// случиться при удержанном замке базы. Затем стандартный вывод в stderr.
fn install_panic_logger() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let msg = if let Some(s) = payload.downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            "паника без сообщения".to_string()
        };
        let thread = std::thread::current();
        let line = format!(
            "{}\t{}\t{}\t{}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            thread.name().unwrap_or("-"),
            info.location().map(|l| l.to_string()).unwrap_or_default(),
            msg.replace('\n', " ")
        );
        if let Some(dir) = db::data_dir() {
            let path = dir.join("panic.log");
            // файл не растёт бесконечно: больше 1 МБ — начинаем заново
            if std::fs::metadata(&path).map(|m| m.len() > 1_048_576).unwrap_or(false) {
                let _ = std::fs::remove_file(&path);
            }
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                use std::io::Write;
                let _ = f.write_all(line.as_bytes());
            }
        }
        previous(info);
    }));
}

/// Общая инициализация ядра для режимов с backend (служба, headless):
/// настройки-интервалы, сброс зависшей индексации. Клиент её НЕ вызывает —
/// он не работает с базей напрямую, всё делает служба.
pub fn init_core() {
    let conn = db::open();
    // папка пользовательских словарей локализации (упоминается в настройках языка)
    if let Some(base) = db::data_dir() {
        let _ = std::fs::create_dir_all(base.join("locales"));
    }
    // одноразовые настройки из установщика службы (install-settings.ini),
    // затем JSON-конфигурация (install-config.json) — она приоритетнее
    dwm::apply_install_settings(&conn);
    dwm::apply_install_config(&conn);
    // Первичный доступ веб-панели: admin/admin, пока пользователь не сменит пароль.
    if db::get_setting(&conn, "webPasswordHash").is_none() {
        db::set_setting(&conn, "webPasswordHash", &crate::webaccess::hash_password("admin"));
    }
    if db::get_setting(&conn, "engineStartedAt").is_none() {
        db::set_setting(&conn, "engineStartedAt", &db::now_ms().to_string());
        db::log_event(&conn, "system", "info", "DiskWarden 2.0 (Rust) запущен — диски определяются с системы", None);
    }
    let s0 = db::get_settings(&conn);
    activity::configure(s0.pollActivitySec as u64, s0.serviceIdleActivitySec as u64);
    presence::set_poll_sec(s0.pollStateSec);
    presence::set_background(s0.serviceBackground);
    presence::started();
    set_poll_ttl(s0.pollTempSec as u64);
    disks::set_detect_removable(s0.detectRemovable);
    // сброс зависшего статуса индексации (если приложение завершилось во время скана)
    let _ = conn.execute("UPDATE DiskIndex SET status='idle' WHERE status='scanning'", []);
    // то же для источников контент-индексации Ф1 (IdxSource)
    let _ = conn.execute("UPDATE IdxSource SET status='idle' WHERE status='scanning'", []);
    // OCR-модель запускается только по требованию (при OCR-задаче)
    drop(conn);
    // локальные обновления: следим за папкой установщиков и ставим без запроса
    crate::update::spawn_local_watcher();
}

fn main() {
    install_panic_logger();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if cli_lan(&args) {
        return;
    }
    // Уровень ОС (os_support): на неподдерживаемой программе без окна —
    // предупреждение, с окном — сообщение и выход.
    let headless_run = headless_requested() || !cfg!(feature = "gui");
    let service_run = args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--service" | "--web-service" | "--web" | "--install-service" | "--uninstall-service"
        )
    });
    let tier = os_support::check(headless_run || service_run);
    // аргументы службы (--service / --install-service / --uninstall-service)
    #[cfg(windows)]
    if service_host::handle_args(&args) {
        return;
    }
    // Упрощённый трей серверного режима (--tray): живёт рядом со службой,
    // без движка и интерфейса. Меню: «Открыть веб», «Перезапустить», «Выключить».
    #[cfg(windows)]
    if args.iter().any(|a| a == "--tray") {
        server_tray::run();
        return;
    }
    // Задачу автозапуска синхронизирует только GUI-клиент (настройка из службы
    // по IPC). Служба, веб-служба и headless базу напрямую не читают.
    #[cfg(feature = "gui")]
    {
        if !headless_requested() && !tier.no_window() {
            main_gui();
            return;
        }
        if tier.no_window() && !headless_requested() {
            // Windows 8/8.1, Server 2012/2012 R2: окно невозможно (WebView2 там не
            // новее 109, и интерфейс на нём рисуется неправильно) — работаем без
            // окна, как --headless. При интерактивном запуске человек узнаёт адрес.
            os_support::request_legacy_notice(!args.iter().any(|a| a == "--autostart"));
        }
    }
    #[cfg(not(feature = "gui"))]
    let _ = tier;
    main_headless();
}

/// `--lan on|off` — включить/выключить доступ из локальной сети без интерфейса.
/// Нужен там, где окна нет (Windows 8/8.1, Server 2012/2012 R2): иначе настройку
/// менять неоткуда. Правило брандмауэра создаётся только от имени администратора.
/// true — аргумент обработан, процесс завершается здесь.
fn cli_lan(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some("--lan") {
        return false;
    }
    let on = match args.get(1).map(String::as_str) {
        Some("on") => true,
        Some("off") => false,
        _ => {
            cli_say("Использование: DiskWarden.exe --lan on|off", true);
            std::process::exit(2);
        }
    };
    if !cli_is_admin() {
        cli_say("Для управления доступом из сети нужны права администратора: меняется правило брандмауэра.", true);
        std::process::exit(1);
    }
    // Если служба запущена — настройку меняем через IPC (она же применит
    // правило брандмауэра для веб-службы); иначе пишем в БД напрямую.
    #[cfg(windows)]
    let via_service = crate::ipc::api_call("PUT", "/api/settings", Some(serde_json::json!({ "lanAccess": on }))).is_some();
    #[cfg(not(windows))]
    let via_service = false;
    let port = if via_service {
        #[cfg(windows)]
        { crate::ipc::settings().map(|s| s.webPort as u16).unwrap_or(0) }
        #[cfg(not(windows))]
        { 0 }
    } else {
        let conn = db::open();
        db::set_setting(&conn, "lanAccess", &on.to_string());
        db::get_settings(&conn).webPort as u16
    };
    let firewall = if via_service {
        Ok(())
    } else {
        std::env::current_exe().and_then(|exe| webaccess::set_firewall_rule(&exe, port, on))
    };
    match firewall {
        Ok(()) if on => {
            let mut urls: Vec<String> = webaccess::lan_urls(port)
                .into_iter()
                .map(|u| u.replacen("http://", "https://", 1))
                .collect();
            let local = format!("https://127.0.0.1:{port}/");
            if urls.is_empty() {
                urls.push(format!("https://<адрес сервера>:{port}/"));
            }
            cli_say(&format!("Доступ из локальной сети включён.\nНа этом компьютере: {local}\nИз сети: {}", urls.join(", ")), false);
        }
        Ok(()) => cli_say("Доступ из локальной сети выключен.", false),
        Err(e) => {
            cli_say(&format!("Настройка сохранена, но правило брандмауэра не изменено: {e}"), true);
            std::process::exit(1);
        }
    }
    std::process::exit(0)
}

/// Написать в консоль родителя (у программы нет своей: windows_subsystem = "windows").
fn cli_say(text: &str, is_error: bool) {
    if cli_console() {
        // stdout/stderr впервые используются после подключения консоли
        if is_error {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
    } else {
        os_support::show_message(text);
    }
}

#[cfg(windows)]
fn cli_console() -> bool {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() }
}

#[cfg(not(windows))]
fn cli_console() -> bool {
    true
}

#[cfg(windows)]
fn cli_is_admin() -> bool {
    use windows::Win32::UI::Shell::IsUserAnAdmin;
    unsafe { IsUserAnAdmin().as_bool() }
}

#[cfg(not(windows))]
fn cli_is_admin() -> bool {
    true
}

/// Папка интерфейса (Next.js export): dev — ../out, портативная — ui/ рядом с exe,
/// установленная — ресурсы установщика.
#[cfg(feature = "gui")]
fn ui_dir(app: &tauri::AppHandle) -> std::path::PathBuf {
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
    app.path()
        .resource_dir()
        .map(|d| d.join("ui"))
        .unwrap_or_else(|_| std::path::PathBuf::from("ui"))
}

/// Тонкий клиент. Backend — в службе; клиент только отображает и отдаёт
/// команды. Интерфейс и /api идут через URI-протокол Tauri (без сокета).
#[cfg(feature = "gui")]
fn main_gui() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // повторный запуск с --autostart (задача при входе, а клиент уже в трее)
            // НЕ разворачивает окно; обычный повторный запуск — показывает
            if !args.iter().any(|a| a == "--autostart") {
                show_window(app, None);
            }
        }))
        // Обработчик протокола — асинхронный: ответ отдаёт фоновый поток.
        // Синхронный выполнялся в главном (STA) потоке WebView2: создание окна
        // «Анализ места» внутри него намертво вешало клиент (вместе с «выходом»
        // и всеми вкладками), а каждый запрос к службе и долгий скан блокировали
        // интерфейс.
        .register_asynchronous_uri_scheme_protocol(client_shell::SCHEME, |ctx, request, responder| {
            let ui_dir: Arc<std::path::PathBuf> = ctx.app_handle().state::<client_shell::UiDir>().0.clone();
            std::thread::spawn(move || responder.respond(client_shell::handle(&ui_dir, &request)));
        })
        .setup(move |app| {
            let ui = ui_dir(app.handle());
            app.manage(client_shell::UiDir(Arc::new(ui)));
            client_routes::set_app(app.handle().clone());
            // сетевые диски пользовательской сессии → служба по пайпу
            #[cfg(windows)]
            crate::client_disks::spawn_report();
            // heartbeat: по нему служба видит, что приложение открыто, и проверяет
            // диски с полным темпом; без клиента переходит в экономный режим
            #[cfg(windows)]
            crate::client_shell::spawn_heartbeat();

            // ?v=версия: после обновления новая страница не совпадёт с кэшем WebView2 по URL —
    // старая кэшированная копия интерфейса не сможет показаться в новом окне
    let url: tauri::Url = format!("{}/?v={}", client_shell::base_url(), env!("DW_VERSION")).parse().unwrap();
            #[cfg(windows)]
            {
                tray_panel::set_base_url(client_shell::base_url());
                // окно панели трея создаём заранее скрытым — первый правый клик открывает мгновенно
                tray_panel::init(app.handle());
            }

            // ── окно: показывается сразу после загрузки UI ──
            // настройка берётся у службы по IPC — тонкий клиент не открывает БД
            let start_minimized = std::env::args().any(|a| a == "--autostart")
                || crate::ipc::settings().map(|s| s.startMinimized).unwrap_or(false);
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("DiskWarden")
                .decorations(false)
                .inner_size(1280.0, 820.0)
                .min_inner_size(960.0, 640.0)
                .resizable(true)
                .center()
                // прозрачный фон окна — скруглённые углы рисует CSS (#app-root, globals.css);
                // при изменении размера открытый край не белеет: радиус виден сразу
                .transparent(true)
                .visible(false)
                .on_page_load(move |w, _| {
                    if !EXITING.load(Ordering::SeqCst) && (!start_minimized || crate::tray::take_pending_show()) {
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
            let menu = Menu::with_items(app, &[&open, &quick, &pause, &logs, &settings, &sep1, &autostart, &sep2, &exit])?;

            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray32.png"))?;
            #[cfg(windows)]
            {
                let _ = tray_panel::NATIVE_MENU.set(menu.clone());
            }
            let _tray = TrayIconBuilder::with_id("main")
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
                .on_tray_icon_event(|tray, event| {
                    #[cfg(windows)]
                    tray_panel::on_event(tray, event.clone());
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_window(tray.app_handle(), None);
                    }
                })
                .build(app)?;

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

            // задача автозапуска: привести в соответствие с настройкой и текущим exe
            crate::autostart::sync_task();

            // опрос настроек для трея
            let poll_app = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                rebuild_tray(&poll_app);
            });

            // Windows-уведомления: мало места, проблемы SMART, перегрев
            notify::spawn(app.handle().clone());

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
            // закрытие главного окна = свернуть в трей; служба продолжает работу
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if !EXITING.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("ошибка запуска DiskWarden")
        // Тонкий клиент при выходе ничего не останавливает: OCR sidecar и
        // остальные фоновые процессы принадлежат службе и продолжают работу.
        .run(|_app, _event| {});
}
