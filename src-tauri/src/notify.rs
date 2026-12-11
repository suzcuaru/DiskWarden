// ─────────────────── Windows-уведомления о проблемах дисков ───────────────────
// Раз в минуту проверяем пороги: мало места (≥90 % занято), внимание/критично по
// SMART, перегрев (≥60 °C). Тост приходит один на «фронт» проблемы — пока состояние
// не вернётся к норме, повторов нет. В тексте всегда модель и серийный номер диска.

use std::collections::HashSet;
use std::sync::Mutex;
use tauri_plugin_notification::NotificationExt;

static STATE: Mutex<Option<HashSet<(String, &'static str)>>> = Mutex::new(None);

const USAGE_LOW: f64 = 90.0;
const TEMP_HOT: i64 = 60;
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

fn health_text(health: &str) -> &'static str {
    match health {
        "critical" => "критично — диск может скоро выйти из строя",
        "warning" => "требует внимания",
        _ => "в норме",
    }
}

fn tick(app: &tauri::AppHandle) {
    let conn = crate::db::open();
    let s = crate::db::get_settings(&conn);
    drop(conn);
    if !s.notifyProblems && !s.notifyFreeSpace {
        return;
    }
    let mut prev = STATE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        .unwrap_or_default();
    let mut now: HashSet<(String, &'static str)> = HashSet::new();

    for d in crate::disks::enumerate() {
        if d.kind != "local" {
            continue; // сетевые тома не дёргаем тостами: состояние по сети приблизительное
        }
        let sn = d.serial.trim();
        let sn_part = if sn.is_empty() {
            String::new()
        } else {
            format!(" · S/N {}", sn)
        };
        let ident = format!("{}{}{}", d.model, sn_part, if d.model.is_empty() && sn.is_empty() { d.name.clone() } else { String::new() });

        // мало места
        let total = d.total_bytes.max(1);
        let used = (total.saturating_sub(d.free_bytes.max(0))) as f64;
        let usage = used * 100.0 / total as f64;
        let key_space = (d.id.clone(), "space");
        if s.notifyFreeSpace && usage >= USAGE_LOW {
            now.insert(key_space.clone());
            if !prev.contains(&key_space) {
                let _ = app
                    .notification()
                    .builder()
                    .title(format!("DiskWarden: мало места на {}", d.code.to_uppercase()))
                    .body(format!(
                        "Занято {:.0} % — свободно {}. Диск: {}",
                        usage,
                        crate::ops::gb_label(d.free_bytes),
                        ident
                    ))
                    .show();
            }
        }

        // SMART и температура
        if s.notifyProblems {
            let key_health = (d.id.clone(), "health");
            if d.health == "warning" || d.health == "critical" {
                now.insert(key_health.clone());
                if !prev.contains(&key_health) {
                    let _ = app
                        .notification()
                        .builder()
                        .title(format!("DiskWarden: проблема с диском {}", d.code.to_uppercase()))
                        .body(format!("SMART: {}. Диск: {}", health_text(&d.health), ident))
                        .show();
                }
            }
            let key_temp = (d.id.clone(), "temp");
            if d.temperature_c.unwrap_or(0) >= TEMP_HOT {
                now.insert(key_temp.clone());
                if !prev.contains(&key_temp) {
                    let _ = app
                        .notification()
                        .builder()
                        .title(format!("DiskWarden: перегрев диска {}", d.code.to_uppercase()))
                        .body(format!(
                            "Температура {} °C — проверьте охлаждение. Диск: {}",
                            d.temperature_c.unwrap_or(0),
                            ident
                        ))
                        .show();
                }
            }
        }
    }
    *STATE.lock().unwrap_or_else(|p| p.into_inner()) = Some(now);
}
