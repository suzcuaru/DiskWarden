// Журнал событий (/api/logs*): выборка с фильтрами, очистка, экспорт MD/JSON.

use crate::db;
use crate::dto::*;
use crate::ops;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;

use super::{SharedState, VERSION};
// ───────────────────────── /api/logs ─────────────────────────

pub(crate) async fn api_logs_get(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let from = q.get("from").and_then(|v| v.parse::<i64>().ok());
    let to = q.get("to").and_then(|v| v.parse::<i64>().ok());
    let category = q.get("category").filter(|s| s.as_str() != "all" && !s.is_empty());
    let severity = q.get("severity").filter(|s| s.as_str() != "all" && !s.is_empty());
    let search = q.get("q").filter(|s| !s.is_empty());
    let limit: i64 = q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(200).clamp(10, 500);

    let mut sql = String::from("SELECT id,category,severity,message,details,createdAt FROM EventLog WHERE 1=1");
    if from.is_some() {
        sql.push_str(" AND createdAt>=? ");
    }
    if to.is_some() {
        sql.push_str(" AND createdAt<=?");
    }
    if category.is_some() {
        sql.push_str(" AND category=?");
    }
    if severity.is_some() {
        sql.push_str(" AND severity=?");
    }
    if search.is_some() {
        sql.push_str(" AND message LIKE ?");
    }
    sql.push_str(" ORDER BY createdAt DESC LIMIT ?");
    sql = sql.replace("? ", "?");

    let mut stmt = conn.prepare(&sql).unwrap();
    let mut vals: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    if let Some(f) = from { vals.push(Box::new(f)); }
    if let Some(t) = to { vals.push(Box::new(t)); }
    if let Some(c) = category { vals.push(Box::new(c.clone())); }
    if let Some(s) = severity { vals.push(Box::new(s.clone())); }
    if let Some(s) = search { vals.push(Box::new(format!("%{s}%"))); }
    vals.push(Box::new(limit));

    let logs: Vec<LogDTO> = stmt
        .query_map(rusqlite::params_from_iter(vals.iter().map(|b| b.as_ref())), |r| {
            Ok(LogDTO {
                id: r.get(0)?,
                category: r.get(1)?,
                severity: r.get(2)?,
                message: r.get(3)?,
                details: r.get(4)?,
                createdAt: r.get(5)?,
            })
        })
        .unwrap()
        .flatten()
        .collect();
    let total = logs.len();
    Json(json!({ "logs": logs, "total": total })).into_response()
}

/// Дневные агрегаты журнала за календарный год (для годовой карты, включая
/// свёрнутые в EventLogDaily прошлогодние события, которых уже нет в EventLog).
pub(crate) async fn api_logs_daily(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
    use chrono::Datelike;
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let current = chrono::Local::now().year();
    let year = q
        .get("year")
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|y| (2000..=2100).contains(y))
        .unwrap_or(current);
    let (start_ms, _) = crate::maintenance::local_year_bounds(year);
    let (start_key, end_key) = crate::maintenance::local_year_day_bounds(year);
    let days: Vec<Value> = crate::maintenance::daily_events(&conn, start_ms)
        .into_iter()
        .filter(|(day, _)| *day >= start_key && *day < end_key)
        .map(|(day, (info, success, warning, error))| {
            json!({
                "day": day,
                "info": info,
                "success": success,
                "warning": warning,
                "error": error,
                "total": info + success + warning + error,
            })
        })
        .collect();
    Json(json!({ "year": year, "days": days })).into_response()
}

pub(crate) async fn api_logs_delete(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let deleted = conn.execute("DELETE FROM EventLog", []).unwrap_or(0) as i64;
    db::log_event(&conn, "system", "info", &format!("Журнал очищен вручную — удалено {deleted} записей"), None);
    Json(json!({ "ok": true, "deleted": deleted })).into_response()
}

pub(crate) async fn api_logs_export(State(st): State<SharedState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let format = q.get("format").map(|s| s.to_lowercase()).unwrap_or_else(|| "md".into());
    let from = q.get("from").and_then(|v| v.parse::<i64>().ok());
    let to = q.get("to").and_then(|v| v.parse::<i64>().ok());

    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let mut sql = String::from("SELECT createdAt,category,severity,message,details FROM EventLog WHERE 1=1");
    if from.is_some() {
        sql.push_str(" AND createdAt>=?");
    }
    if to.is_some() {
        sql.push_str(" AND createdAt<=?");
    }
    sql.push_str(" ORDER BY createdAt ASC");
    sql = sql.replace("? ", "?");

    let mut stmt = conn.prepare(&sql).unwrap();
    let mut vals: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    if let Some(f) = from { vals.push(Box::new(f)); }
    if let Some(t) = to { vals.push(Box::new(t)); }

    let rows: Vec<(i64, String, String, String, Option<String>)> = stmt
        .query_map(rusqlite::params_from_iter(vals.iter().map(|b| b.as_ref())), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .flatten()
        .collect();

    let stamp = chrono::Local::now().format("%Y-%m-%d-%H-%M-%S");
    if format == "json" {
        let events: Vec<Value> = rows
            .iter()
            .map(|(ts, cat, sev, msg, det)| {
                json!({
                    "createdAt": chrono::DateTime::<chrono::Utc>::from_timestamp_millis(*ts).map(|d| d.to_rfc3339()),
                    "category": cat, "severity": sev, "message": msg,
                    "details": det.as_deref().and_then(|d| serde_json::from_str::<Value>(d).ok()),
                })
            })
            .collect();
        let payload = json!({
            "exportedAt": chrono::Utc::now().to_rfc3339(),
            "app": "DiskWarden", "version": VERSION,
            "range": { "from": q.get("from"), "to": q.get("to") },
            "count": rows.len(), "events": events,
        });
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, "application/json; charset=utf-8".parse().unwrap());
        headers.insert(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"diskwarden-log-{stamp}.json\"").parse().unwrap(),
        );
        return (headers, serde_json::to_string_pretty(&payload).unwrap()).into_response();
    }

    let md_rows: Vec<(i64, String, String, String)> = rows
        .iter()
        .map(|(ts, c, s, m, _)| (*ts, c.clone(), s.clone(), m.clone()))
        .collect();
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "text/markdown; charset=utf-8".parse().unwrap());
    headers.insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"diskwarden-log-{stamp}.md\"").parse().unwrap(),
    );
    (headers, ops::logs_to_md(&md_rows)).into_response()
}
