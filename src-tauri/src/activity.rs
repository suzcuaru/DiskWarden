// ─────────────── Текущая скорость чтения/записи дисков ───────────────
// Win32_PerfRawData_PerfDisk_PhysicalDisk — накопительные счётчики физического
// диска; сэмплируем каждые 10 с и считаем скорость как дельту за интервал.
// Буфер последних точек (~15 минут) питает живой график во вкладке диска.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, serde::Serialize)]
pub struct ActivityPoint {
    pub t: i64,
    pub r: f64, // байт/с — чтение
    pub w: f64, // байт/с — запись
    /// нагрузка диска в процентах (% активного времени, как «Время активности»
    /// в диспетчере задач) — насколько диск нагружен СЕЙЧАС, а не объём данных
    pub u: f64,
}

static HISTORY: Mutex<Option<HashMap<String, Vec<ActivityPoint>>>> = Mutex::new(None); // ключ: буква тома (заглавная)
static PREV: Mutex<Option<HashMap<i64, PrevSample>>> = Mutex::new(None); // ключ: индекс физического диска

struct PrevSample {
    read: u64,
    write: u64,
    /// накопительный PercentIdleTime (100-нс единицы) — для расчёта активного времени
    idle: u64,
    at: Instant,
}

const POINTS_KEEP: usize = 90; // 90 точек: окно ≈ интервал × 90 (при 10 с ≈ 15 минут)
const SAMPLE_EVERY_SEC_DEFAULT: u64 = 10;

/// Период сэмплирования, с — задаётся из настроек (pollActivitySec) на старте и при изменении.
static INTERVAL_SEC: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(SAMPLE_EVERY_SEC_DEFAULT);

pub fn set_interval(sec: u64) {
    let v = sec.clamp(5, 120);
    INTERVAL_SEC.store(v, std::sync::atomic::Ordering::SeqCst);
}

pub fn spawn() {
    std::thread::spawn(move || loop {
        sample();
        let dt = INTERVAL_SEC.load(std::sync::atomic::Ordering::SeqCst);
        // спим короткими шагами, чтобы новый интервал из настроек подхватился без перезапуска
        let mut left = dt;
        while left > 0 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            left = left.saturating_sub(1);
            let cur = INTERVAL_SEC.load(std::sync::atomic::Ordering::SeqCst);
            if cur != dt {
                break;
            }
        }
    });
}

/// Точки скорости для тома (буква заглавными, без двоеточия).
pub fn points_for(letter: &str) -> Vec<ActivityPoint> {
    HISTORY
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|m| m.get(letter))
        .cloned()
        .unwrap_or_default()
}

#[cfg(windows)]
fn sample() {
    use serde::Deserialize;
    use wmi::{COMLibrary, WMIConnection};

    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct PerfDisk {
        Name: String,
        // счётчики UInt64 (VT_UI8 → visit_u64): тип поля именно u64 —
        // Option<f64> в этой цепочке десериализации отклонялся («invalid type:
        // integer, expected f64»), sample() молча выходил и буфер оставался пуст
        DiskReadBytesPersec: Option<u64>,
        DiskWriteBytesPersec: Option<u64>,
        // накопительное время простоя диска в 100-нс единицах —
        // нагрузка = 100% − Δпростой / Δвремя (как «Время активности» диспетчера задач)
        PercentIdleTime: Option<u64>,
    }

    let Ok(com) = COMLibrary::new() else { return };
    let Ok(wmi) = WMIConnection::new(com) else { return };

    let perf: Vec<PerfDisk> = match wmi.raw_query(
        "SELECT Name, DiskReadBytesPersec, DiskWriteBytesPersec, PercentIdleTime FROM Win32_PerfRawData_PerfDisk_PhysicalDisk",
    ) {
        Ok(v) => v,
        Err(_) => return,
    };

    // индекс физического диска → накопительные счётчики (Name вида "0 C:")
    let mut now_counters: HashMap<i64, (u64, u64, u64)> = HashMap::new();
    for p in perf {
        let mut it = p.Name.splitn(2, ' ');
        let Ok(idx) = it.next().unwrap_or("").parse::<i64>() else { continue };
        let read = p.DiskReadBytesPersec.unwrap_or(0);
        let write = p.DiskWriteBytesPersec.unwrap_or(0);
        let idle = p.PercentIdleTime.unwrap_or(0);
        now_counters.insert(idx, (read, write, idle));
    }

    // буква тома → индекс физического диска
    let Ok(letter_to_idx) = letter_drive_map(&wmi) else { return };

    let now = crate::db::now_ms();
    let mut prev_map = PREV.lock().unwrap_or_else(|p| p.into_inner()).take().unwrap_or_default();
    let mut hist = HISTORY.lock().unwrap_or_else(|p| p.into_inner()).take().unwrap_or_default();

    for (letter, idx) in &letter_to_idx {
        let Some((r_raw, w_raw, idle_raw)) = now_counters.get(idx) else { continue };
        let (r_bps, w_bps, busy_pct) = match prev_map.get(idx) {
            Some(prev) => {
                let dt = prev.at.elapsed().as_secs_f64().max(0.001);
                let speed = (
                    r_raw.saturating_sub(prev.read) as f64 / dt,
                    w_raw.saturating_sub(prev.write) as f64 / dt,
                );
                // % активного времени: доля интервала, когда диск НЕ простаивал
                let dt_100ns = dt * 10_000_000.0;
                let idle_delta = idle_raw.saturating_sub(prev.idle) as f64;
                let busy = if dt_100ns > 0.0 { 100.0 * (1.0 - idle_delta / dt_100ns) } else { 0.0 };
                (speed.0, speed.1, busy.clamp(0.0, 100.0))
            }
            None => (0.0, 0.0, 0.0), // первый сэмпл — без скорости и нагрузки
        };
        prev_map.insert(*idx, PrevSample { read: *r_raw, write: *w_raw, idle: *idle_raw, at: Instant::now() });

        let pts = hist.entry(letter.clone()).or_default();
        pts.push(ActivityPoint { t: now, r: r_bps, w: w_bps, u: busy_pct });
        if pts.len() > POINTS_KEEP {
            pts.remove(0);
        }
    }

    *PREV.lock().unwrap_or_else(|p| p.into_inner()) = Some(prev_map);
    *HISTORY.lock().unwrap_or_else(|p| p.into_inner()) = Some(hist);
}

#[cfg(not(windows))]
fn sample() {}

/// Локальный том → индекс физического диска (через цепочку разделов).
#[cfg(windows)]
fn letter_drive_map(wmi: &wmi::WMIConnection) -> Result<HashMap<String, i64>, ()> {
    use serde::Deserialize;
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct Assoc {
        Antecedent: String,
        Dependent: String,
    }
    // WMI экранирует `\` как `\\` внутри путей объектов (…DeviceID="\\\\.\\PHYSICALDRIVE0"),
    // поэтому строку надо развернуть: без этого «\\.\PHYSICALDRIVE0» не находится
    // и карта остаётся пустой → сэмплер не привязывает счётчики к томам
    let tail = |s: &str| -> Option<String> {
        let pos = s.find("DeviceID=")?;
        Some(s[pos + "DeviceID=".len()..].trim_matches('"').replace("\\\\", "\\"))
    };

    let mut part_to_drive: HashMap<String, i64> = HashMap::new();
    let a: Vec<Assoc> = wmi
        .raw_query("SELECT Antecedent, Dependent FROM Win32_DiskDriveToDiskPartition")
        .map_err(|_| ())?;
    for x in a {
        let Some(drive_id) = tail(&x.Antecedent) else { continue };
        let Ok(idx) = drive_id.trim_start_matches("\\\\.\\PHYSICALDRIVE").parse::<i64>() else { continue };
        let Some(part_id) = tail(&x.Dependent) else { continue };
        part_to_drive.insert(part_id, idx);
    }

    let mut out: HashMap<String, i64> = HashMap::new();
    let b: Vec<Assoc> = wmi
        .raw_query("SELECT Antecedent, Dependent FROM Win32_LogicalDiskToPartition")
        .map_err(|_| ())?;
    for x in b {
        let Some(part_id) = tail(&x.Antecedent) else { continue };
        let Some(letter) = tail(&x.Dependent) else { continue };
        if let Some(idx) = part_to_drive.get(&part_id) {
            out.insert(letter.trim_end_matches(':').to_uppercase(), *idx);
        }
    }
    Ok(out)
}
