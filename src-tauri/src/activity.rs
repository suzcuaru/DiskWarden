// ─────────────── Текущая скорость чтения/записи дисков ───────────────
// Win32_PerfRawData_PerfDisk_PhysicalDisk — накопительные счётчики физического
// диска; скорость = дельта счётчиков за интервал между замерами.
//
// Два темпа. Пока приложение открыто — каждые pollActivitySec (по умолчанию
// 5 с: живой график). Без клиента — каждые serviceIdleActivitySec (экономный
// режим службы, по умолчанию 60 с). Буфер хранит час и питает график вкладки.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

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

/// Плотные точки температуры из того же сэмплера, что и активность: история
/// пишется раз в historyIntervalMin, а нагрузка меряется каждые pollActivitySec —
/// температура привязана к той же частоте (24 ч кольца хватает графику вкладки).
static TEMP_HISTORY: Mutex<Option<HashMap<String, Vec<(i64, i64)>>>> = Mutex::new(None); // ключ: буква тома
const TEMP_KEEP_MS: i64 = 24 * 3_600_000;

#[derive(Clone, Copy, serde::Serialize)]
pub struct TempPoint {
    pub t: i64, // мс
    pub v: i64, // °C
}

/// Температурные точки буквы тома с момента `since` (мс).
pub fn temps_since(letter: &str, since: i64) -> Vec<TempPoint> {
    let map = TEMP_HISTORY.lock().unwrap_or_else(|p| p.into_inner()).take().unwrap_or_default();
    let pts = map
        .get(letter)
        .map(|v| {
            v.iter()
                .filter(|(t, _)| *t >= since)
                .map(|(t, v)| TempPoint { t: *t, v: *v })
                .collect()
        })
        .unwrap_or_default();
    *TEMP_HISTORY.lock().unwrap_or_else(|p| p.into_inner()) = Some(map);
    pts
}

const DEFAULT_ACTIVE_SEC: u64 = 5;
const DEFAULT_IDLE_SEC: u64 = 60;
/// Хранить точки за последний час.
const KEEP_MS: i64 = 3_600_000;

/// Период сэмплирования при открытом приложении, с (настройка pollActivitySec).
static ACTIVE_SEC: AtomicU64 = AtomicU64::new(DEFAULT_ACTIVE_SEC);
/// Период сэмплирования в экономном режиме службы (приложение закрыто), с
/// (настройка serviceIdleActivitySec).
static IDLE_SEC: AtomicU64 = AtomicU64::new(DEFAULT_IDLE_SEC);

/// Задать период при открытом приложении (1…120 с).
pub fn set_interval(sec: u64) {
    ACTIVE_SEC.store(sec.clamp(1, 120), Ordering::SeqCst);
}

/// Задать период экономного режима (5…900 с).
pub fn set_idle_interval(sec: u64) {
    IDLE_SEC.store(sec.clamp(5, 900), Ordering::SeqCst);
}

pub fn configure(active_sec: u64, idle_sec: u64) {
    set_interval(active_sec);
    set_idle_interval(idle_sec);
}

fn current_interval() -> u64 {
    if crate::presence::client_online() {
        ACTIVE_SEC.load(Ordering::SeqCst)
    } else {
        IDLE_SEC.load(Ordering::SeqCst)
    }
}

/// Поток сэмплера: замер, затем пауза шагами по 250 мс — смена темпа (клиент
/// открылся/закрылся, изменилась настройка) подхватывается без перезапуска.
pub fn spawn() {
    let _ = std::thread::Builder::new()
        .name("activity".into())
        .spawn(move || {
            let mut sampler = Sampler::new();
            loop {
                // паника в замере не должна убивать поток: точки этого витка пропускаются
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sampler.sample()));
                let started = Instant::now();
                let wait = current_interval();
                loop {
                    std::thread::sleep(Duration::from_millis(250));
                    if started.elapsed() >= Duration::from_secs(wait) {
                        break;
                    }
                    let now = current_interval();
                    if now != wait {
                        break;
                    }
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

/// Точки начиная с момента since (мс) плюс последняя точка ДО него — чтобы
/// график на фронте не рвал линию, дозагружая только новые точки.
pub fn points_since(letter: &str, since_ms: Option<i64>) -> Vec<ActivityPoint> {
    let all = points_for(letter);
    match since_ms {
        Some(since) => {
            // буфер отсортирован по времени: ищем первую точку новее since
            let cut = all.partition_point(|p| p.t <= since);
            let start = cut.saturating_sub(1);
            all[start..].to_vec()
        }
        None => all,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_follow_client_presence_and_clamp() {
        configure(0, 5_000);
        assert_eq!(ACTIVE_SEC.load(Ordering::SeqCst), 1, "минимум — раз в секунду");
        assert_eq!(IDLE_SEC.load(Ordering::SeqCst), 900, "экономный режим — не чаще 15 минут");
        configure(5, 60);
        assert_eq!(ACTIVE_SEC.load(Ordering::SeqCst), 5);
        assert_eq!(IDLE_SEC.load(Ordering::SeqCst), 60);
        assert_eq!(DEFAULT_ACTIVE_SEC, 5);
    }
}

/// Состояние потока сэмплера: предыдущие счётчики, кэш карты томов и живое
/// WMI-подключение (COM инициализируется один раз на поток, а не на каждый замер).
#[cfg(windows)]
struct Sampler {
    prev: HashMap<i64, PrevSample>,
    /// буква тома → индекс физического диска; тома меняются редко — кэш на 30 с
    letters: Option<(HashMap<String, i64>, Instant)>,
    wmi: Option<wmi::WMIConnection>,
}

#[cfg(windows)]
struct PrevSample {
    read: u64,
    write: u64,
    /// накопительный PercentIdleTime (100-нс единицы) — для расчёта активного времени
    idle: u64,
    at: Instant,
}

#[cfg(windows)]
impl Sampler {
    fn new() -> Self {
        Sampler {
            prev: HashMap::new(),
            letters: None,
            wmi: None,
        }
    }

    fn sample(&mut self) {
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
        if self.wmi.is_none() {
            self.wmi = COMLibrary::new().ok().and_then(|com| WMIConnection::new(com).ok());
        }
        let Some(wmi) = self.wmi.as_ref() else { return };
        let perf: Vec<PerfDisk> = match wmi.raw_query(
            "SELECT Name, DiskReadBytesPersec, DiskWriteBytesPersec, PercentIdleTime FROM Win32_PerfRawData_PerfDisk_PhysicalDisk",
        ) {
            Ok(v) => v,
            // подключение испортилось — при следующем замере создаём заново
            Err(_) => {
                self.wmi = None;
                return;
            }
        };
        // индекс физического диска → накопительные счётчики (Name вида "0 C:")
        let mut now_counters: HashMap<i64, (u64, u64, u64)> = HashMap::new();
        for p in perf {
            let mut it = p.Name.splitn(2, ' ');
            let Ok(idx) = it.next().unwrap_or("").parse::<i64>() else { continue };
            now_counters.insert(idx, (p.DiskReadBytesPersec.unwrap_or(0), p.DiskWriteBytesPersec.unwrap_or(0), p.PercentIdleTime.unwrap_or(0)));
        }
        // буква тома → индекс физического диска (карта дорогая — берём из кэша)
        let tick = Instant::now();
        if self.letters.as_ref().is_none_or(|(_, at)| tick.duration_since(*at) > Duration::from_secs(30)) {
            if let Ok(map) = letter_drive_map(wmi) {
                self.letters = Some((map, tick));
            }
        }
        let Some(letters) = self.letters.as_ref().map(|(m, _)| m) else { return };

        let now = crate::db::now_ms();
        let mut fresh: HashMap<i64, PrevSample> = HashMap::new();
        let mut hist = HISTORY.lock().unwrap_or_else(|p| p.into_inner()).take().unwrap_or_default();
        let mut temps = TEMP_HISTORY.lock().unwrap_or_else(|p| p.into_inner()).take().unwrap_or_default();
        for (letter, idx) in letters {
            let Some((r_raw, w_raw, idle_raw)) = now_counters.get(idx) else { continue };
            fresh.insert(*idx, PrevSample { read: *r_raw, write: *w_raw, idle: *idle_raw, at: tick });
            // первый замер — только база для следующего: скорость по одному счётчику не считается
            let Some(prev) = self.prev.get(idx) else { continue };
            let dt = tick.duration_since(prev.at).as_secs_f64().max(0.001);
            let r_bps = r_raw.saturating_sub(prev.read) as f64 / dt;
            let w_bps = w_raw.saturating_sub(prev.write) as f64 / dt;
            // % активного времени: доля интервала, когда диск НЕ простаивал
            let dt_100ns = dt * 10_000_000.0;
            let idle_delta = idle_raw.saturating_sub(prev.idle) as f64;
            let busy_pct = if dt_100ns > 0.0 { 100.0 * (1.0 - idle_delta / dt_100ns) } else { 0.0 };
            let pts = hist.entry(letter.clone()).or_default();
            pts.push(ActivityPoint { t: now, r: r_bps, w: w_bps, u: busy_pct.clamp(0.0, 100.0) });
            while pts.len() > 2 && pts[0].t < now - KEEP_MS {
                pts.remove(0);
            }
            // температура из SMART-кэша (TTL pollTempSec — дёшево) в то же кольцо времени
            if let Some(temp) = crate::smart::smart_for(letter).temperature_c {
                let tpts = temps.entry(letter.clone()).or_default();
                tpts.push((now, temp));
                while tpts.len() > 2 && tpts[0].0 < now - TEMP_KEEP_MS {
                    tpts.remove(0);
                }
            }
        }
        self.prev = fresh;
        *HISTORY.lock().unwrap_or_else(|p| p.into_inner()) = Some(hist);
        *TEMP_HISTORY.lock().unwrap_or_else(|p| p.into_inner()) = Some(temps);
    }
}

#[cfg(not(windows))]
struct Sampler;

#[cfg(not(windows))]
impl Sampler {
    fn new() -> Self {
        Sampler
    }
    fn sample(&mut self) {}
}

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
