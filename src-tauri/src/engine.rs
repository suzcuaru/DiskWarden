// Фоновый движок: замеры занятости каждые historyIntervalMin, исполнение
// правил по расписанию/триггерам, удержание журнала и истории.
use crate::db::{get_setting, log_event, new_id, now_ms, Db};
use rusqlite::params;
use std::sync::Arc;

pub fn spawn(db: std::sync::Arc<Db>) {
    let db_clone = Arc::clone(&db);
    std::thread::spawn(move || loop {
        // паника в витке не должна останавливать движок: она попадает в panic.log
        // (хук в init_core), замок базы восстанавливается, следующий виток — как обычно
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(&db_clone)));
        std::thread::sleep(std::time::Duration::from_secs(30));
    });
    // авто-проверка обновлений (настройка autoUpdateCheck, по умолчанию вкл.):
    // опрашиваем настройку раз в 10 минут, сама проверка кэшируется на час
    let db_clone2 = Arc::clone(&db);
    std::thread::spawn(move || loop {
        let on = db_clone2
            .0
            .lock()
            .map(|c| crate::db::get_setting(&c, "autoUpdateCheck").map(|v| v != "false").unwrap_or(true))
            .unwrap_or(true);
        if on {
            let _ = crate::update::check_latest(false);
        }
        std::thread::sleep(std::time::Duration::from_secs(600));
    });
    // авто-анализ места (настройка autoAnalysisEnabled): раз в 10 минут
    // сравниваем свободное место дисков с последним сохранённым анализом;
    // при изменении ≥ autoAnalysisMinChangeGb — диск в очередь фонового
    // анализа (один воркер, duty-cycle по autoAnalysisMaxLoadPercent)
    let db_clone3 = Arc::clone(&db);
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(600));
        let on = db_clone3
            .0
            .lock()
            .map(|c| crate::db::get_settings(&c).auto_analysis_enabled)
            .unwrap_or(false);
        if on {
            crate::ops::space_auto::auto_analysis_check();
        }
    });
}

/// Структура правила очистки (вместо 13-элементного кортежа)
#[derive(Debug, Clone)]
pub struct CleanupRule {
    pub id: String,
    pub name: String,
    pub disk_id: Option<String>,
    pub trigger_type: String,
    pub interval_hours: Option<i64>,
    pub usage_percent: Option<i64>,
    pub free_space_mb: Option<i64>,
    pub last_run_at: Option<i64>,
    pub kind: Option<String>,
    pub disk_ids: Option<String>,
    pub schedule_days: Option<String>,
    pub schedule_time: Option<String>,
}

pub fn tick(db: &Db) {
    let mut conn = db.0.lock().unwrap_or_else(|p| p.into_inner());
    let now = now_ms();
    let paused = get_setting(&conn, "rulesPaused").map(|v| v == "true").unwrap_or(false);

    // запоминаем все увиденные диски (включая флешки и MTP), чтобы показывать их после отключения
    let seen = crate::disks::enumerate();
    crate::routes::dto::remember_disks(&conn, &seen, now);
    tick_occupancy(&mut conn, now);

    if !paused {
        tick_cleanup_rules(&mut conn, now);
        tick_archive_rules(&mut conn, now);
    }

    tick_retention(&mut conn, now);
    tick_compaction(&mut conn, now);
    tick_backup(&mut conn, now);
}

/// 1) Замеры занятости: каждые historyIntervalMin минут
fn tick_occupancy(conn: &mut rusqlite::Connection, now: i64) {
    // без открытого приложения служба проверяет диски реже (экономный режим)
    let online = crate::presence::client_online();
    let interval_min: i64 = get_setting(conn, if online { "historyIntervalMin" } else { "serviceIdleHistoryMin" })
        .and_then(|v| v.parse().ok())
        .filter(|v| *v > 0)
        .unwrap_or(if online { 5 } else { 15 })
        .clamp(2, 180);

    let last_hist: i64 = conn
        .query_row("SELECT COALESCE(MAX(recordedAt),0) FROM DiskHistory", [], |r| r.get(0))
        .unwrap_or(0);

    if now - last_hist < interval_min * 60_000 {
        return;
    }

    for d in crate::disks::enumerate() {
        if d.kind == "portable" {
            continue;
        }
        record_disk_history(conn, &d, now);
    }
}

/// Записать историю диска
fn record_disk_history(conn: &mut rusqlite::Connection, d: &crate::dto::RealDisk, now: i64) {
    let used = d.total_bytes - d.free_bytes;
    let life = d.drive_life.as_ref().and_then(|l| l.lifeLeftPercent);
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

/// 2) Исполнение правил очистки
fn tick_cleanup_rules(conn: &mut rusqlite::Connection, now: i64) {
    let rules = fetch_cleanup_rules(conn);
    for rule in rules {
        if !is_rule_due(&rule, now) {
            continue;
        }
        execute_cleanup_rule(conn, &rule, now);
    }
}

/// Fetch cleanup rules from DB
fn fetch_cleanup_rules(conn: &rusqlite::Connection) -> Vec<CleanupRule> {
    conn
        .prepare(
            "SELECT id, name, diskId, triggerType, intervalHours, usagePercent, freeSpaceMb, lastRunAt, enabled, kind, diskIds, scheduleDays, scheduleTime FROM CleanupRule WHERE enabled=1",
        )
        .unwrap()
        .query_map([], |r| {
            Ok(CleanupRule {
                id: r.get(0)?,
                name: r.get(1)?,
                disk_id: r.get(2)?,
                trigger_type: r.get(3)?,
                interval_hours: r.get(4)?,
                usage_percent: r.get(5)?,
                free_space_mb: r.get(6)?,
                last_run_at: r.get(7)?,
                kind: r.get(9)?,
                disk_ids: r.get(10)?,
                schedule_days: r.get(11)?,
                schedule_time: r.get(12)?,
            })
        })
        .unwrap()
        .flatten()
        .collect()
}

/// Проверить, пора ли запускать правило
fn is_rule_due(rule: &CleanupRule, now: i64) -> bool {
    let sched_days: Vec<i64> = serde_json::from_str(rule.schedule_days.as_deref().unwrap_or_default()).unwrap_or_default();

    match rule.trigger_type.as_str() {
        "schedule" => {
            match parse_hm(rule.schedule_time.as_deref().unwrap_or_default()) {
                Some((h, m)) => next_occurrence(rule.last_run_at.unwrap_or(0), h, m, &sched_days)
                    .is_some_and(|n| now >= n),
                None => {
                    (sched_days.is_empty() || sched_days.contains(&(weekday_of(now) as i64)))
                        && rule.interval_hours
                            .map(|h| now - rule.last_run_at.unwrap_or(0) >= h * 3_600_000)
                            .unwrap_or(false)
                }
            }
        }
        "usage" | "freespace" => now - rule.last_run_at.unwrap_or(0) >= 3_600_000,
        _ => false,
    }
}

/// Выполнить правило очистки
fn execute_cleanup_rule(conn: &mut rusqlite::Connection, rule: &CleanupRule, now: i64) {
    let kind = rule.kind.as_deref().unwrap_or("files");
    let disk_ids = rule.disk_ids.as_deref().unwrap_or_default();

    let rule_path: String = conn
        .query_row("SELECT path FROM CleanupRule WHERE id=?1", [&rule.id], |r| r.get(0))
        .unwrap_or_default();
    let path_network = crate::disks::is_network_path(&rule_path);

    if kind != "files" {
        let targets = crate::ops::rule_disks(&disk_ids);
        let network = targets.iter().any(|t| t.kind == "network");
        let fire = match rule.trigger_type.as_str() {
            "usage" => targets.iter().any(|t| {
                let usage = (t.total_bytes - t.free_bytes) as f64 * 100.0 / t.total_bytes.max(1) as f64;
                rule.usage_percent.map(|p| usage >= p as f64).unwrap_or(false)
            }),
            "freespace" => targets
                .iter()
                .any(|t| rule.free_space_mb.map(|m| t.free_bytes < m * 1024 * 1024).unwrap_or(false)),
            _ => true,
        };
        if fire {
            if network || path_network {
                // Вся логика в службе: к сетевому пути подключаемся сохранёнными данными
                let _ = crate::netcreds::ensure_connection(&rule_path);
                let _ = crate::ops::run_cleanup_rule(conn, &rule.id, "автоматически по правилу (сетевой путь)");
                let _ = conn.execute("UPDATE CleanupRule SET lastRunAt=?1 WHERE id=?2", rusqlite::params![now, rule.id]);
                return;
            }
            // Запись в журнал делает сам run_cleanup_rule (одна подробная запись);
            // раньше здесь дублировали второй короткой — убрали (п.2 задачи).
            let _ = crate::ops::run_cleanup_rule(conn, &rule.id, "автоматически по правилу");
                    crate::notify::rule_run(&format!("DiskWarden: правило «{}» выполнено", rule.name), "автоматически по правилу");
        }
        return;
    }

    // Целевой диск правила (null = системный)
    let disks = crate::disks::enumerate();
    let target = rule
        .disk_id
        .as_ref()
        .and_then(|id| disks.iter().find(|d| &d.id == id))
        .or_else(|| disks.iter().find(|d| d.is_system));

    let Some(t) = target else { return };
    let usage = (t.total_bytes - t.free_bytes) as f64 * 100.0 / t.total_bytes.max(1) as f64;

    let fire = match rule.trigger_type.as_str() {
        "usage" => rule.usage_percent.map(|p| usage >= p as f64).unwrap_or(false),
        "freespace" => rule.free_space_mb.map(|m| t.free_bytes < m * 1024 * 1024).unwrap_or(false),
        _ => true,
    };

    if fire {
        if t.kind == "network" || path_network {
            let _ = crate::netcreds::ensure_connection(&rule_path);
            let _ = crate::ops::run_cleanup_rule(conn, &rule.id, "автоматически по правилу (сетевой путь)");
            let _ = conn.execute("UPDATE CleanupRule SET lastRunAt=?1 WHERE id=?2", rusqlite::params![now, rule.id]);
            return;
        }
        // Одна запись в журнал — внутри run_cleanup_rule (см. первый вариант выше).
        let _ = crate::ops::run_cleanup_rule(conn, &rule.id, "автоматически по правилу");
                    crate::notify::rule_run(&format!("DiskWarden: правило «{}» выполнено", rule.name), "автоматически по правилу");
    }
}

/// 2б) Правила архивации
fn tick_archive_rules(conn: &mut rusqlite::Connection, now: i64) {
    let archives: Vec<(String, String, i64, Option<i64>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, i64, String, String)> = conn
        .prepare("SELECT id, name, intervalHours, lastRunAt, scheduleDays, scheduleTime, triggerType, sourcePath, targetPath, COALESCE(quietStart,''), COALESCE(quietEnd,''), COALESCE(versioning,0), COALESCE(versionSource,''), COALESCE(versionTrigger,'schedule') FROM ArchiveRule WHERE enabled=1")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?, r.get(13)?)))
        .unwrap()
        .flatten()
        .collect();

    for (id, _name, interval_h, last_run, days_json, time_s, trigger, source_path, target_path, quiet_start, quiet_end, versioning, version_source, version_trigger) in archives {
        if trigger.as_deref() == Some("onconnect") {
            continue;
        }
        // тихие часы: внутри окна правило не запускается автоматически
        if in_quiet(now, &quiet_start.unwrap_or_default(), &quiet_end.unwrap_or_default()) {
            continue;
        }
        // версионирование-режим: отдельный триггер «при изменении файлов» (опрос раз в 60 с)
        let versioning_mode = versioning != 0 && !version_source.trim().is_empty();
        let due = if versioning_mode && version_trigger == "change" {
            let key = format!("_vsnScan_{id}");
            let last_scan: i64 = crate::db::get_setting(conn, &key).and_then(|v| v.parse().ok()).unwrap_or(0);
            if now - last_scan >= 60_000 {
                let _ = crate::db::set_setting(conn, &key, &now.to_string());
                true
            } else {
                false
            }
        } else {
            let sched_days: Vec<i64> = serde_json::from_str(&days_json.unwrap_or_default()).unwrap_or_default();
            match parse_hm(&time_s.unwrap_or_default()) {
                Some((h, m)) => next_occurrence(last_run.unwrap_or(0), h, m, &sched_days).is_some_and(|n| now >= n),
                None => {
                    (sched_days.is_empty() || sched_days.contains(&(weekday_of(now) as i64)))
                        && now - last_run.unwrap_or(0) >= interval_h.max(1) * 3_600_000
                }
            }
        };
        if due {
            let scan_path = if versioning_mode { version_source.clone() } else { String::new() };
            let net_path = if scan_path.is_empty() { source_path.unwrap_or_default() } else { scan_path.clone() };
            let net = crate::disks::is_network_path(&net_path)
                || (!versioning_mode && crate::disks::is_network_path(&target_path.unwrap_or_default()));
            if net {
                // Вся логика в службе: подключаемся к сетевому пути сохранёнными данными
                let _ = crate::netcreds::ensure_connection(&net_path);
                let _ = crate::ops::archive_run(conn, &id);
                crate::notify::rule_run(&format!("DiskWarden: правило архивации «{}» выполнено", id), "автоматически по правилу");
            } else {
                let _ = crate::ops::archive_run(conn, &id);
                crate::notify::rule_run(&format!("DiskWarden: правило архивации «{}» выполнено", id), "автоматически по правилу");
            }
        }
    }
}

/// Тихие часы «HH:MM»–«HH:MM»: сейчас внутри окна? Пустые/некорректные — нет.
/// Окно через полночь (23:00–07:00) тоже работает.
fn in_quiet(now: i64, start: &str, end: &str) -> bool {
    let (Some((sh, sm)), Some((eh, em))) = (parse_hm(start), parse_hm(end)) else {
        return false;
    };
    use chrono::{TimeZone as _, Timelike as _};
    let Some(dt) = chrono::Local.timestamp_millis_opt(now).single() else {
        return false;
    };
    let cur = dt.hour() * 60 + dt.minute();
    let s = sh * 60 + sm;
    let e = eh * 60 + em;
    if s == e {
        return false;
    }
    if s < e {
        cur >= s && cur < e
    } else {
        cur >= s || cur < e
    }
}

/// 3) Удержание журнала и суммаризация истории — раз в час
fn tick_retention(conn: &mut rusqlite::Connection, now: i64) {
    let last_ret: i64 = get_setting(conn, "_lastRetention")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    if now - last_ret > 3_600_000 {
        let _ = crate::maintenance::summarize(conn, now);
        crate::db::set_setting(conn, "_lastRetention", &now.to_string());
    }
}

/// 5) Автосжатие: база доросла до порога
fn tick_compaction(conn: &mut rusqlite::Connection, now: i64) {
    let last_compact: i64 = get_setting(conn, "_lastAutoCompact")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    if get_setting(conn, "dbCompactAuto").map(|v| v != "false").unwrap_or(true)
        && now - last_compact > 6 * 3_600_000
    {
        let limit: i64 = get_setting(conn, "dbCompactMb")
            .and_then(|v| v.parse().ok())
            .unwrap_or(200)
            .clamp(10, 1_000_000);

        if crate::db_size_bytes() >= limit * 1_048_576 {
            let (before, after, h, l) = crate::maintenance::compact(conn, now).unwrap_or((0, 0, 0, 0));
            crate::db::set_setting(conn, "_lastAutoCompact", &now.to_string());
            // Пересоздаём соединение для логирования (compact делает VACUUM)
            let new_conn = crate::db::open();
            log_event(
                &new_conn,
                "system",
                "success",
                &format!(
                    "База сжата автоматически: {} → {} (свёрнуто замеров: {h}, событий: {l})",
                    crate::ops::gb_label(before),
                    crate::ops::gb_label(after)
                ),
                None,
            );
        }
    }
}

/// 6) Резервная копия по расписанию
fn tick_backup(conn: &mut rusqlite::Connection, now: i64) {
    if get_setting(conn, "backupAuto").map(|v| v != "false").unwrap_or(true) {
        let (h, m) = parse_hm(&get_setting(conn, "backupTime").unwrap_or_else(|| "03:00".into())).unwrap_or((3, 0));
        let day: i64 = get_setting(conn, "backupDay").and_then(|v| v.parse().ok()).unwrap_or(6);
        let weekly = get_setting(conn, "backupFreq").map(|v| v == "weekly").unwrap_or(false);
        let days: Vec<i64> = if weekly { vec![day.clamp(0, 6)] } else { Vec::new() };
        let last: i64 = crate::maintenance::last_backup_at()
            .or_else(|| get_setting(conn, "_lastBackupAt").and_then(|v| v.parse().ok()))
            .unwrap_or(0);

        let due = next_occurrence(last, h, m, &days).is_some_and(|n| now >= n);
        if due {
            let keep: usize = get_setting(conn, "backupKeep")
                .and_then(|v| v.parse().ok())
                .unwrap_or(7)
                .clamp(1, 60) as usize;

            match crate::maintenance::create_backup(conn, keep) {
                Ok(b) => {
                    crate::db::set_setting(conn, "_lastBackupAt", &now.to_string());
                    log_event(
                        conn,
                        "system",
                        "success",
                        &format!("Резервная копия создана автоматически: {}", b.name),
                        None,
                    );
                }
                Err(e) => log_event(
                    conn,
                    "system",
                    "warning",
                    &format!("Не удалось создать резервную копию: {e}"),
                    None,
                ),
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;

    #[test]
    fn test_parse_hm() {
        assert_eq!(parse_hm("03:00"), Some((3, 0)));
        assert_eq!(parse_hm("23:59"), Some((23, 59)));
        assert_eq!(parse_hm("24:00"), None); // invalid hour
        assert_eq!(parse_hm("12:60"), None); // invalid minute
        assert_eq!(parse_hm("invalid"), None);
    }

    #[test]
    fn test_weekday_of() {
        // 2024-01-01 is Monday (weekday 0)
        let monday = 1704067200000; // 2024-01-01 00:00:00 UTC
        assert!(weekday_of(monday) <= 6); // valid weekday
    }

    #[test]
    fn test_next_occurrence() {
        // Test with empty days (every day)
        let after = 1704067200000; // 2024-01-01 00:00:00
        let result = next_occurrence(after, 3, 0, &[]);
        assert!(result.is_some());

        // Test with specific days
        let result = next_occurrence(after, 3, 0, &[0, 1, 2]); // Mon, Tue, Wed
        assert!(result.is_some());
    }

    #[test]
    fn test_advance_to_allowed_day() {
        let t = 1704067200000;
        // Empty days - return same
        assert_eq!(advance_to_allowed_day(t, &[]), t);

        // Specific days - should advance
        let result = advance_to_allowed_day(t, &[0, 1, 2]);
        assert!(result >= t);
    }

    #[test]
    fn test_next_occurrence_strictly_after() {
        use chrono::{TimeZone, Timelike};
        let now = crate::db::now_ms();
        // пустые дни: ближайший слот строго после now, с заданным ЧЧ:ММ
        let r = next_occurrence(now, 23, 59, &[]).unwrap();
        assert!(r > now);
        let dt = chrono::Local.timestamp_millis_opt(r).single().unwrap();
        assert_eq!(dt.hour(), 23);
        assert_eq!(dt.minute(), 59);
        // фильтр дней: слот попадает в разрешённый день недели
        let wd = weekday_of(now) as i64;
        let r2 = next_occurrence(now, 0, 0, &[wd]).unwrap();
        assert!(r2 > now);
        assert_eq!(weekday_of(r2) as i64, wd);
        // день через 3 дня после сегодняшнего — всегда находится в пределах цикла
        let r3 = next_occurrence(now, 12, 0, &[ (weekday_of(now) as i64 + 3) % 7 ]);
        assert!(r3.is_some());
    }

    #[test]
    fn test_is_rule_due() {
        use chrono::{TimeZone, Timelike};
        let now = crate::db::now_ms();
        let mk = |trigger: &str, sched_time: Option<String>, interval: Option<i64>, last: Option<i64>, days: &str| CleanupRule {
            id: "r".into(),
            name: "n".into(),
            disk_id: None,
            trigger_type: trigger.into(),
            interval_hours: interval,
            usage_percent: None,
            free_space_mb: None,
            last_run_at: last,
            kind: Some("files".into()),
            disk_ids: Some("[]".into()),
            schedule_days: Some(days.into()),
            schedule_time: sched_time,
        };
        // schedule + время: слот давно прошёл → пора
        assert!(is_rule_due(&mk("schedule", Some("03:00".into()), None, Some(0), "[]"), now));
        // schedule + время: слот через 2 часа → не пора (детерминировано при любом часе)
        let plus = chrono::Local.timestamp_millis_opt(now + 2 * 3_600_000).single().unwrap();
        let t = format!("{:02}:{:02}", plus.hour(), plus.minute());
        assert!(!is_rule_due(&mk("schedule", Some(t), None, Some(now - 3_600_000), "[]"), now));
        // schedule интервальный: прошёл интервал → пора; не прошёл → не пора
        assert!(is_rule_due(&mk("schedule", None, Some(1), Some(now - 2 * 3_600_000), "[]"), now));
        assert!(!is_rule_due(&mk("schedule", None, Some(1), Some(now - 30 * 60_000), "[]"), now));
        // schedule без интервала → никогда
        assert!(!is_rule_due(&mk("schedule", None, None, Some(now), "[]"), now));
        // фильтр дней: сегодняшний день разрешён / запрещён
        let wd = weekday_of(now) as i64;
        let wd_next = (wd + 1) % 7;
        assert!(is_rule_due(&mk("schedule", None, Some(1), Some(now - 2 * 3_600_000), &format!("[{wd}]")), now));
        assert!(!is_rule_due(&mk("schedule", None, Some(1), Some(now - 2 * 3_600_000), &format!("[{wd_next}]")), now));
        // usage/freespace: прошёл час → пора; только что ran → не пора
        assert!(is_rule_due(&mk("usage", None, None, Some(now - 2 * 3_600_000), "[]"), now));
        assert!(!is_rule_due(&mk("freespace", None, None, Some(now), "[]"), now));
        // неизвестный триггер → false
        assert!(!is_rule_due(&mk("bogus", None, None, Some(0), "[]"), now));
    }

    #[test]
    fn test_tick_integration() {
        use crate::db::Db;
        let dir = testkit::tmp_dir("engine-tick");
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE DiskHistory (id TEXT PRIMARY KEY, diskId TEXT, usedBytes INTEGER, tempC INTEGER, lifeP INTEGER, powerOnH INTEGER, realloc INTEGER, pending INTEGER, uncorrect INTEGER, tbw INTEGER, recordedAt INTEGER);
             CREATE TABLE CleanupRule (id TEXT PRIMARY KEY, name TEXT NOT NULL, diskId TEXT, path TEXT NOT NULL, fileTypes TEXT NOT NULL DEFAULT '*', olderThanDays INTEGER, triggerType TEXT NOT NULL DEFAULT 'schedule', intervalHours INTEGER, usagePercent INTEGER, freeSpaceMb INTEGER, includeSubfolders INTEGER NOT NULL DEFAULT 1, deleteEmptyFolders INTEGER NOT NULL DEFAULT 0, enabled INTEGER NOT NULL DEFAULT 1, lastRunAt INTEGER, lastRunResult TEXT, createdAt INTEGER NOT NULL, scheduleDays TEXT NOT NULL DEFAULT '[]', scheduleTime TEXT, kind TEXT NOT NULL DEFAULT 'files', diskIds TEXT NOT NULL DEFAULT '[]', junkCategories TEXT NOT NULL DEFAULT '[]');
             CREATE TABLE ArchiveRule (id TEXT PRIMARY KEY, name TEXT NOT NULL, sourcePath TEXT, targetPath TEXT, fileTypes TEXT, dateSource TEXT, intervalHours INTEGER, lastRunAt INTEGER, lastRunResult TEXT, scheduleDays TEXT, scheduleTime TEXT, triggerType TEXT, originalAction TEXT, enabled INTEGER NOT NULL DEFAULT 1, createdAt INTEGER NOT NULL, structure TEXT NOT NULL DEFAULT 'ymd', archiveName TEXT NOT NULL DEFAULT '', zipLevel INTEGER NOT NULL DEFAULT 6, retentionMode TEXT NOT NULL DEFAULT 'none', retentionValue INTEGER NOT NULL DEFAULT 0, compressFormat TEXT NOT NULL DEFAULT 'zip', quietStart TEXT NOT NULL DEFAULT '', quietEnd TEXT NOT NULL DEFAULT '', minFreeMB INTEGER NOT NULL DEFAULT 0, versioning INTEGER NOT NULL DEFAULT 0, versionKeepMode TEXT NOT NULL DEFAULT 'count', versionKeepValue INTEGER NOT NULL DEFAULT 10, versionSource TEXT NOT NULL DEFAULT '', versionTrigger TEXT NOT NULL DEFAULT 'schedule');
             CREATE TABLE EventLog (id TEXT PRIMARY KEY, category TEXT NOT NULL, severity TEXT NOT NULL, message TEXT NOT NULL, details TEXT, createdAt INTEGER NOT NULL);
             CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .unwrap();
        // отключаем тяжёлые/деструктивные ветки: бэкап, автосжатие, удержание
        crate::db::set_setting(&conn, "backupAuto", "false");
        crate::db::set_setting(&conn, "dbCompactAuto", "false");
        crate::db::set_setting(&conn, "_lastRetention", &crate::db::now_ms().to_string());

        // правило kind=files на временном каталоге: .tmp удалится, .txt останется
        std::fs::write(dir.join("old.tmp"), vec![1u8; 10]).unwrap();
        std::fs::write(dir.join("keep.txt"), vec![2u8; 10]).unwrap();
        conn.execute(
            "INSERT INTO CleanupRule (id,name,diskId,path,fileTypes,olderThanDays,triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,deleteEmptyFolders,enabled,lastRunAt,lastRunResult,createdAt,scheduleDays,scheduleTime,kind,diskIds,junkCategories)
             VALUES ('tick-rule','тик',NULL,?1,'*.tmp',NULL,'schedule',1,NULL,NULL,1,0,1,NULL,NULL,?2,'[]',NULL,'files','[]','[]')",
            rusqlite::params![dir.to_string_lossy(), crate::db::now_ms()],
        )
        .unwrap();

        let db = Db(std::sync::Mutex::new(conn));
        tick(&db);

        let c = db.0.lock().unwrap();
        // правило отработало: файл удалён, результат и событие записаны
        assert!(!dir.join("old.tmp").exists());
        assert!(dir.join("keep.txt").exists());
        let result: String = c
            .query_row("SELECT lastRunResult FROM CleanupRule WHERE id='tick-rule'", [], |r| r.get(0))
            .unwrap();
        assert!(result.contains("удалено 1 файлов"));
        // и run_cleanup_rule, и execute_cleanup_rule пишут события → строк может быть две
        let rows: Vec<(String, String)> = c
            .prepare("SELECT severity, message FROM EventLog WHERE category='cleanup'")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .flatten()
            .collect();
        assert!(!rows.is_empty());
        assert!(rows.iter().any(|(sev, msg)| sev == "success" && msg.contains("тик")));
        // замеры занятости: по строке на каждый не-портативный диск
        let hist: i64 = c.query_row("SELECT COUNT(*) FROM DiskHistory", [], |r| r.get(0)).unwrap();
        let expected = crate::disks::enumerate().iter().filter(|d| d.kind != "portable").count();
        assert_eq!(hist as usize, expected);
    }
}