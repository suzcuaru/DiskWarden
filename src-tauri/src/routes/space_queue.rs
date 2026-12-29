// Очередь удаления файлов/папок «Анализ места»: запросы не выполняются параллельно,
// а становятся в очередь и обрабатываются одним воркером по порядку. Очередь живёт
// на сервере — модалку анализа можно закрыть, удаление продолжится.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};

#[derive(Clone)]
struct Job {
    id: u64,
    disk_id: String,
    paths: Vec<String>,
    sizes: Vec<i64>,
    mode: String,
}

#[derive(Clone)]
struct Run {
    id: u64,
    disk_id: String,
    mode: String,
    total: usize,
    done: usize,
    deleted: i64,
    freed: i64,
    current: String,
    failed: Vec<String>,
    cancelled: bool,
}

#[derive(Clone)]
struct Last {
    id: u64,
    mode: String,
    deleted: i64,
    freed: i64,
    failed: Vec<String>,
    cancelled: bool,
}

static QUEUE: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static ACTIVE: Mutex<Option<Run>> = Mutex::new(None);
static LAST: Mutex<Option<Last>> = Mutex::new(None);
static CANCEL: AtomicBool = AtomicBool::new(false);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static WORKER: AtomicBool = AtomicBool::new(false);

fn base_name(p: &str) -> String {
    p.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(p)
        .to_string()
}

/// Поставить пути в очередь. Возвращает (id задачи, позиция в очереди: 0 — начнётся сейчас).
pub fn enqueue(disk_id: &str, paths: Vec<String>, sizes: Vec<i64>, mode: &str) -> (u64, usize) {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let job = Job { id, disk_id: disk_id.to_string(), paths, sizes, mode: mode.to_string() };
    let mut q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    q.push(job);
    let pos = q.len() - 1;
    drop(q);
    spawn_worker();
    (id, pos)
}

/// Воркер ровно один: живёт, пока в очереди есть задачи.
fn spawn_worker() {
    if WORKER.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| loop {
        let job = {
            let mut q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
            if q.is_empty() {
                break;
            }
            q.remove(0)
        };
        run_job(job);
    });
    WORKER.store(false, Ordering::SeqCst);
}

fn run_job(job: Job) {
    let total = job.paths.len();
    let mut run = Run {
        id: job.id,
        disk_id: job.disk_id.clone(),
        mode: job.mode.clone(),
        total,
        done: 0,
        deleted: 0,
        freed: 0,
        current: String::new(),
        failed: Vec::new(),
        cancelled: false,
    };
    CANCEL.store(false, Ordering::SeqCst);
    let mut deleted_items: Vec<(String, i64)> = Vec::new();
    {
        let mut a = ACTIVE.lock().unwrap_or_else(|p| p.into_inner());
        *a = Some(run.clone());
    }
    for (i, p) in job.paths.iter().enumerate() {
        if CANCEL.load(Ordering::SeqCst) {
            run.cancelled = true;
            break;
        }
        {
            let mut a = ACTIVE.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(a) = a.as_mut() {
                a.current = base_name(p);
                a.done = i;
            }
        }
        let size = job.sizes.get(i).copied().unwrap_or(0);
        let (ok, freed) = if job.mode == "permanent" {
            let (ok, freed, errs) = crate::ops::delete_paths_permanent(std::slice::from_ref(p));
            if !errs.is_empty() {
                let mut a = ACTIVE.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(a) = a.as_mut() {
                    a.failed.extend(errs);
                }
            }
            (ok > 0, freed.max(0))
        } else {
            let ok = crate::ops::recycle_paths(std::slice::from_ref(p));
            // freed для корзины — из кэша анализа (точный размер папки)
            let freed = if ok { size.max(0) } else { 0 };
            (ok, freed)
        };
        {
            let mut a = ACTIVE.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(a) = a.as_mut() {
                a.done = i + 1;
                if ok {
                    a.deleted += 1;
                    a.freed += freed;
                    deleted_items.push((p.clone(), freed));
                }
            }
        }
    }
    let cancelled = run.cancelled || CANCEL.load(Ordering::SeqCst);
    // снимок состояния для применений к кэшу/логу
    let snapshot = ACTIVE.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(a) = snapshot {
        run = a;
    }
    {
        let mut a = ACTIVE.lock().unwrap_or_else(|p| p.into_inner());
        *a = None;
    }
    CANCEL.store(false, Ordering::SeqCst);
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    *last = Some(Last {
        id: job.id,
        mode: job.mode.clone(),
        deleted: run.deleted,
        freed: run.freed,
        failed: run.failed.clone(),
        cancelled,
    });
    drop(last);
    // правим кэш анализа на месте (удалённые объекты исчезают из дерева)
    if run.deleted > 0 && !cancelled && run.failed.is_empty() {
        crate::routes::space::cache_apply_deletions(&job.disk_id, &deleted_items);
    }
    // журнал
    let conn = crate::db::open();
    let sev = if run.failed.is_empty() { "success" } else { "warning" };
    crate::db::log_event(
        &conn,
        "cleanup",
        sev,
        &format!(
            "Анализ места: удалено {} ({}) — {}{}",
            run.deleted,
            crate::ops::gb_label(run.freed),
            if job.mode == "permanent" { "навсегда" } else { "в корзину" },
            if cancelled { " · отменено пользователем" } else { "" }
        ),
        None,
    );
}

/// Состояние очереди для UI.
pub fn state_json() -> Value {
    let active = ACTIVE.lock().unwrap_or_else(|p| p.into_inner()).clone().map(|a| {
        json!({
            "jobId": a.id, "diskId": a.disk_id, "mode": a.mode,
            "total": a.total, "done": a.done, "deleted": a.deleted,
            "freedBytes": a.freed, "current": a.current,
            "failed": a.failed, "cancelled": a.cancelled,
        })
    });
    let pending: Vec<Value> = QUEUE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .map(|j| json!({ "jobId": j.id, "diskId": j.disk_id, "count": j.paths.len(), "bytes": j.sizes.iter().sum::<i64>(), "mode": j.mode }))
        .collect();
    let last = LAST.lock().unwrap_or_else(|p| p.into_inner()).clone().map(|l| {
        json!({ "jobId": l.id, "mode": l.mode, "deleted": l.deleted, "freedBytes": l.freed, "failed": l.failed, "cancelled": l.cancelled })
    });
    json!({
        "active": active,
        "pending": pending,
        "last": last,
        "cancelled": CANCEL.load(Ordering::SeqCst),
    })
}

/// Отменить всё: текущая задача прерывается на следующем файле, очередь очищается.
pub fn cancel_all() {
    QUEUE.lock().unwrap_or_else(|p| p.into_inner()).clear();
    CANCEL.store(true, Ordering::SeqCst);
}

// ───────────────────────── HTTP-обработчики ─────────────────────────
use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use super::SharedState;

#[derive(Deserialize)]
pub struct DeleteReq {
    #[serde(rename = "diskId")]
    disk_id: String,
    paths: Vec<String>,
    mode: Option<String>,
    sizes: Option<Vec<i64>>,
}

/// Поставить выделенное в очередь удаления. Ответ мгновенный — прогресс по /space/delete-state.
pub async fn api_space_delete(State(st): State<SharedState>, body: Option<Json<DeleteReq>>) -> Response {
    let Some(Json(body)) = body else { return super::bad("Ничего не выбрано") };
    let mode = body.mode.unwrap_or_else(|| "recycle".to_string());
    if body.paths.is_empty() {
        return super::bad("Ничего не выбрано");
    }
    for p in &body.paths {
        let pb = std::path::Path::new(p);
        if !pb.is_absolute() || p.chars().count() <= 3 || crate::routes::space::is_system_path_pub(p) {
            return super::bad("Недопустимый путь для удаления — системные папки удалять нельзя");
        }
    }
    // размеры: от клиента (снапшот выделения), иначе кэш анализа, иначе metadata
    let cached = crate::routes::space::cache_get(&body.disk_id);
    let sizes: Vec<i64> = body
        .sizes
        .clone()
        .unwrap_or_default()
        .into_iter()
        .chain(std::iter::repeat(0i64))
        .take(body.paths.len())
        .enumerate()
        .map(|(i, s)| {
            if s > 0 {
                return s;
            }
            let p = &body.paths[i];
            cached
                .as_ref()
                .and_then(|sc| sc.dirs.iter().find(|d| &d.p == p).map(|d| d.s))
                .unwrap_or_else(|| std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0))
        })
        .collect();
    let (id, pos) = enqueue(&body.disk_id, body.paths.clone(), sizes, &mode);
    {
        let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
        crate::db::log_event(&conn, "cleanup", "info", &format!("Анализ места: в очередь удаления — {} объектов ({})", body.paths.len(), if mode == "permanent" { "навсегда" } else { "в корзину" }), None);
    }
    Json(json!({ "queued": true, "jobId": id, "position": pos })).into_response()
}

/// Состояние очереди удаления (поллинг UI).
pub async fn api_space_delete_state() -> Response {
    Json(state_json()).into_response()
}

/// Отменить текущее удаление и очистить очередь.
pub async fn api_space_delete_cancel() -> Response {
    cancel_all();
    Json(json!({ "ok": true })).into_response()
}
