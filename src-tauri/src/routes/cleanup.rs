// Очистка мусора (/api/cleanup/*) и правила очистки (/api/rules*).

use crate::db;
use crate::dto::*;
use crate::ops;
use axum::extract::{Path, Query, State};
use std::collections::HashMap;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::params;
use serde_json::{json, Value};

use super::dto::{junk_path_label, junk_targets, json_list, rule_dto, selected_disks, RULE_COLS};
use super::{bad, err, not_found, SharedState};
// ───────────────────────── /api/cleanup/* ─────────────────────────

/// Справочник категорий мусора (для конструктора правил).
pub(crate) async fn api_junk_categories() -> Response {
    let list: Vec<serde_json::Value> = crate::ops::CATEGORIES
        .iter()
        .map(|c| json!({ "id": c.id, "label": c.label, "networkOnly": c.network_only, "path": c.path_label }))
        .collect();
    Json(list).into_response()
}

pub(crate) async fn api_cleanup_scan(State(_st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    // scope «system» — только системные категории (том Windows/профиль, загрузки);
    // scope «disks» — умный поиск мусора НА выбранных дисках (крупное/старое/известное)
    let scope = body.get("scope").and_then(|v| v.as_str()).unwrap_or("system").to_string();
    // id задачи для живого прогресса (опрос /api/cleanup/progress?id=…)
    let job = body.get("jobId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let mark = |done: i64, total: i64, files: i64, bytes: i64, label: &str| {
        if !job.is_empty() {
            ops::cleanup_progress_set(&job, done, total, files, bytes, label);
        }
    };
    // scope «system» не требует diskIds: диски перечисляются внутри обработчика
    let sel = if scope == "system" {
        Vec::new()
    } else {
        match selected_disks(&body) {
            Ok(v) => v,
            Err(r) => return r,
        }
    };

    if scope == "disks" {
        let t0 = std::time::Instant::now();
        let locals: Vec<&RealDisk> = sel.iter().filter(|d| d.kind == "local").collect();
        let n_net = ops::CATEGORIES.iter().filter(|c| c.network_only).count() as i64;
        // флаг из окна диска: корзины выбранных локальных томов отдельными категориями
        let local_categories = body.get("localCategories").and_then(|v| v.as_bool()).unwrap_or(false);
        let n_recycle = if local_categories { locals.len() as i64 } else { 0 };
        let total = (locals.len() as i64 + n_net + n_recycle).max(1);
        let job_opt: Option<String> = if job.is_empty() { None } else { Some(job.clone()) };
        let mut junk: Vec<serde_json::Value> = Vec::new();
        let mut net_results: Vec<JunkCategoryResult> = Vec::new();
        let (mut files_acc, mut bytes_acc) = (0i64, 0i64);
        for (idx, d) in locals.iter().enumerate() {
            mark(idx as i64, total, files_acc, bytes_acc, &d.code);
            let d2 = (*d).clone();
            let tj = job_opt.clone();
            if let Ok(j) = tokio::task::spawn_blocking(move || ops::scan_disk_junk(&d2, tj.as_deref())).await {
                files_acc += j.big.len() as i64 + j.old.len() as i64 + j.known.len() as i64;
                bytes_acc += j.big_bytes + j.old_bytes + j.known_bytes;
                junk.push(serde_json::to_value(&j).unwrap_or(json!({})));
            }
            mark(idx as i64 + 1, total, files_acc, bytes_acc, &d.code);
        }
        let mut done = locals.len() as i64;
        // корзина каждого выбранного локального диска — отдельной строкой: окно диска
        // показывает мусор ИМЕННО этого тома (его корзину), а не корзину системы
        if local_categories {
            for d in locals.iter() {
                let rlabel = format!("Корзина {}", d.code.to_uppercase());
                mark(done, total, files_acc, bytes_acc, &rlabel);
                let d2 = (*d).clone();
                let tj = job_opt.clone();
                let rl2 = rlabel.clone();
                let scan = ops::scan_category_progress("recycle-bin", &[d2], tj.as_deref(), &rl2);
                files_acc += scan.files_found;
                bytes_acc += scan.bytes;
                net_results.push(JunkCategoryResult {
                    categoryId: "recycle-bin".into(),
                    label: rlabel,
                    path: junk_path_label("$Recycle.Bin", &scan.paths),
                    filesFound: scan.files_found,
                    bytes: scan.bytes,
                    samples: scan.samples.clone(),
                    available: scan.available,
                    note: None,
                });
                done += 1;
                mark(done, total, files_acc, bytes_acc, &d.code);
            }
        }
        // сетевые диски: их категории мусора считаются как раньше
        for (idx, c) in ops::CATEGORIES.iter().filter(|c| c.network_only).enumerate() {
            mark(done + idx as i64, total, files_acc, bytes_acc, c.label);
            let targets: Vec<RealDisk> = sel.iter().filter(|d| d.kind == "network").cloned().collect();
            let scan = ops::scan_category_progress(c.id, &targets, job_opt.as_deref(), c.label);
            files_acc += scan.files_found;
            bytes_acc += scan.bytes;
            net_results.push(JunkCategoryResult {
                categoryId: c.id.to_string(),
                label: c.label.to_string(),
                path: junk_path_label(c.path_label, &scan.paths),
                filesFound: scan.files_found,
                bytes: scan.bytes,
                samples: scan.samples.clone(),
                available: scan.available,
                note: if scan.available { Some("Сетевой ресурс: удаление выполняется по SMB/NFS".into()) } else { scan.note.clone() },
            });
            mark(done + idx as i64 + 1, total, files_acc, bytes_acc, c.label);
        }
        mark(total, total, files_acc, bytes_acc, "");
        return Json(json!({
            "scope": "disks",
            "junk": junk,
            "categories": net_results,
            "diskIds": sel.iter().map(|d| d.id.clone()).collect::<Vec<_>>(),
            "durationMs": t0.elapsed().as_millis() as i64,
        }))
        .into_response();
    }

    // системный мусор: все локальные тома (корзина собирается со всех, остальные
    // категории сами фильтруются по тому профиля/Windows в category_roots)
    let sel = crate::disks::enumerate().into_iter().filter(|d| d.kind == "local").collect::<Vec<_>>();

    let t0 = std::time::Instant::now();
    // только применимые к выбранным томам категории — иначе пропуски ломали шаги/процент
    let applicable: Vec<(&ops::CategoryDef, Vec<RealDisk>)> = ops::CATEGORIES
        .iter()
        .filter_map(|c| {
            let targets = junk_targets(c.id, &sel);
            if targets.is_empty() { None } else { Some((c, targets)) }
        })
        .collect();
    let total = (applicable.len() as i64).max(1);
    let job_opt: Option<String> = if job.is_empty() { None } else { Some(job.clone()) };
    let mut results: Vec<JunkCategoryResult> = Vec::new();
    let (mut files_acc, mut bytes_acc) = (0i64, 0i64);
    for (k, (c, targets)) in applicable.iter().enumerate() {
        mark(k as i64, total, files_acc, bytes_acc, c.label);
        // обход directories — блокирующая работа: в отдельном потоке, иначе
        // один долгий скан забивает воркер рантайма и весь UI ждёт ответа
        let cat_id = c.id.to_string();
        let targets2 = targets.clone();
        let tj = job_opt.clone();
        let label = c.label.to_string();
        let scan = match tokio::task::spawn_blocking(move || ops::scan_category_progress(&cat_id, &targets2, tj.as_deref(), &label)).await {
            Ok(s) => s,
            Err(_) => {
                mark(k as i64 + 1, total, files_acc, bytes_acc, c.label);
                continue;
            }
        };
        files_acc += scan.files_found;
        bytes_acc += scan.bytes;
        mark(k as i64 + 1, total, files_acc, bytes_acc, c.label);
        let path_label = junk_path_label(c.path_label, &scan.paths);
        results.push(JunkCategoryResult {
            categoryId: c.id.to_string(),
            label: c.label.to_string(),
            path: path_label.clone(),
            filesFound: scan.files_found,
            bytes: scan.bytes,
            samples: if scan.samples.is_empty() { c.label_samples_placeholder(&path_label) } else { scan.samples },
            available: scan.available,
            note: {
                let mut note = if scan.available { None } else { scan.note.clone() };
                if targets.iter().any(|d| d.kind == "network") && note.is_none() {
                    note = Some("Сетевой ресурс: удаление выполняется по SMB/NFS".into());
                }
                note
            },
        });
    }

    mark(total, total, files_acc, bytes_acc, "");
    Json(json!({
        "scope": "system",
        "diskIds": sel.iter().map(|d| d.id.clone()).collect::<Vec<_>>(),
        "diskId": sel.first().map(|d| d.id.clone()),
        "diskKind": sel.first().map(|d| d.kind.clone()),
        "scannedAt": db::now_ms(),
        "durationMs": t0.elapsed().as_millis() as i64,
        "latencyMs": sel.iter().find(|d| d.kind == "network").map(|d| d.latency_ms).unwrap_or(0.0),
        "categories": results,
    }))
    .into_response()
}

/// Живой прогресс проверки/очистки по id задачи (опрос фронта ~400 мс).
pub(crate) async fn api_cleanup_progress(Query(q): Query<HashMap<String, String>>) -> Response {
    let id = q.get("id").cloned().unwrap_or_default();
    match ops::cleanup_progress_get(&id) {
        Some(p) => Json(serde_json::to_value(&p).unwrap_or(json!({}))).into_response(),
        None => Json(json!({ "done": true })).into_response(),
    }
}

impl ops::CategoryDef {
    pub fn label_samples_placeholder(&self, path_label: &str) -> Vec<String> {
        // реальные образцы недоступны (пусто/нет доступа) — не выдумываем пути
        let _ = path_label;
        Vec::new()
    }
}

pub(crate) async fn api_cleanup_run(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let categories: Vec<String> = body
        .get("categories")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if categories.is_empty() {
        return bad("Укажите категории");
    }
    let sel = match selected_disks(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };

    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let job = body.get("jobId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let mark = |done: i64, files: i64, bytes: i64, label: &str| {
        if !job.is_empty() {
            ops::cleanup_progress_set(&job, done, categories.len() as i64, files, bytes, label);
        }
    };
    let mut freed_total = 0i64;
    let mut files_total = 0i64;
    let mut failed_total = 0i64;
    let mut freed_by_cat = Vec::new();
    // разбивка по дискам накопленно по всем категориям: код → (файлы, байты, не удалось)
    let mut per_disk: Vec<(String, i64, i64, i64)> = Vec::new();
    // примеры удалённых файлов (общие, уникальные, до 12)
    let mut samples: Vec<String> = Vec::new();
    let _total_steps = categories.len() as i64;
    for (k, id) in categories.iter().enumerate() {
        let targets = junk_targets(id, &sel);
        mark(k as i64, files_total, freed_total, "");
        let mut cat_files = 0i64;
        let mut cat_bytes = 0i64;
        let mut cat_failed = 0i64;
        let mut cat_by_disk: Vec<String> = Vec::new();
        // по каждому диску отдельно — чтобы в журнал легла разбивка «что и на каком диске»
        for d in &targets {
            let out = ops::clean_category(id, std::slice::from_ref(d));
            cat_files += out.files;
            cat_bytes += out.bytes;
            cat_failed += out.failed;
            for s in out.samples {
                if samples.len() < 12 {
                    if !samples.contains(&s) {
                        samples.push(s);
                    }
                }
            }
            if out.files > 0 || out.failed > 0 {
                cat_by_disk.push(format!("{}: {} ({})", d.code, ops::gb_label(out.bytes), out.files));
            }
            let entry = per_disk.iter_mut().find(|(code, _, _, _)| *code == d.code);
            match entry {
                Some((_code, f, b, fl)) => {
                    *f += out.files;
                    *b += out.bytes;
                    *fl += out.failed;
                }
                None => per_disk.push((d.code.clone(), out.files, out.bytes, out.failed)),
            }
        }
        if cat_bytes > 0 || cat_failed > 0 {
            let extra = if cat_failed > 0 { format!(", не удалось удалить {cat_failed} (заняты или нет доступа)") } else { String::new() };
            let sev = if cat_bytes > 0 { "success" } else { "warning" };
            let where_ = if cat_by_disk.is_empty() { String::new() } else { format!(" — {}", cat_by_disk.join(", ")) };
            db::log_event(
                &conn,
                "cleanup",
                sev,
                &format!(
                    "{}: удалено {cat_files} файлов, освобождено {}{}{}",
                    ops::category(id).map(|c| c.label).unwrap_or(id.as_str()),
                    ops::gb_label(cat_bytes),
                    extra,
                    where_
                ),
                None,
            );
        }
        let label = ops::category(id).map(|c| c.label).unwrap_or(id.as_str()).to_string();
        freed_total += cat_bytes;
        files_total += cat_files;
        failed_total += cat_failed;
        freed_by_cat.push(json!({ "id": id, "label": label, "bytes": cat_bytes, "files": cat_files, "filesFailed": cat_failed }));
        mark(k as i64 + 1, files_total, freed_total, &label);
    }
    let scope = sel.iter().map(|d| d.target.clone()).collect::<Vec<_>>().join(", ");
    let failed_suffix = if failed_total > 0 { format!(", не удалось удалить {failed_total} (заняты или нет доступа)") } else { String::new() };
    let (sev_total, summary) = if freed_total == 0 && files_total == 0 {
        ("info", format!("Очистка {scope}: нечего очищать — уже чисто"))
    } else {
        ("success", format!("Очистка {scope} завершена: всего освобождено {} ({files_total} файлов{})", ops::gb_label(freed_total), failed_suffix))
    };
    // подробности: итог + разбивка по дискам и категориям + примеры файлов
    let details = json!({
        "freedBytes": freed_total,
        "files": files_total,
        "failed": failed_total,
        "disks": per_disk.iter().map(|(code, f, b, fl)| json!({ "code": code, "files": f, "bytes": b, "failed": fl })).collect::<Vec<_>>(),
        "categories": freed_by_cat,
        "samples": samples,
    });
    db::log_event(
        &conn,
        "cleanup",
        sev_total,
        &summary,
        Some(&serde_json::to_string(&details).unwrap_or_default()),
    );
    Json(json!({
        "freedBytes": freed_total,
        "filesTotal": files_total,
        "filesFailed": failed_total,
        "categories": freed_by_cat,
        "transport": if sel.iter().any(|d| d.kind == "network") { "SMB" } else { "локально" },
    }))
    .into_response()
}

pub(crate) async fn api_cleanup_quick(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let sys = disks.iter().find(|d| d.is_system).cloned();
    let (freed, tasks) = ops::quick_cleanup(&conn, sys.as_ref());
    Json(json!({
        "freedBytes": freed,
        "tasks": tasks.iter().map(|(l, b)| json!({ "label": l, "bytes": b })).collect::<Vec<_>>(),
    }))
    .into_response()
}
pub(crate) async fn api_rules_get(State(st): State<SharedState>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let disks = crate::disks::enumerate();
    let list: Vec<CleanupRuleDTO> = conn
        .prepare(&format!("SELECT {RULE_COLS} FROM CleanupRule ORDER BY createdAt ASC"))
        .unwrap()
        .query_map([], |r| rule_dto(&disks, r))
        .unwrap()
        .flatten()
        .collect();
    Json(list).into_response()
}

pub(crate) async fn api_rules_post(State(st): State<SharedState>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let name = body.get("name").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    // виды правил: "files" — файлы в папке; "junk" — системный мусор; "duplicates" — отчёт о дубликатах
    let kind = body.get("kind").and_then(|v| v.as_str()).unwrap_or("files").to_string();
    let kind = if ["files", "junk", "duplicates"].contains(&kind.as_str()) { kind } else { "files".to_string() };
    // для мусора и дубликатов папка не нужна
    let path: Option<String> = body.get("path").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let path = if kind == "files" { path } else { Some("*".to_string()) };
    let (Some(name), Some(path)) = (name, path) else {
        return bad("Укажите название и путь");
    };
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let id = db::new_id();
    let s = |k: &str, d: &str| body.get(k).and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| d.to_string());
    let opt_num = |k: &str| -> Option<i64> {
        match body.get(k) {
            Some(Value::Null) => None,
            Some(v) => v.as_f64().map(|f| f as i64),
            None => None,
        }
    };
    let disk_ids = json_list(&body, "diskIds");
    let junk_categories = json_list(&body, "junkCategories");
    // расписание: дни недели (0=Пн..6=Вс) и время «ЧЧ:ММ» (пусто — интервальный режим)
    let days: Vec<i64> = body
        .get("scheduleDays")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_i64()).filter(|d| (0..7).contains(d)).collect())
        .unwrap_or_default();
    let sched_days = serde_json::to_string(&days).unwrap_or_else(|_| "[]".into());
    let sched_time = body
        .get("scheduleTime")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && crate::engine::parse_hm(s).is_some())
        .map(String::from);
    // встроенная архивация удаляемых файлов
    let archive_enabled = body.get("archiveEnabled").and_then(|v| v.as_bool()).unwrap_or(false);
    let archive_path = body.get("archivePath").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    // колонка NOT NULL DEFAULT '' — пустая строка вместо NULL
    let archive_path = if archive_enabled { archive_path.unwrap_or_default() } else { String::new() };
    let archive_format = body.get("archiveFormat").and_then(|v| v.as_str()).filter(|s| *s == "zip" || *s == "copy").unwrap_or("zip").to_string();
    let archive_level = body.get("archiveLevel").and_then(|v| v.as_i64()).filter(|n| (0..=9).contains(n)).unwrap_or(6);
    let archive_keep = body.get("archiveKeep").and_then(|v| v.as_i64()).filter(|n| *n >= 0).unwrap_or(5);
    if let Err(e) = conn.execute(
        "INSERT INTO CleanupRule(id,name,diskId,path,fileTypes,olderThanDays,triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,deleteEmptyFolders,enabled,createdAt,kind,diskIds,junkCategories,scheduleDays,scheduleTime,archiveRuleId,archiveEnabled,archivePath,archiveFormat,archiveLevel,archiveKeep)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)",
        params![
            id, name,
            body.get("diskId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()),
            path,
            s("fileTypes", "*"),
            opt_num("olderThanDays"),
            s("triggerType", "schedule"),
            opt_num("intervalHours"),
            opt_num("usagePercent"),
            opt_num("freeSpaceMb"),
            body.get("includeSubfolders").and_then(|v| v.as_bool()).unwrap_or(true),
            body.get("deleteEmptyFolders").and_then(|v| v.as_bool()).unwrap_or(false),
            body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
            db::now_ms(),
            kind,
            disk_ids,
            junk_categories,
            sched_days,
            sched_time,
            body.get("archiveRuleId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()),
            archive_enabled,
            archive_path,
            archive_format,
            archive_level,
            archive_keep,
        ],
    ) {
        return err(&format!("Не удалось создать правило: {e}"), StatusCode::INTERNAL_SERVER_ERROR);
    }
    db::log_event(&conn, "system", "info", &format!("Создано правило очистки «{name}» → {path}"), None);
    let disks = crate::disks::enumerate();
    match conn.query_row(&format!("SELECT {RULE_COLS} FROM CleanupRule WHERE id=?1"), [&id], |r| rule_dto(&disks, r)) {
        Ok(dto) => Json(dto).into_response(),
        Err(e) => err(&format!("Не удалось создать правило: {e}"), StatusCode::INTERNAL_SERVER_ERROR),
    }
}

pub(crate) async fn api_rule_put(State(st): State<SharedState>, Path(id): Path<String>, body: Option<Json<Value>>) -> Response {
    let Json(body) = body.unwrap_or(Json(json!({})));
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let exists: bool = conn.query_row("SELECT 1 FROM CleanupRule WHERE id=?1", [&id], |_| Ok(true)).unwrap_or(false);
    if !exists {
        return not_found("Правило не найдено");
    }
    let mut sets: Vec<String> = Vec::new();
    let mut vals: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    let add = |sets: &mut Vec<String>, vals: &mut Vec<Box<dyn rusqlite::types::ToSql>>, col: &str, v: Box<dyn rusqlite::types::ToSql>| {
        sets.push(format!("{col}=?{}", vals.len() + 1));
        vals.push(v);
    };
    if let Some(v) = body.get("name").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "name", Box::new(v.trim().to_string()));
    }
    if let Some(v) = body.get("diskId") {
        let d: Option<String> = v.as_str().filter(|s| !s.is_empty()).map(String::from);
        add(&mut sets, &mut vals, "diskId", Box::new(d));
    }
    // архив-правило перед очисткой (""/null — сбросить)
    if let Some(v) = body.get("archiveRuleId") {
        let d: Option<String> = v.as_str().filter(|s| !s.is_empty()).map(String::from);
        add(&mut sets, &mut vals, "archiveRuleId", Box::new(d));
    }
    if let Some(v) = body.get("archiveEnabled").and_then(|v| v.as_bool()) {
        add(&mut sets, &mut vals, "archiveEnabled", Box::new(v));
    }
    if let Some(v) = body.get("archivePath") {
        let p = v.as_str().map(str::trim).unwrap_or("");
        add(&mut sets, &mut vals, "archivePath", Box::new(p.to_string()));
    }
    if let Some(v) = body.get("archiveFormat").and_then(|v| v.as_str()) {
        let f = if v == "copy" { "copy" } else { "zip" };
        add(&mut sets, &mut vals, "archiveFormat", Box::new(f.to_string()));
    }
    if let Some(v) = body.get("archiveLevel").and_then(|v| v.as_i64()) {
        add(&mut sets, &mut vals, "archiveLevel", Box::new(v.clamp(0, 9)));
    }
    if let Some(v) = body.get("archiveKeep").and_then(|v| v.as_i64()) {
        add(&mut sets, &mut vals, "archiveKeep", Box::new(v.max(0)));
    }
    if let Some(v) = body.get("path").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "path", Box::new(v.trim().to_string()));
    }
    if let Some(v) = body.get("kind").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "kind", Box::new(v.to_string()));
    }
    if body.get("diskIds").is_some() {
        add(&mut sets, &mut vals, "diskIds", Box::new(json_list(&body, "diskIds")));
    }
    if body.get("junkCategories").is_some() {
        add(&mut sets, &mut vals, "junkCategories", Box::new(json_list(&body, "junkCategories")));
    }
    // расписание: дни недели и время («»/null — по интервалу)
    if let Some(v) = body.get("scheduleDays") {
        let days: Vec<i64> = v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).filter(|d| (0..7).contains(d)).collect()).unwrap_or_default();
        add(&mut sets, &mut vals, "scheduleDays", Box::new(serde_json::to_string(&days).unwrap_or_else(|_| "[]".into())));
    }
    if let Some(v) = body.get("scheduleTime") {
        let s = v.as_str().unwrap_or("").trim();
        let s = if s.is_empty() || crate::engine::parse_hm(s).is_some() { s.to_string() } else { String::new() };
        add(&mut sets, &mut vals, "scheduleTime", Box::new(s));
    }
    if let Some(v) = body.get("fileTypes").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "fileTypes", Box::new(if v.trim().is_empty() { "*".into() } else { v.trim().to_string() }));
    }
    for (col, key) in [("olderThanDays", "olderThanDays"), ("intervalHours", "intervalHours"), ("usagePercent", "usagePercent"), ("freeSpaceMb", "freeSpaceMb")] {
        if let Some(v) = body.get(key) {
            let n: Option<i64> = v.as_f64().map(|f| f as i64);
            add(&mut sets, &mut vals, col, Box::new(n));
        }
    }
    if let Some(v) = body.get("triggerType").and_then(|v| v.as_str()) {
        add(&mut sets, &mut vals, "triggerType", Box::new(v.to_string()));
    }
    if let Some(v) = body.get("includeSubfolders").and_then(|v| v.as_bool()) {
        add(&mut sets, &mut vals, "includeSubfolders", Box::new(v));
    }
    if let Some(v) = body.get("deleteEmptyFolders").and_then(|v| v.as_bool()) {
        add(&mut sets, &mut vals, "deleteEmptyFolders", Box::new(v));
    }
    if let Some(v) = body.get("enabled").and_then(|v| v.as_bool()) {
        add(&mut sets, &mut vals, "enabled", Box::new(v));
    }
    if !sets.is_empty() {
        let sql = format!("UPDATE CleanupRule SET {} WHERE id=?", sets.join(","));
        vals.push(Box::new(id.clone()));
        if let Err(e) = conn.execute(&sql, rusqlite::params_from_iter(vals.iter().map(|b| b.as_ref()))) {
            return err(&format!("Не удалось сохранить правило: {e}"), StatusCode::INTERNAL_SERVER_ERROR);
        }
    }
    Json(json!({ "ok": true, "id": id })).into_response()
}

pub(crate) async fn api_rule_delete(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let name: Option<String> = conn.query_row("SELECT name FROM CleanupRule WHERE id=?1", [&id], |r| r.get(0)).ok();
    let Some(name) = name else {
        return not_found("Правило не найдено");
    };
    let _ = conn.execute("DELETE FROM CleanupRule WHERE id=?1", [&id]);
    db::log_event(&conn, "system", "warning", &format!("Удалено правило очистки «{name}»"), None);
    Json(json!({ "ok": true })).into_response()
}

pub(crate) async fn api_rule_run(State(st): State<SharedState>, Path(id): Path<String>) -> Response {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let meta: Option<(Option<String>, String)> = conn
        .query_row("SELECT diskId, path FROM CleanupRule WHERE id=?1", [&id], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok();
    let Some((disk_id, path)) = meta else {
        return not_found("Правило не найдено");
    };
    let disks = crate::disks::enumerate();
    let net_disk = disk_id.as_deref().map(|d| disks.iter().any(|x| x.id == d && x.kind == "network")).unwrap_or(false);
    if net_disk || crate::disks::is_network_path(&path) {
        // Вся логика — в службе: к сетевому пути подключаемся сохранёнными
        // учётными данными (netcreds), клиент больше не выполняет задания.
        let _ = crate::netcreds::ensure_connection(&path);
    }
    match ops::run_cleanup_rule(&conn, &id, "вручную из панели") {
        Some((freed, files)) => Json(json!({ "ok": true, "freedBytes": freed, "filesDeleted": files })).into_response(),
        None => not_found("Правило не найдено"),
    }
}
