// Автоматический фоновый анализ места.
// Политика (настройки, всё редактируется в UI):
//  - autoAnalysisEnabled — включён ли авто-анализ (по умолчанию выключен);
//  - autoAnalysisMinChangeGb — триггер НЕ по расписанию, а по крупным
//    изменениям объёма: если свободное место на диске изменилось с последнего
//    сохранённого анализа больше чем на N ГБ — диск становится в очередь;
//  - autoAnalysisMaxLoadPercent — «бережный» режим: анализ идёт с duty-cycle
//    (пауза после каждого 150-мс витка обхода) и в ОДИН поток, чтобы нагрузка
//    не превышала заданный процент одного ядра (важно для слабых ПК).
// Диски обрабатываются строго ПО ОЧЕРЕДИ, одним воркером — никогда «все сразу».
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// Очередь дисков на фоновый анализ (id дисков, без повторов).
static QUEUE: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
/// Идёт ли сейчас фоновый анализ (один воркер — одного флага достаточно).
static WORKER_BUSY: AtomicBool = AtomicBool::new(false);
/// Живой ли воркер-поток.
static WORKER_UP: AtomicBool = AtomicBool::new(false);

fn queue() -> &'static Mutex<Vec<String>> {
    QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

/// Поставить диск в очередь (без повторов); запустить воркер, если не жив.
pub fn enqueue(disk_id: &str) {
    {
        let mut q = queue().lock().unwrap_or_else(|p| p.into_inner());
        if q.iter().any(|x| x == disk_id) {
            return;
        }
        q.push(disk_id.to_string());
    }
    spawn_worker_once();
}

/// Снимок состояния очереди (для диагностики/журнала).
pub fn snapshot() -> (Vec<String>, bool) {
    (
        queue().lock().unwrap_or_else(|p| p.into_inner()).clone(),
        WORKER_BUSY.load(Ordering::Relaxed),
    )
}

fn spawn_worker_once() {
    if WORKER_UP.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::Builder::new()
        .name("space-auto".into())
        .spawn(|| loop {
            let next = {
                let mut q = queue().lock().unwrap_or_else(|p| p.into_inner());
                if q.is_empty() {
                    WORKER_BUSY.store(false, Ordering::Relaxed);
                    // засыпаем до следующего enqueue: маркер WORKER_UP оставляем,
                    // поток завершается — его перезапустит enqueue
                    WORKER_UP.store(false, Ordering::Relaxed);
                    break;
                }
                q.remove(0)
            };
            WORKER_BUSY.store(true, Ordering::Relaxed);
            run_one(&next);
        })
        .ok();
}

/// Фоновый анализ одного диска: бережный (один поток + duty-cycle по настройке).
fn run_one(disk_id: &str) {
    let Some(disk) = crate::disks::enumerate().into_iter().find(|d| d.id == disk_id) else {
        return;
    };
    if disk.total_bytes <= 0 || crate::routes::space::refresh_running_pub(&disk.id) {
        return;
    }
    if disk.kind == "network" {
        // вся логика в службе: к сетевому тому подключаемся сохранёнными данными
        let _ = crate::netcreds::ensure_connection(&disk.target);
    }
    let conn = crate::db::open();
    let pct = crate::db::get_settings(&conn).auto_analysis_max_load_percent;
    drop(conn);
    // duty-cycle: работа 150 мс → пауза, чтобы суммарная нагрузка ≈ pct% одного ядра
    let pct = pct.clamp(2, 50);
    let throttle_ms = ((150u64.saturating_mul(100) / pct as u64).saturating_sub(150)).min(10_000);
    let scan = crate::ops::space::scan_space_throttled(&disk, throttle_ms, 1);
    crate::routes::space::cache_store(&scan);
    crate::db::log_event(
        &crate::db::open(),
        "space",
        "info",
        &format!(
            "Фоновый анализ места: {} — {} файлов, занято {} ГБ ({} % CPU, {} поток)",
            disk.target,
            scan.files,
            (disk.total_bytes - disk.free_bytes) / (1 << 30),
            pct,
            1
        ),
        None,
    );
}

/// Тик триггера: вызвать из фонового цикла движка (раз в 10 минут).
/// Сравнивает текущее свободное место каждого диска с сохранённым в кэше
/// анализа; при изменении ≥ autoAnalysisMinChangeGb — диск в очередь.
pub fn auto_analysis_check() {
    let conn = crate::db::open();
    let s = crate::db::get_settings(&conn);
    drop(conn);
    if !s.auto_analysis_enabled {
        return;
    }
    let threshold = s.auto_analysis_min_change_gb.saturating_mul(1 << 30) as i64;
    for d in crate::disks::enumerate() {
        if d.total_bytes <= 0 || d.target.is_empty() {
            continue;
        }
        let Some((_, cached_free)) = crate::routes::space::cache_meta_get(&d.id) else {
            continue; // анализа ещё не было — авто-анализ не стартуем (пусть будет первый ручной)
        };
        if cached_free <= 0 {
            continue;
        }
        let delta = (d.free_bytes - cached_free).abs();
        if delta >= threshold && !crate::routes::space::refresh_running_pub(&d.id) {
            enqueue(&d.id);
            let (q, busy) = snapshot();
            let _ = (q, busy);
            crate::db::log_event(
                &crate::db::open(),
                "space",
                "info",
                &format!(
                    "Объём диска {} изменился на {} ГБ — запущен фоновый авто-анализ",
                    d.target,
                    delta / (1 << 30)
                ),
                None,
            );
        }
    }
}
