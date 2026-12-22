// Клиентская сторона исправления «сетевые диски не видны».
//
// Служба работает под LocalSystem в сессии 0 и не видит подключённые
// пользователем `net use` диски. Клиент (asInvoker, та же сессия, что и человек)
// перечисляет свои тома и передаёт сетевые по IPC; служба добавляет их к списку.
// Здесь же перечисляются MTP-устройства (телефоны) и ловится их подключение:
// у портативных устройств нет буквы диска, и служка их не увидела бы сама.
// На Legacy-системах отдельной службы нет — там перечисление идёт в самом
// процессе и этот модуль ничего не делает.

use serde_json::Value;
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

/// Устройства, которые были в прошлом опросе: появление нового — событие подключения.
static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Запустить фоновую отправку списка дисков и обработку подключения устройств.
pub fn spawn_report() {
    #[cfg(windows)]
    {
        if crate::os_support::tier().no_window() {
            return;
        }
        std::thread::Builder::new()
            .name("dw-client-disks".into())
            .spawn(|| loop {
                if crate::ipc::client::service_available() {
                    report_disks();
                    handle_arrivals();
                    handle_jobs();
                }
                std::thread::sleep(Duration::from_secs(10));
            })
            .ok();
    }
    #[cfg(not(windows))]
    {
        let _ = Duration::from_secs(60);
    }
}

/// Список томов и устройств пользовательской сессии.
#[cfg(windows)]
fn client_disks() -> Vec<crate::dto::RealDisk> {
    let mut list: Vec<crate::dto::RealDisk> = crate::disks::enumerate()
        .into_iter()
        .filter(|d| d.kind == "network")
        .collect();
    list.extend(crate::mtp::enumerate());
    list
}

#[cfg(not(windows))]
fn client_disks() -> Vec<crate::dto::RealDisk> {
    Vec::new()
}

fn report_disks() {
    let list = client_disks();
    if let Ok(v) = serde_json::to_value(&list) {
        let _ = crate::ipc::api_call("POST", "/api/internal/client-disks", Some(v));
    }
}

/// Задачи службы для сетевых путей: очистка/архивация выполняются в сессии
/// пользователя (у LocalSystem нет доступа к его сетевым дискам).
fn handle_jobs() {
    let Some(v) = crate::ipc::api_get("/api/internal/client-jobs") else { return };
    let Some(jobs) = v.as_array() else { return };
    if jobs.is_empty() {
        return;
    }
    let conn = crate::db::open();
    for job in jobs {
        let Some(id) = job.get("id").and_then(|x| x.as_str()) else { continue };
        let kind = job.get("kind").and_then(|x| x.as_str()).unwrap_or("");
        let target = job.get("targetId").and_then(|x| x.as_str()).unwrap_or("");
        let reason = job.get("reason").and_then(|x| x.as_str()).unwrap_or("сетевой путь (клиент)");
        match kind {
            "cleanup" => {
                if let Some((freed, files)) = crate::ops::run_cleanup_rule(&conn, target, reason) {
                    let _ = conn.execute(
                        "UPDATE CleanupRule SET lastRunResult=?1 WHERE id=?2",
                        rusqlite::params![format!("клиент: освобождено {} Б, удалено {} файлов", freed, files), target],
                    );
                }
            }
            "archive" => {
                let _ = crate::ops::archive_run(&conn, target);
            }
            _ => {}
        }
        let _ = crate::ipc::api_call("POST", "/api/internal/client-jobs/done", Some(serde_json::json!({ "id": id })));
    }
}

/// Подключившиеся устройства: запустить правила с триггером «при подключении».
fn handle_arrivals() {
    let disks = client_disks();
    let current: HashSet<String> = disks.iter().map(|d| d.id.clone()).collect();
    let fresh: Vec<crate::dto::RealDisk> = {
        let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
        let added: Vec<String> = match seen.as_ref() {
            Some(prev) => current.difference(prev).cloned().collect(),
            // первый опрос после запуска не считаем подключением
            None => Vec::new(),
        };
        *seen = Some(current);
        disks.into_iter().filter(|d| added.contains(&d.id)).collect()
    };
    if fresh.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let Some(rules) = crate::ipc::api_get("/api/archive-rules").and_then(|v| serde_json::from_value::<Vec<Value>>(v).ok()) else {
            return;
        };
        for disk in fresh {
            for rule in &rules {
                run_on_connect(&disk, rule);
            }
        }
    });
}

/// Одно правило для одного нового устройства.
fn run_on_connect(disk: &crate::dto::RealDisk, rule: &Value) {
    let s = |k: &str| rule.get(k).and_then(|v| v.as_str()).unwrap_or("");
    if s("triggerType") != "onconnect" || !rule.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
        return;
    }
    // пустой deviceKey = любое съёмное устройство (флешка или телефон)
    let key = s("deviceKey");
    if !key.is_empty() && key != disk.id {
        return;
    }
    if key.is_empty() && disk.kind != "portable" && disk.drive_type != "removable" {
        return;
    }
    // защита от повторного запуска после перезапуска клиента
    if let Some(last) = rule.get("lastRunAt").and_then(|v| v.as_i64()) {
        if crate::db::now_ms() - last < 120_000 {
            return;
        }
    }
    let Some(id) = rule.get("id").and_then(|v| v.as_str()) else { return };

    if disk.kind == "portable" {
        #[cfg(windows)]
        run_mtp(disk, rule, id);
        return;
    }

    // флешка с буквой диска: источник_rules может быть как абсолютным путём,
    // так и относительной папкой на устройстве
    let raw = s("sourcePath").trim();
    let source = if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        raw.to_string()
    } else if raw.is_empty() {
        disk.target.clone()
    } else {
        format!("{}\\{}", disk.target.trim_end_matches('\\'), raw.trim_start_matches('\\'))
    };
    let path = format!("/api/archive-rules/{id}/run");
    let _ = crate::ipc::api_call("POST", &path, Some(serde_json::json!({ "sourcePath": source })));
    eprintln!("[client-disks] правило «{id}» запущено при подключении {}", disk.name);
}

#[cfg(windows)]
fn run_mtp(disk: &crate::dto::RealDisk, rule: &Value, rule_id: &str) {
    let raw = s_field(rule, "sourcePath");
    let target = disk.target.trim_end_matches('\\');
    let relative = if raw.starts_with(target) {
        raw[target.len()..].trim_start_matches('\\').to_string()
    } else {
        raw.trim_start_matches('\\').to_string()
    };
    let file_types = s_field(rule, "fileTypes");
    let file_types = if file_types.is_empty() { "*" } else { &file_types };
    let staging = crate::mtp::staging_dir(rule_id);
    let files = match crate::mtp::collect(&disk.target, &relative, file_types, &staging) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[client-disks] MTP «{}»: не удалось прочитать файлы: {e}", disk.name);
            return;
        }
    };
    if files.is_empty() {
        return;
    }
    let path = format!("/api/archive-rules/{rule_id}/run");
    let res = crate::ipc::api_call(
        "POST",
        &path,
        Some(serde_json::json!({ "sourcePath": staging.to_string_lossy(), "originalAction": "move" })),
    );
    let ok = res.and_then(|v| v.get("ok").and_then(|x| x.as_bool())).unwrap_or(false);
    if ok && s_field(rule, "originalAction") != "keep" {
        if let Err(e) = crate::mtp::delete_originals(&disk.target, &files) {
            eprintln!("[client-disks] MTP: не удалось удалить оригиналы: {e}");
        }
    }
    let _ = std::fs::remove_dir_all(&staging);
}

#[cfg(windows)]
fn s_field(rule: &Value, key: &str) -> String {
    rule.get(key).and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
}
