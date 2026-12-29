// Headless-режим: обнаружение (--headless, DW_HEADLESS=1, headless.flag),
// запуск сервера без окна и фонового движка.

use crate::{activity, db, engine, init_core, routes};
use std::sync::Arc;

/// Headless запрошен? Ключ `--headless`, переменная DW_HEADLESS=1 или
/// маркер-файл headless.flag (его пишет установщик в варианте «без GUI»).
pub(crate) fn headless_requested() -> bool {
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
pub(crate) fn open_in_browser(url: &str) {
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
pub(crate) fn main_headless() {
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
            login: Default::default(),
            pending: Default::default(),
            nonces: Default::default(),
            port: Default::default(),
        });
        crate::dwm::spawn(state.clone());
        match routes::serve(state).await {
            Ok(port) => {
                let url = format!("https://127.0.0.1:{port}/");
                db::log_event(&db::open(), "system", "info", &format!("Веб-интерфейс доступен на {url}"), None);
                println!("DiskWarden headless: {url}");
                if open_browser {
                    open_in_browser(&url);
                }
                let notice = crate::os_support::take_legacy_notice();
                if notice {
                    // диалог модальный, но сервер уже работает в отдельной задаче
                    crate::os_support::legacy_notice(&url);
                }
                if open_browser || notice {
                    open_in_browser(&url);
                }
                // Даже без окна программа остаётся обычным приложением:
                // значок в трее с меню «Открыть в браузере» / «Выход».
                #[cfg(windows)]
                if crate::os_support::tier().no_window() {
                    crate::legacy_tray::spawn(std::sync::Arc::new(url.clone()), &crate::EXITING);
                }
            }
            Err(e) => eprintln!("server error: {e}"),
        }
        std::future::pending::<()>().await;
    });
    // сервер живёт в фоновых задачах рантайма — просто не даём main завершиться
    while !crate::EXITING.load(std::sync::atomic::Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    // выход — остановить OCR sidecar (llama-server) немедленно
    crate::ops::ocr_pack::sidecar_stop("остановка службы");
}

/// Папка интерфейса для службы: установленная `ui/` рядом с exe (её отдаёт
/// встроенный сервер при включённом доступе из локальной сети).
pub fn ui_dir_for_service() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let ui = dir.join("ui");
            if ui.is_dir() {
                return ui;
            }
        }
    }
    std::path::PathBuf::new()
}
