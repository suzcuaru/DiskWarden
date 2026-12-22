// Трей и главное окно: показать/скрыть, пауза правил, быстрая очистка,
// перестроение меню трея. Всё — только с фичей «gui».

#[cfg(windows)]
use crate::tray_panel;
use crate::ipc;
use tauri::menu::{CheckMenuItem, MenuItem};
use tauri::{Emitter, Manager};

pub(crate) struct TrayRefs {
    pub(crate) m_open: MenuItem<tauri::Wry>,
    pub(crate) m_quick: MenuItem<tauri::Wry>,
    pub(crate) m_pause: MenuItem<tauri::Wry>,
    pub(crate) m_logs: MenuItem<tauri::Wry>,
    pub(crate) m_settings: MenuItem<tauri::Wry>,
    pub(crate) m_exit: MenuItem<tauri::Wry>,
    pub(crate) m_autostart: CheckMenuItem<tauri::Wry>,
}
static PENDING_SHOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Забрать отложенный запрос на показ окна (повторный запуск до создания окна).
pub(crate) fn take_pending_show() -> bool {
    PENDING_SHOW.swap(false, std::sync::atomic::Ordering::SeqCst)
}

pub(crate) fn show_window(app: &tauri::AppHandle, section: Option<&str>) {
    show_window_for(app, section, None);
}

/// Показать главное окно и открыть в нём вкладку; при `disk_code` — карточку диска.
pub(crate) fn show_window_for(app: &tauri::AppHandle, section: Option<&str>, disk_code: Option<&str>) {
    // панель трея — Windows-механика
    #[cfg(windows)]
    tray_panel::hide_panel(app);
    let Some(w) = app.get_webview_window("main") else {
        if section.is_none() {
            PENDING_SHOW.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        return;
    };
    {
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
/// Пауза правил — команда службе (она ведёт базу и журнал).
pub(crate) fn toggle_pause(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let cur = ipc::settings().map(|s| s.rulesPaused);
        if let Some(cur) = cur {
            let _ = ipc::api_call("PUT", "/api/settings", Some(serde_json::json!({ "rulesPaused": !cur })));
        }
        let _ = app.emit("dw-settings-changed", ());
        rebuild_tray(&app);
    });
}

/// Быстрая очистка — команда службе; очистка идёт с её правами.
pub(crate) fn run_quick_clean(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = ipc::api_call("POST", "/api/cleanup/quick", None);
        let _ = app.emit("dw-state-changed", ());
        rebuild_tray(&app);
    });
}
pub(crate) fn rebuild_tray(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<TrayRefs>() else { return };
    // настройки — у службы; если она не отвечает, пункты меню остаются как были
    let Some(s) = ipc::settings() else { return };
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
