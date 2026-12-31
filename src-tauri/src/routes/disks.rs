// Состояние приложения (/api/state), детали диска, текущая активность тома.

use crate::db;
use crate::dto::*;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::params;
use serde_json::json;
use std::collections::HashMap;

use super::dto::{db_size_bytes, disk_dto, find_disk, hist_row, letter_of, sparkline_for};
use super::{bad, not_found, SharedState, VERSION};

pub(crate) async fn api_state(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();

    // фактический порт сервера (db хранит только желаемый)
    let mut settings = db::get_settings(&conn);
    settings.webPortActual = st.port.load(std::sync::atomic::Ordering::SeqCst) as i64;
    let now = db::now_ms();

    let mut dtos: Vec<DiskDTO> = disks.iter().map(|d| disk_dto(&conn, d, sparkline_for(&conn, &d.id))).collect();
    let present_ids: Vec<String> = disks.iter().map(|d| d.id.clone()).collect();
    dtos.extend(super::dto::remembered_disks(&conn, &present_ids));

    let active_rules: i64 = conn
        .query_row("SELECT COUNT(*) FROM CleanupRule WHERE enabled=1", [], |r| r.get(0))
        .unwrap_or(0);
    let today_start = {
        let lt = chrono::Local::now();
        lt.date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|dt| dt.and_local_timezone(chrono::Local).unwrap().timestamp_millis())
            .unwrap_or(now - 86_400_000)
    };
    let logs_today: i64 = conn
        .query_row("SELECT COUNT(*) FROM EventLog WHERE createdAt>=?1", params![today_start], |r| r.get(0))
        .unwrap_or(0);

    // ближайший запуск по расписанию (с учётом дней недели и времени)
    let mut next_run_at: Option<i64> = None;
    let rules: Vec<(Option<i64>, Option<i64>, Option<String>, Option<String>)> = conn
        .prepare("SELECT intervalHours, lastRunAt, scheduleDays, scheduleTime FROM CleanupRule WHERE enabled=1 AND triggerType='schedule'")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .flatten()
        .collect();
    for (interval, last, days_json, time_s) in rules {
        let days: Vec<i64> = serde_json::from_str(&days_json.unwrap_or_default()).unwrap_or_default();
        let t = match crate::engine::parse_hm(&time_s.unwrap_or_default()) {
            Some((h, m)) => crate::engine::next_occurrence(now, h, m, &days),
            None => interval
                .map(|h| last.unwrap_or(0) + h * 3_600_000)
                .map(|t| crate::engine::advance_to_allowed_day(t.max(now), &days)),
        };
        if let Some(t) = t {
            next_run_at = Some(match next_run_at {
                None => t,
                Some(cur) => cur.min(t),
            });
        }
    }

    let indexed_files: i64 = conn
        .query_row("SELECT COALESCE(SUM(filesCount),0) FROM DiskIndex WHERE enabled=1", [], |r| r.get(0))
        .unwrap_or(0);
    let engine_started_at: i64 = db::get_setting(&conn, "engineStartedAt")
        .and_then(|v| v.parse().ok())
        .unwrap_or(st.started_at);

    let state = StateDTO {
        version: VERSION.to_string(),
        hostName: std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_default(),
        disks: dtos,
        settings,
        stats: EngineStats {
            disks: disks.len() as i64,
            localDisks: disks.iter().filter(|d| d.kind == "local").count() as i64,
            networkDisks: disks.iter().filter(|d| d.kind == "network").count() as i64,
            totalBytes: disks.iter().map(|d| d.total_bytes).sum(),
            freeBytes: disks.iter().map(|d| d.free_bytes).sum(),
            activeRules: active_rules,
            logsToday: logs_today,
            engineStartedAt: engine_started_at,
            nextRunAt: next_run_at,
            indexedFiles: indexed_files,
            dbSizeBytes: db_size_bytes(),
        },
    };
    Json(state).into_response()
}
// ───────────────────────── /api/disks/:id ─────────────────────────

pub(crate) async fn api_disk_details(State(st): State<SharedState>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let found = find_disk(&disks, &id).cloned();
    let range = q.get("range").map(|s| s.as_str()).unwrap_or("day");
    let req_year = q.get("year").and_then(|s| s.parse::<i32>().ok()).filter(|y| (2000..=2100).contains(y));
    let range_ms: i64 = match range {
        "hour" => 3_600_000,
        "week" => 7 * 24 * 3_600_000,
        "month" => 30 * 24 * 3_600_000,
        "year" => 365 * 24 * 3_600_000,
        _ => 24 * 3_600_000,
    };
    let max_points: usize = if range == "day" { 288 } else if range == "hour" { 120 } else { 400 };
    let now = db::now_ms();
    let hist: Vec<HistoryPoint> = conn
        .prepare("SELECT recordedAt, usedBytes, tempC, lifeP, powerOnH, realloc, pending, uncorrect, tbw FROM DiskHistory WHERE diskId=?1 AND recordedAt>=?2 ORDER BY recordedAt ASC")
        .unwrap()
        .query_map(params![found.as_ref().map(|d| d.id.clone()).unwrap_or_else(|| id.clone()), now - range_ms], hist_row)
        .unwrap()
        .flatten()
        .collect();
    let mut history: Vec<HistoryPoint> = Vec::new();
    if hist.len() > max_points {
        let step = (hist.len() + max_points - 1) / max_points;
        let mut i = 0;
        while i < hist.len() {
            history.push(hist[i].clone());
            i += step;
        }
        if let Some(last) = hist.last() {
            if history.last().map(|p| p.t) != Some(last.t) {
                history.push(last.clone());
            }
        }
    } else {
        history = hist;
    }
    // Год: отдаём суточные агрегаты (сырых точек за год может не быть — сжатие
    // базы сворачивает их в DiskHistoryDaily) — карта года наполняется данными.
    if range == "year" {
        let disk_id_str = found.as_ref().map(|d| d.id.clone()).unwrap_or_else(|| id.clone());
        let year = req_year.unwrap_or_else(|| {
            use chrono::Datelike;
            chrono::Local::now().year()
        });
        let (start_ms, _) = crate::maintenance::local_year_bounds(year);
        let (start_key, end_key) = crate::maintenance::local_year_day_bounds(year);
        history = crate::maintenance::daily_history(&conn, &disk_id_str, start_ms)
            .into_iter()
            .filter(|(day, _)| *day >= start_key && *day < end_key)
            .map(|(_, d)| HistoryPoint {
                t: d.day,
                used: d.used_max,
                tempC: d.temp_max,
                lifeP: d.life_p,
                powerOnH: d.power_on_h,
                realloc: d.realloc,
                pending: d.pending,
                uncorrect: d.uncorrect,
                tbw: d.tbw,
            })
            .collect();
    }

    let details = match found {
        Some(d) => DiskDetailsDTO {
            disk: disk_dto(&conn, &d, sparkline_for(&conn, &d.id)),
            smart: letter_of(&d.target)
                .map(|l| crate::smart::smart_for(&l).attrs)
                .unwrap_or_default(),
            history,
        },
        None => match super::dto::remembered_disk(&conn, &id) {
            Some(dto) => {
                let did = dto.id.clone();
                let mut history: Vec<HistoryPoint> = conn
                    .prepare("SELECT recordedAt, usedBytes, tempC, lifeP, powerOnH, realloc, pending, uncorrect, tbw FROM DiskHistory WHERE diskId=?1 ORDER BY recordedAt DESC LIMIT 288")
                    .unwrap()
                    .query_map(params![did], hist_row)
                    .unwrap()
                    .flatten()
                    .collect();
                history.reverse();
                DiskDetailsDTO { disk: dto, smart: Vec::new(), history }
            }
            None => return not_found("Диск не найден"),
        },
    };
    Json(details).into_response()
}
/// Текущая скорость чтения/записи тома (живой график во вкладке диска).
pub(crate) async fn api_disk_activity(Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let d = crate::disks::enumerate().into_iter().find(|d| d.id == id);
    let Some(d) = d else {
        return not_found("Диск не найден");
    };
    if d.kind != "local" {
        return (StatusCode::OK, Json(json!({ "points": [] }))).into_response();
    }
    // since (мс) — только новые точки: график опрашивает службу каждую секунду
    let since = q.get("since").and_then(|s| s.parse::<i64>().ok());
    let points = crate::activity::points_since(&d.code.to_uppercase(), since);
    (StatusCode::OK, Json(json!({ "points": points }))).into_response()
}

/// Плотные точки температуры из сэмплера активности (последние сутки) —
/// график температуры вкладки диска («привязать температуру к нагрузке»).
pub(crate) async fn api_disk_temps(Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let d = crate::disks::enumerate().into_iter().find(|d| d.id == id);
    let Some(d) = d else {
        return not_found("Диск не найден");
    };
    if d.kind != "local" {
        return (StatusCode::OK, Json(json!({ "points": [] }))).into_response();
    }
    let since = q.get("since").and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let points = crate::activity::temps_since(&d.code.to_uppercase(), since);
    (StatusCode::OK, Json(json!({ "points": points }))).into_response()
}

/// Аналитика диска по дням: занятость, температура, ресурс SMART и события
/// журнала за месяц / квартал / год / всё время (данные — история и дневные
/// итоги, см. maintenance.rs).
pub(crate) async fn api_disk_analytics(State(st): State<SharedState>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let days: i64 = match q.get("period").map(String::as_str) {
        Some("quarter") => 91,
        Some("year") => 365,
        Some("all") => 0,
        _ => 30,
    };
    let since = if days > 0 { db::now_ms() - days * 86_400_000 } else { 0 };
    let disk_id = id.clone();
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let hist = crate::maintenance::daily_history(&conn, &disk_id, since);
    let ev = crate::maintenance::daily_events(&conn, since);
    drop(conn);
    let mut out: Vec<serde_json::Value> = Vec::new();
    for (day, mut row) in hist {
        if let Some((i, s, w, e)) = ev.get(&day) {
            row.info = *i;
            row.success = *s;
            row.warning = *w;
            row.error = *e;
        }
        out.push(serde_json::to_value(row).unwrap_or(serde_json::Value::Null));
    }
    Json(json!({ "period": q.get("period").cloned().unwrap_or_else(|| "month".into()), "days": out })).into_response()
}

/// Удалить запомненное (скрытое/отключённое) устройство и его историю.
pub async fn api_disk_remembered_delete(body: Option<Json<serde_json::Value>>) -> Response {
    let Some(Json(v)) = body else { return bad("нет данных"); };
    let Some(id) = v.get("id").and_then(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return bad("укажите id устройства");
    };
    let conn = db::open();
    for sql in [
        "DELETE FROM RememberedDisk WHERE diskId=?1",
        "DELETE FROM DiskHistory WHERE diskId=?1",
        "DELETE FROM DiskHistoryDaily WHERE diskId=?1",
        "DELETE FROM SpaceCache WHERE diskId=?1",
    ] {
        let _ = conn.execute(sql, params![id.as_str()]);
    }
    Json(json!({"ok": true})).into_response()
}
