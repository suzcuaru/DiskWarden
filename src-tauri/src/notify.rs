// ─────────────────── Windows-уведомления (тонкий клиент) ───────────────────
// Клиент не вычисляет пороги и не читает диски/БД: раз в минуту он забирает
// готовые тосты у службы (GET /api/notifications/poll по IPC) и показывает их.
// Дедупликация «фронтов» проблем и очередь событий правил живут в службе
// (notify_bus.rs).

use tauri_plugin_notification::NotificationExt;

const CHECK_EVERY_SEC: u64 = 60;

pub fn spawn(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        // первая проверка через минуту после старта: диски и SMART ещё собираются
        std::thread::sleep(std::time::Duration::from_secs(CHECK_EVERY_SEC));
        loop {
            tick(&app);
            std::thread::sleep(std::time::Duration::from_secs(CHECK_EVERY_SEC));
        }
    });
}

fn tick(app: &tauri::AppHandle) {
    let Some(v) = crate::ipc::api_get("/api/notifications/poll") else { return };
    let Some(list) = v.get("toasts").and_then(|x| x.as_array()) else { return };
    for t in list {
        let title = t.get("title").and_then(|x| x.as_str()).unwrap_or("DiskWarden");
        let body = t.get("body").and_then(|x| x.as_str()).unwrap_or("");
        let _ = app
            .notification()
            .builder()
            .title(title.to_string())
            .body(body.to_string())
            .show();
    }
}

/// Событие правила из движка (в GUI-процессе движок не работает — только служба).
pub fn rule_run(title: &str, body: &str) {
    crate::notify_bus::push_rule(title, body);
}
