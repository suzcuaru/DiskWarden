// Уведомления о дисках: логика целиком в backend-службе.
// Служба раз в опрос клиента вычисляет «фронты» проблем (мало места, SMART,
// перегрев) с дедупликацией и копит события правил (rule_run) в очереди.
// Тонкий клиент только забирает готовые тосты по IPC и показывает их.

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;

static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static QUEUE: Mutex<Option<VecDeque<(String, String)>>> = Mutex::new(None);

const USAGE_LOW: f64 = 90.0;
const TEMP_HOT: i64 = 60;
const MAX_QUEUE: usize = 32;

fn health_text(health: &str) -> &'static str {
    match health {
        "critical" => "критично — диск может скоро выйти из строя",
        "warning" => "требует внимания",
        _ => "в норме",
    }
}

/// Событие правила/архивации (вызывается движком в процессе службы).
pub fn push_rule(title: &str, body: &str) {
    let conn = crate::db::open();
    let enabled = crate::db::get_settings(&conn).notifyRules;
    drop(conn);
    if !enabled {
        return;
    }
    let mut g = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    let q = g.get_or_insert_with(VecDeque::new);
    if q.len() >= MAX_QUEUE {
        q.pop_front();
    }
    q.push_back((title.to_string(), body.to_string()));
}

/// Забрать новые тосты: накопленные события правил + свежие «фронты» проблем.
pub fn poll() -> Vec<serde_json::Value> {
    let conn = crate::db::open();
    let s = crate::db::get_settings(&conn);
    drop(conn);
    let mut out: Vec<serde_json::Value> = Vec::new();
    {
        let mut g = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
        let q = g.get_or_insert_with(VecDeque::new);
        if !s.notifyRules {
            q.clear();
        } else {
            while let Some((title, body)) = q.pop_front() {
                out.push(serde_json::json!({ "title": title, "body": body }));
            }
        }
    }
    if !s.notifyProblems && !s.notifyFreeSpace && !s.notifyCritTemp {
        *SEEN.lock().unwrap_or_else(|p| p.into_inner()) = None;
        return out;
    }
    let prev = SEEN
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        .unwrap_or_default();
    let mut now: HashSet<String> = HashSet::new();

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
        let ident = format!(
            "{}{}{}",
            d.model,
            sn_part,
            if d.model.is_empty() && sn.is_empty() { d.name.clone() } else { String::new() }
        );

        // мало места
        let total = d.total_bytes.max(1);
        let used = (total.saturating_sub(d.free_bytes.max(0))) as f64;
        let usage = used * 100.0 / total as f64;
        let key_space = format!("{}|space", d.id);
        if s.notifyFreeSpace && usage >= USAGE_LOW {
            now.insert(key_space.clone());
            if !prev.contains(&key_space) {
                out.push(serde_json::json!({
                    "title": format!("DiskWarden: мало места на {}", d.code.to_uppercase()),
                    "body": format!(
                        "Занято {:.0} % — свободно {}. Диск: {}",
                        usage,
                        crate::ops::gb_label(d.free_bytes),
                        ident
                    ),
                }));
            }
        }

        // SMART и температура
        if s.notifyProblems {
            let key_health = format!("{}|health", d.id);
            if d.health == "warning" || d.health == "critical" {
                now.insert(key_health.clone());
                if !prev.contains(&key_health) {
                    out.push(serde_json::json!({
                        "title": format!("DiskWarden: проблема с диском {}", d.code.to_uppercase()),
                        "body": format!("SMART: {}. Диск: {}", health_text(&d.health), ident),
                    }));
                }
            }
            let key_temp = format!("{}|temp", d.id);
            if (s.notifyProblems || s.notifyCritTemp) && d.temperature_c.unwrap_or(0) >= TEMP_HOT {
                now.insert(key_temp.clone());
                if !prev.contains(&key_temp) {
                    out.push(serde_json::json!({
                        "title": format!("DiskWarden: перегрев диска {}", d.code.to_uppercase()),
                        "body": format!(
                            "Температура {} °C — проверьте охлаждение. Диск: {}",
                            d.temperature_c.unwrap_or(0),
                            ident
                        ),
                    }));
                }
            }
        }
    }
    *SEEN.lock().unwrap_or_else(|p| p.into_inner()) = Some(now);
    out
}
