// Фоновый движок: замеры занятости каждые historyIntervalMin, исполнение
// правил по расписанию/триггерам, удержание журнала и истории.
use crate::db::{get_setting, log_event, new_id, now_ms, Db};
use rusqlite::params;

pub fn spawn(db: std::sync::Arc<Db>) {
    std::thread::spawn(move || loop {
        tick(&db);
        std::thread::sleep(std::time::Duration::from_secs(30));
    });
}

pub fn tick(db: &Db) {
    let mut conn = db.0.lock().unwrap();
    let now = now_ms();
    let paused = get_setting(&conn, "rulesPaused").map(|v| v == "true").unwrap_or(false);
    let interval_min: i64 = get_setting(&conn, "historyIntervalMin")
        .and_then(|v| v.parse().ok())
        .unwrap_or(5)
        .clamp(2, 60);

    // 1) замеры занятости
    let last_hist: i64 = conn
        .query_row("SELECT COALESCE(MAX(recordedAt),0) FROM DiskHistory", [], |r| r.get(0))
        .unwrap_or(0);
    if now - last_hist >= interval_min * 60_000 {
        for d in crate::disks::enumerate() {
            // у MTP-устройств нет надёжного замера занятости и SMART
            if d.kind == "portable" {
                continue;
            }
            let used = d.total_bytes - d.free_bytes;
            let life = d.drive_life.as_ref().and_then(|l| l.lifeLeftPercent);
            // SMART-счётчики для истории: наработка/запись из drive_life,
            // секторы 05/C5/C6 — из таблицы атрибутов (raw бывает «1 234 ч» — берём цифры)
            let sm = crate::smart::smart_for(&d.id);
            let dl = sm.drive_life.as_ref();
            let hours = dl.and_then(|l| l.powerOnHours);
            let tbw = dl.and_then(|l| l.tbwBytes);
            let attr_n = |id: i64| -> Option<i64> {
                sm.attrs.iter().find(|a| a.attrId == id).and_then(|a| {
                    let digits: String = a.raw.chars().filter(|c| c.is_ascii_digit()).collect();
                    digits.parse::<i64>().ok()
                })
            };
            let _ = conn.execute(
                "INSERT INTO DiskHistory(id,diskId,usedBytes,tempC,lifeP,powerOnH,realloc,pending,uncorrect,tbw,recordedAt) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![new_id(), d.id, used, d.temperature_c, life, hours, attr_n(5), attr_n(197), attr_n(198), tbw, now],
            );
        }
    }

    // 2) исполнение правил
    if !paused {
        let rules: Vec<(String, String, Option<String>, String, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<String>, Option<String>, Option<String>, Option<String>)> = conn
            .prepare(
                "SELECT id, name, diskId, triggerType, intervalHours, usagePercent, freeSpaceMb, lastRunAt, enabled, kind, diskIds, scheduleDays, scheduleTime FROM CleanupRule WHERE enabled=1",
            )
            .unwrap()
            .query_map([], |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?,
                ))
            })
            .unwrap()
            .flatten()
            .collect();

        for (id, name, disk_id, trig, interval_h, usage_pct, free_mb, last_run, _en, kind, disk_ids, days_json, time_s) in rules {
            let sched_days: Vec<i64> = serde_json::from_str(&days_json.unwrap_or_default()).unwrap_or_default();
            let due = match trig.as_str() {
                "schedule" => match parse_hm(&time_s.unwrap_or_default()) {
                    // режим «в HH:MM»: ближайший разрешённый слот после последнего запуска уже наступил
                    Some((h, m)) => next_occurrence(last_run.unwrap_or(0), h, m, &sched_days).is_some_and(|n| now >= n),
                    // интервальный режим: прошло N часов и день разрешён
                    None => {
                        (sched_days.is_empty() || sched_days.contains(&(weekday_of(now) as i64)))
                            && interval_h.map(|h| now - last_run.unwrap_or(0) >= h * 3_600_000).unwrap_or(false)
                    }
                },
                "usage" | "freespace" => {
                    // триггерные правила проверяем не чаще раза в час
                    now - last_run.unwrap_or(0) >= 3_600_000
                }
                _ => false,
            };
            if !due {
                continue;
            }
            // для правил «мусор» и «дубликаты» условие проверяется на каждом диске правила
            let kind = kind.unwrap_or_else(|| "files".into());
            let disk_ids = disk_ids.unwrap_or_default();
            if kind != "files" {
                let targets = crate::ops::rule_disks(&disk_ids);
                let fire = match trig.as_str() {
                    "usage" => targets.iter().any(|t| {
                        let usage = (t.total_bytes - t.free_bytes) as f64 * 100.0 / t.total_bytes.max(1) as f64;
                        usage_pct.map(|p| usage >= p as f64).unwrap_or(false)
                    }),
                    "freespace" => targets.iter().any(|t| free_mb.map(|m| t.free_bytes < m * 1024 * 1024).unwrap_or(false)),
                    _ => true,
                };
                if fire {
                    if let Some((freed, files)) = crate::ops::run_cleanup_rule(&conn, &id, "автоматически по правилу") {
                        log_event(
                            &conn,
                            "cleanup",
                            "success",
                            &format!("Правило «{name}»: освобождено {} ({} файлов)", crate::ops::gb_label(freed), files),
                            None,
                        );
                    }
                }
                continue;
            }
            // целевой диск правила (null = системный)
            let disks = crate::disks::enumerate();
            let target = disk_id
                .as_ref()
                .and_then(|id| disks.iter().find(|d| &d.id == id))
                .or_else(|| disks.iter().find(|d| d.is_system));
            let Some(t) = target else { continue };
            let usage = (t.total_bytes - t.free_bytes) as f64 * 100.0 / t.total_bytes.max(1) as f64;
            let fire = match trig.as_str() {
                "usage" => usage_pct.map(|p| usage >= p as f64).unwrap_or(false),
                "freespace" => free_mb.map(|m| t.free_bytes < m * 1024 * 1024).unwrap_or(false),
                _ => true,
            };
            if fire {
                if let Some((freed, files)) = crate::ops::run_cleanup_rule(&conn, &id, "автоматически по правилу") {
                    log_event(
                        &conn,
                        "cleanup",
                        "success",
                        &format!("Правило «{name}»: освобождено {} ({} файлов)", crate::ops::gb_label(freed), files),
                        None,
                    );
                }
            }
        }

        // 2б) правила архивации: тот же принцип расписания, что у очистки
        // (scheduleTime есть — запуск в HH:MM разрешённого дня; нет — каждые intervalHours часов)
        let archives: Vec<(String, String, i64, Option<i64>, Option<String>, Option<String>, Option<String>)> = conn
            .prepare("SELECT id, name, intervalHours, lastRunAt, scheduleDays, scheduleTime, triggerType FROM ArchiveRule WHERE enabled=1")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
            .unwrap()
            .flatten()
            .collect();
        for (id, _name, interval_h, last_run, days_json, time_s, trigger) in archives {
            // правила «при подключении» запускает клиент в пользовательской сессии
            // (он видит MTP-устройства и получает событие подключения)
            if trigger.as_deref() == Some("onconnect") {
                continue;
            }
            let sched_days: Vec<i64> = serde_json::from_str(&days_json.unwrap_or_default()).unwrap_or_default();
            let due = match parse_hm(&time_s.unwrap_or_default()) {
                Some((h, m)) => next_occurrence(last_run.unwrap_or(0), h, m, &sched_days).is_some_and(|n| now >= n),
                None => {
                    (sched_days.is_empty() || sched_days.contains(&(weekday_of(now) as i64)))
                        && now - last_run.unwrap_or(0) >= interval_h.max(1) * 3_600_000
                }
            };
            if due {
                // archive_run сам пишет событие в журнал и обновляет lastRunAt
                let _ = crate::ops::archive_run(&conn, &id);
            }
        }
    }

    // 3) удержание журнала
    let retention: i64 = get_setting(&conn, "logRetentionDays")
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    let last_ret: i64 = get_setting(&conn, "_lastRetention")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if now - last_ret > 600_000 {
        let _ = conn.execute(
            "DELETE FROM EventLog WHERE createdAt < ?1",
            params![now - retention * 86_400_000],
        );
        crate::db::set_setting(&conn, "_lastRetention", &now.to_string());
    }

    // 4) обрезка истории старше 35 дней
    let last_trim: i64 = get_setting(&conn, "_lastHistoryTrim")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if now - last_trim > 3_600_000 {
        let _ = conn.execute("DELETE FROM DiskHistory WHERE recordedAt < ?1", params![now - 35 * 86_400_000]);
        crate::db::set_setting(&conn, "_lastHistoryTrim", &now.to_string());
    }
}

// ─────────────── Расписание правил: дни недели и время ───────────────
// дни: 0=Пн..6=Вс (chrono num_days_from_monday); время: «ЧЧ:ММ» локальное.
// Пустой список дней = каждый день; пустое время = интервальный режим.

/// Разобрать «ЧЧ:ММ».
pub fn parse_hm(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    let h = h.trim().parse::<u32>().ok()?;
    let m = m.trim().parse::<u32>().ok()?;
    (h < 24 && m < 60).then_some((h, m))
}

/// День недели (0=Пн..6=Вс) для timestamp-мс в локальной зоне (7 — ошибка парса).
pub fn weekday_of(ms: i64) -> u32 {
    use chrono::{Datelike, TimeZone as _};
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|d| d.weekday().num_days_from_monday())
        .unwrap_or(7)
}

/// Ближайший слот «в HH:MM разрешённого дня» строго после `after` (локальное время).
pub fn next_occurrence(after: i64, hh: u32, mm: u32, days: &[i64]) -> Option<i64> {
    use chrono::{Datelike, Duration, TimeZone, Timelike};
    let mut d = chrono::Local.timestamp_millis_opt(after).single()?;
    d = d
        .with_hour(hh)
        .and_then(|d| d.with_minute(mm))
        .and_then(|d| d.with_second(0))
        .and_then(|d| d.with_nanosecond(0))?;
    for _ in 0..8 {
        let t = d.timestamp_millis();
        let wd = d.weekday().num_days_from_monday() as i64;
        if t > after && (days.is_empty() || days.contains(&wd)) {
            return Some(t);
        }
        d += Duration::hours(24);
    }
    None
}

/// Сдвинуть метку времени на ближайший разрешённый день (интервальный режим с днями).
pub fn advance_to_allowed_day(mut t: i64, days: &[i64]) -> i64 {
    if days.is_empty() {
        return t;
    }
    for _ in 0..8 {
        if days.contains(&(weekday_of(t) as i64)) {
            return t;
        }
        t += 24 * 3_600_000;
    }
    t
}
