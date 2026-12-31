// Обслуживание базы: резервные копии, сжатие и суммаризация истории.
// Данные для аналитики собираются и за год, но база не растёт бесконечно:
// сырые замеры старше `historyDays` сворачиваются в строку «диск × день»
// (DiskHistoryDaily), события журнала — в счётчики «день × категория × уровень»
// (EventLogDaily). Копии создаются вручную и по расписанию, восстанавливаются
// через «Настройки → Данные».

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use chrono::{Datelike, Local, TimeZone};
use rusqlite::{params, Connection};

use crate::db;

const DAY: i64 = 86_400_000;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub name: String,
    pub size: i64,
    /// время изменения файла, мс
    pub at: i64,
}

/// Последняя созданная копия (для показа «последняя копия: …»).
static LAST_BACKUP: Mutex<Option<i64>> = Mutex::new(None);

pub fn last_backup_at() -> Option<i64> {
    *LAST_BACKUP.lock().unwrap_or_else(|p| p.into_inner())
}

static DIR_OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Папка копий (в тестах подменяется на временную).
pub fn backup_dir() -> Option<PathBuf> {
    let dir = DIR_OVERRIDE.lock().unwrap_or_else(|p| p.into_inner()).clone().or_else(|| db::data_dir().map(|d| d.join("backups")))?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

#[cfg(test)]
pub(crate) fn set_backup_dir(dir: PathBuf) {
    *DIR_OVERRIDE.lock().unwrap_or_else(|p| p.into_inner()) = Some(dir);
}

/// Момент локальной полночи для времени `ms`.
pub fn local_midnight(ms: i64) -> i64 {
    let dt = Local.timestamp_millis_opt(ms).single().unwrap_or_default();
    let naive = dt.date_naive();
    naive.and_hms_opt(0, 0, 0)
        .and_then(|d| Local.from_local_datetime(&d).single())
        .map(|d| d.timestamp_millis())
        .unwrap_or(ms)
}

/// Ключ дня: локальная дата, приведённая к полуночи UTC (фронт печатает по UTC).
pub fn day_key(ms: i64) -> i64 {
    let dt = Local.timestamp_millis_opt(ms).single().unwrap_or_default();
    let date = dt.date_naive();
    date.and_hms_opt(0, 0, 0).map(|d| d.and_utc().timestamp_millis()).unwrap_or(0)
}

/// Границы календарного года в локальном времени (мс): [1 января 00:00, 1 января след. года 00:00).
pub fn local_year_bounds(year: i32) -> (i64, i64) {
    let start = Local.with_ymd_and_hms(year, 1, 1, 0, 0, 0).single().map(|d| d.timestamp_millis()).unwrap_or(0);
    let end = Local.with_ymd_and_hms(year + 1, 1, 1, 0, 0, 0).single().map(|d| d.timestamp_millis()).unwrap_or(start);
    (start, end)
}

/// Границы календарного года в ключах дня (`day_key`): [1 января, 1 января след. года).
pub fn local_year_day_bounds(year: i32) -> (i64, i64) {
    let (start, end) = local_year_bounds(year);
    (day_key(start), day_key(end))
}

pub fn list_backups() -> Vec<BackupInfo> {
    let Some(dir) = backup_dir() else { return Vec::new() };
    let mut out: Vec<BackupInfo> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    if !name.ends_with(".db") {
                        return None;
                    }
                    let md = e.metadata().ok()?;
                    Some(BackupInfo { name, size: md.len() as i64, at: md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0) })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

/// Проверенное имя копии: только имя файла из папки копий, без каталогов.
pub fn valid_backup_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 120
        && name.ends_with(".db")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Создать копию базы (согласованный снимок через VACUUM INTO) и убрать лишние по ротации.
pub fn create_backup(conn: &Connection, keep: usize) -> Result<BackupInfo, String> {
    let dir = backup_dir().ok_or("Папка для копий недоступна")?;
    let now = db::now_ms();
    let dt = Local.timestamp_millis_opt(now).single().ok_or("Неверное время")?;
    let name = format!("DiskWarden-{}.db", dt.format("%Y%m%d-%H%M%S"));
    let path = dir.join(&name);
    if path.exists() {
        return Err("Копия с таким именем уже существует — повторите через секунду".into());
    }
    // VACUUM INTO не принимает привязанные параметры — путь подставляем с экранированием кавычек
    let sql = format!("VACUUM INTO '{}'", path.display().to_string().replace('\'', "''"));
    conn.execute_batch(&sql).map_err(|e| format!("VACUUM INTO: {e}"))?;
    let size = std::fs::metadata(&path).map(|m| m.len() as i64).unwrap_or(0);
    // ротация: старые копии сверх лимита удаляются
    let mut all = list_backups();
    all.sort_by(|a, b| b.at.cmp(&a.at));
    for old in all.into_iter().skip(keep.max(1)) {
        let _ = std::fs::remove_file(dir.join(old.name));
    }
    *LAST_BACKUP.lock().unwrap_or_else(|p| p.into_inner()) = Some(now);
    Ok(BackupInfo { name, size, at: now })
}

/// Восстановить базу из копии: сначала страховочная копия текущего состояния,
/// затем содержимое каждой таблицы заменяется данными из файла копии.
pub fn restore_backup(conn: &mut Connection, name: &str) -> Result<(), String> {
    if !valid_backup_name(name) {
        return Err("Недопустимое имя копии".into());
    }
    let path = backup_dir().ok_or("Папка для копий недоступна")?.join(name);
    if !path.is_file() {
        return Err("Копия не найдена".into());
    }
    create_backup(conn, 60).map_err(|e| format!("Не удалось сделать страховочную копию: {e}"))?;
    // путь подставляем в текст оператора, а не привязанным параметром:
    // имя файла из параметра живёт только пока жив оператор ATTACH
    let sql = format!("ATTACH DATABASE '{}' AS bk", path.display().to_string().replace('\'', "''"));
    conn.execute_batch(&sql).map_err(|e| format!("ATTACH: {e}"))?;
    let tables: Vec<String> = {
        let mut st = conn.prepare("SELECT name FROM bk.sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'").map_err(|e| format!("master: {e}"))?;
        let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?.flatten().collect();
        drop(st);
        rows
    };
    let res = (|| -> Result<(), rusqlite::Error> {
        let tx = conn.transaction()?;
        for t in &tables {
            let exists: bool = {
                let mut st = tx.prepare("SELECT COUNT(*) FROM main.sqlite_master WHERE type='table' AND name=?1")?;
                st.query_row(params![t], |r| r.get::<_, i64>(0))? > 0
            };
            let cols = |schema: &str| -> Result<Vec<String>, rusqlite::Error> {
                // строку держим в локальной переменной: временный объект format! внутри `?` живёт до конца выражения, а не оператора
                let sql = format!("PRAGMA {schema}.table_info(\"{t}\")");
                let mut st = tx.prepare(&sql)?;
                let v = st.query_map([], |r| r.get::<_, String>(1))?.flatten().collect();
                Ok(v)
            };
            let src = cols("bk")?;
            if exists {
                let dst: std::collections::HashSet<String> = cols("main")?.into_iter().collect();
                let common: Vec<&String> = src.iter().filter(|c| dst.contains(*c)).collect();
                tx.execute(&format!("DELETE FROM main.\"{t}\""), [])?;
                if !common.is_empty() {
                    let list = common.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
                    tx.execute(&format!("INSERT INTO main.\"{t}\" ({list}) SELECT {list} FROM bk.\"{t}\""), [])?;
                }
            } else {
                // таблицы нет в текущей базе (копия новее) — создаём как в копии
                let sql: Option<String> = {
                    let mut st = tx.prepare("SELECT sql FROM bk.sqlite_master WHERE type='table' AND name=?1")?;
                    st.query_row(params![t], |r| r.get::<_, String>(0)).ok()
                };
                if let Some(sql) = sql {
                    tx.execute(&sql, [])?;
                }
                let list = src.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
                if !src.is_empty() {
                    tx.execute(&format!("INSERT INTO main.\"{t}\" ({list}) SELECT {list} FROM bk.\"{t}\""), [])?;
                }
            }
        }
        tx.commit()
    })();
    let _ = conn.execute("DETACH DATABASE bk", []);
    res.map_err(|e| format!("tx: {e}"))
}

/// Строка дневной сводки для аналитики.
#[derive(serde::Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct DayRow {
    pub day: i64,
    pub used_avg: i64,
    pub used_min: i64,
    pub used_max: i64,
    pub temp_max: Option<i64>,
    pub temp_avg: Option<f64>,
    pub life_p: Option<i64>,
    pub power_on_h: Option<i64>,
    pub realloc: Option<i64>,
    pub pending: Option<i64>,
    pub uncorrect: Option<i64>,
    pub tbw: Option<i64>,
    pub samples: i64,
    pub info: i64,
    pub success: i64,
    pub warning: i64,
    pub error: i64,
}

#[derive(Default, Clone)]
struct Agg {
    used_sum: i64,
    used_min: i64,
    used_max: i64,
    temp_sum: f64,
    temp_n: i64,
    temp_max: Option<i64>,
    life_p: Option<i64>,
    power_on_h: Option<i64>,
    realloc: Option<i64>,
    pending: Option<i64>,
    uncorrect: Option<i64>,
    tbw: Option<i64>,
    samples: i64,
}

impl Agg {
    fn new() -> Self {
        Agg { used_min: i64::MAX, used_max: 0, ..Default::default() }
    }
    fn push(&mut self, used: i64, temp: Option<i64>, life: Option<i64>, hours: Option<i64>, realloc: Option<i64>, pending: Option<i64>, uncorrect: Option<i64>, tbw: Option<i64>) {
        self.used_sum += used;
        self.used_min = self.used_min.min(used);
        self.used_max = self.used_max.max(used);
        if let Some(t) = temp {
            self.temp_sum += t as f64;
            self.temp_n += 1;
            self.temp_max = Some(self.temp_max.map_or(t, |m| m.max(t)));
        }
        if life.is_some() {
            self.life_p = life;
        }
        if hours.is_some() {
            self.power_on_h = hours;
        }
        if realloc.is_some() {
            self.realloc = realloc;
        }
        if pending.is_some() {
            self.pending = pending;
        }
        if uncorrect.is_some() {
            self.uncorrect = uncorrect;
        }
        if tbw.is_some() {
            self.tbw = tbw;
        }
        self.samples += 1;
    }
    fn into_row(self, day: i64) -> DayRow {
        DayRow {
            day,
            used_avg: if self.samples > 0 { self.used_sum / self.samples } else { 0 },
            used_min: if self.samples > 0 { self.used_min } else { 0 },
            used_max: self.used_max,
            temp_max: self.temp_max,
            temp_avg: if self.temp_n > 0 { Some(self.temp_sum / self.temp_n as f64) } else { None },
            life_p: self.life_p,
            power_on_h: self.power_on_h,
            realloc: self.realloc,
            pending: self.pending,
            uncorrect: self.uncorrect,
            tbw: self.tbw,
            samples: self.samples,
            ..Default::default()
        }
    }
}

const HIST_COLS: &str = "diskId, recordedAt, usedBytes, tempC, lifeP, powerOnH, realloc, pending, uncorrect, tbw";

fn read_history(rows: impl Iterator<Item = (String, i64, i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>)>) -> BTreeMap<(String, i64), Agg> {
    let mut map: BTreeMap<(String, i64), Agg> = BTreeMap::new();
    for (disk, at, used, temp, life, hours, realloc, pending, uncorrect, tbw) in rows {
        map.entry((disk, day_key(at))).or_insert_with(Agg::new).push(used, temp, life, hours, realloc, pending, uncorrect, tbw);
    }
    map
}

type HistRow = (String, i64, i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>);

fn hist_rows(conn: &Connection, where_sql: &str, p: &[&dyn rusqlite::ToSql]) -> rusqlite::Result<Vec<HistRow>> {
    let mut st = conn.prepare(&format!("SELECT {HIST_COLS} FROM DiskHistory WHERE {where_sql} ORDER BY recordedAt"))?;
    let v = st
        .query_map(p, |r| {
            Ok((
                r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?,
            ))
        })?
        .flatten()
        .collect();
    Ok(v)
}

/// Свернуть историю: сырые замеры старше `historyDays` → DiskHistoryDaily,
/// события журнала старше `logRetentionDays` → EventLogDaily. Возвращает
/// число свёрнутых замеров и событий.
pub fn summarize(conn: &Connection, now: i64) -> (usize, usize) {
    let s = db::get_settings(conn);
    let hist_bound = local_midnight(now - s.history_days.max(1) as i64 * DAY);
    let log_bound = local_midnight(now - s.logRetentionDays.max(1) as i64 * DAY);

    let folded = read_history(hist_rows(conn, "recordedAt < ?1", &[&hist_bound]).unwrap_or_default().into_iter());
    let n_hist: i64 = folded.values().map(|a| a.samples).sum();
    for ((disk, day), a) in &folded {
        let _ = conn.execute(
            "INSERT OR REPLACE INTO DiskHistoryDaily (diskId, day, usedAvg, usedMin, usedMax, tempMax, tempAvg, lifeP, powerOnH, realloc, pending, uncorrect, tbw, samples)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                disk, day, if a.samples > 0 { a.used_sum / a.samples } else { 0 },
                if a.samples > 0 { a.used_min } else { 0 }, a.used_max, a.temp_max,
                if a.temp_n > 0 { Some(a.temp_sum / a.temp_n as f64) } else { None },
                a.life_p, a.power_on_h, a.realloc, a.pending, a.uncorrect, a.tbw, a.samples
            ],
        );
    }
    if n_hist > 0 {
        let _ = conn.execute("DELETE FROM DiskHistory WHERE recordedAt < ?1", params![hist_bound]);
    }

    // журнал: счётчики по дням
    let log_rows: Vec<(i64, String, String)> = {
        match conn.prepare("SELECT createdAt, category, severity FROM EventLog WHERE createdAt < ?1") {
            Ok(mut st) => st
                .query_map(params![log_bound], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    };
    let mut counters: BTreeMap<(i64, String, String), i64> = BTreeMap::new();
    for (at, cat, sev) in &log_rows {
        *counters.entry((day_key(*at), cat.clone(), sev.clone())).or_insert(0) += 1;
    }
    for ((day, cat, sev), cnt) in counters {
        let _ = conn.execute(
            "INSERT INTO EventLogDaily (day, category, severity, cnt) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(day, category, severity) DO UPDATE SET cnt = cnt + excluded.cnt",
            params![day, cat, sev, cnt],
        );
    }
    if !log_rows.is_empty() {
        let _ = conn.execute("DELETE FROM EventLog WHERE createdAt < ?1", params![log_bound]);
    }
    prune_daily(conn, now);
    (n_hist as usize, log_rows.len())
}

/// Удалить дневные сводки старше разрешённого горизонта: храним прошлый + текущий
/// календарный год, а при выключенной настройке `keepPreviousYear` — только текущий.
pub fn prune_daily(conn: &Connection, now: i64) {
    let s = db::get_settings(conn);
    let year = Local.timestamp_millis_opt(now).single().unwrap_or_default().year();
    let oldest = if s.keep_previous_year { year - 1 } else { year };
    let cutoff = local_year_day_bounds(oldest).0;
    let _ = conn.execute("DELETE FROM DiskHistoryDaily WHERE day < ?1", params![cutoff]);
    let _ = conn.execute("DELETE FROM EventLogDaily WHERE day < ?1", params![cutoff]);
}

/// Сжать базу: свернуть историю, сбросить WAL, перестроить файл (VACUUM).
pub fn compact(conn: &mut Connection, now: i64) -> Result<(i64, i64, usize, usize), String> {
    let before = crate::db_size_bytes();
    let folded = {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let f = summarize(&tx, now);
        tx.commit().map_err(|e| e.to_string())?;
        f
    };
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").map_err(|e| e.to_string())?;
    conn.execute_batch("VACUUM;").map_err(|e| e.to_string())?;
    Ok((before, crate::db_size_bytes(), folded.0, folded.1))
}

/// Дневные данные диска с момента `since` (мс): свёрнутые дни + сырые замеры
/// последних недель (они точнее и перекрывают сводку).
pub fn daily_history(conn: &Connection, disk_id: &str, since: i64) -> BTreeMap<i64, DayRow> {
    let mut out: BTreeMap<i64, DayRow> = BTreeMap::new();
    {
        let from_key = day_key(since.max(0));
        let mut st = match conn.prepare("SELECT day, usedAvg, usedMin, usedMax, tempMax, tempAvg, lifeP, powerOnH, realloc, pending, uncorrect, tbw, samples FROM DiskHistoryDaily WHERE diskId = ?1 AND day >= ?2") {
            Ok(s) => s,
            Err(_) => return out,
        };
        let rows = st
            .query_map(params![disk_id, from_key], |r| {
                Ok(DayRow {
                    day: r.get(0)?, used_avg: r.get(1)?, used_min: r.get(2)?, used_max: r.get(3)?, temp_max: r.get(4)?, temp_avg: r.get(5)?,
                    life_p: r.get(6)?, power_on_h: r.get(7)?, realloc: r.get(8)?, pending: r.get(9)?, uncorrect: r.get(10)?, tbw: r.get(11)?, samples: r.get(12)?,
                    ..Default::default()
                })
            })
            .map(|rows| rows.flatten().collect::<Vec<_>>())
            .unwrap_or_default();
        for r in rows {
            out.insert(r.day, r);
        }
    }
    // день `since` целиком: граница — локальная полночь
    let since_key = local_midnight(since.max(0));
    let raw = read_history(hist_rows(conn, "diskId = ?1 AND recordedAt >= ?2", &[&disk_id, &since_key]).unwrap_or_default().into_iter());
    for ((_, day), a) in raw {
        out.insert(day, a.into_row(day));
    }
    out
}

/// События журнала по дням с момента `since` (мс): свёрнутые + сырые.
pub fn daily_events(conn: &Connection, since: i64) -> BTreeMap<i64, (i64, i64, i64, i64)> {
    let mut out: BTreeMap<i64, (i64, i64, i64, i64)> = BTreeMap::new();
    let mut add = |day: i64, sev: &str, n: i64| {
        let e = out.entry(day).or_insert((0, 0, 0, 0));
        match sev {
            "success" => e.1 += n,
            "warning" => e.2 += n,
            "error" => e.3 += n,
            _ => e.0 += n,
        }
    };
    let from_key = day_key(since.max(0));
    if let Ok(mut st) = conn.prepare("SELECT day, severity, cnt FROM EventLogDaily WHERE day >= ?1") {
        if let Ok(rows) = st.query_map(params![from_key], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))) {
            for (day, sev, cnt) in rows.flatten() {
                add(day, &sev, cnt);
            }
        }
    }
    if let Ok(mut st) = conn.prepare("SELECT createdAt, severity FROM EventLog WHERE createdAt >= ?1") {
        if let Ok(rows) = st.query_map(params![since], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))) {
            for (at, sev) in rows.flatten() {
                add(day_key(at), &sev, 1);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;

    /// Блокировка для тестов, делящих глобальный DIR_OVERRIDE (папка копий)
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn schema(conn: &Connection) {
        conn.execute_batch("CREATE TABLE DiskHistory (id INTEGER PRIMARY KEY, diskId TEXT, usedBytes INTEGER, recordedAt INTEGER, tempC INTEGER, lifeP INTEGER, powerOnH INTEGER, realloc INTEGER, pending INTEGER, uncorrect INTEGER, tbw INTEGER);
            CREATE TABLE EventLog (id INTEGER PRIMARY KEY, category TEXT, severity TEXT, message TEXT, details TEXT, createdAt INTEGER);
            CREATE TABLE DiskHistoryDaily (diskId TEXT NOT NULL, day INTEGER NOT NULL, usedAvg INTEGER NOT NULL, usedMin INTEGER NOT NULL, usedMax INTEGER NOT NULL, tempMax INTEGER, tempAvg REAL, lifeP INTEGER, powerOnH INTEGER, realloc INTEGER, pending INTEGER, uncorrect INTEGER, tbw INTEGER, samples INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(diskId, day));
            CREATE TABLE EventLogDaily (day INTEGER NOT NULL, category TEXT NOT NULL, severity TEXT NOT NULL, cnt INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(day, category, severity));
            CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT);").unwrap();
    }

    #[test]
    fn summarize_folds_and_keeps_days() {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn);
        let now = db::now_ms();
        // Замеры — в локальный полдень одного дня: тест не флакает около полуночи
        let old_noon = local_midnight(now - 40 * DAY) + 12 * 3_600_000;
        for i in 0..5 {
            conn.execute("INSERT INTO DiskHistory (diskId, usedBytes, recordedAt, tempC, lifeP) VALUES ('C:', ?1, ?2, ?3, 90)", params![100 + i, old_noon + i * 3_600_000, 40 + i]).unwrap();
        }
        conn.execute("INSERT INTO DiskHistory (diskId, usedBytes, recordedAt, tempC) VALUES ('C:', 500, ?1, 50)", params![now]).unwrap();
        for i in 0..3 {
            conn.execute("INSERT INTO EventLog (category, severity, message, createdAt) VALUES ('cleanup', 'error', 'x', ?1)", params![now - 40 * DAY + i]).unwrap();
        }
        conn.execute("INSERT INTO AppSetting (key, value) VALUES ('historyDays', '35')", []).unwrap();
        conn.execute("INSERT INTO AppSetting (key, value) VALUES ('logRetentionDays', '30')", []).unwrap();
        let (h, l) = summarize(&conn, now);
        assert_eq!((h, l), (5, 3));
        let raw: i64 = conn.query_row("SELECT COUNT(*) FROM DiskHistory", [], |r| r.get(0)).unwrap();
        assert_eq!(raw, 1);
        let days = daily_history(&conn, "C:", 0);
        assert_eq!(days.len(), 2);
        assert!(days.values().any(|d| d.samples == 5 && d.life_p == Some(90) && d.used_avg == 102));
        let ev = daily_events(&conn, 0);
        assert_eq!(ev.values().next().unwrap().3, 3);
        // повторное сворачивание ничего не теряет и не дублирует
        assert_eq!(summarize(&conn, now), (0, 0));
        assert_eq!(daily_history(&conn, "C:", 0).len(), 2);
    }

    #[test]
    fn backup_and_restore_roundtrip() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("dw-backup-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        set_backup_dir(dir.clone());
        let file = dir.join("data.db");
        let mut conn = Connection::open(&file).unwrap();
        conn.execute_batch("CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT); INSERT INTO AppSetting VALUES ('k', 'before');").unwrap();
        let name = format!("DiskWarden-{}.db", std::process::id());
        std::fs::copy(&file, dir.join(&name)).unwrap();
        conn.execute("UPDATE AppSetting SET value = 'after'", []).unwrap();
        restore_backup(&mut conn, &name).unwrap();
        let v: String = conn.query_row("SELECT value FROM AppSetting WHERE key = 'k'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "before");
        assert!(restore_backup(&mut conn, "../x.db").is_err());
        assert!(!valid_backup_name("a/b.db"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_backup_rotation_and_listing() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let root = testkit::tmp_dir("backup-rotate");
        // живая база НЕ в папке копий — иначе она считается копией (.db)
        let dir = root.join("backups");
        std::fs::create_dir_all(&dir).unwrap();
        set_backup_dir(dir.clone());
        let conn = Connection::open(root.join("data.db")).unwrap();
        conn.execute_batch("CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT);").unwrap();
        let now = db::now_ms();
        // три «старые» копии с различимым временем изменения
        let olds = [
            ("DiskWarden-20200101-010000.db", now - 3 * DAY),
            ("DiskWarden-20200102-010000.db", now - 2 * DAY),
            ("DiskWarden-20200103-010000.db", now - 1 * DAY),
        ];
        for (name, at) in olds {
            std::fs::write(dir.join(name), vec![1u8; 10]).unwrap();
            testkit::set_mtime(&dir.join(name), at);
        }
        // не-.db файлы в списке копий не участвуют
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();

        let b = create_backup(&conn, 2).unwrap();
        assert!(b.name.ends_with(".db"));
        assert!(b.size > 0);
        assert!(last_backup_at().is_some());

        let list = list_backups();
        assert_eq!(list.len(), 2); // новая + 1 выжившая после ротации keep=2
        assert!(list.iter().all(|i| i.name.ends_with(".db")));
        for w in list.windows(2) {
            assert!(w[0].at >= w[1].at); // сортировка по времени убыв.
        }
        // ротация keep=2: две самые старые удалены, самая свежая старая + новая выжили
        assert!(!dir.join(olds[0].0).exists());
        assert!(!dir.join(olds[1].0).exists());
        assert!(dir.join(olds[2].0).exists());
        assert!(dir.join(&b.name).exists());
        assert!(dir.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_backup_name_collision() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = testkit::tmp_dir("backup-collision");
        set_backup_dir(dir.clone());
        let conn = Connection::open(dir.join("data.db")).unwrap();
        conn.execute_batch("CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT);").unwrap();
        // файл с именем текущего формата: create_backup пересчитает время —
        // либо та же секунда (коллизия), либо следующая (успех с другим именем)
        let name = format!(
            "DiskWarden-{}.db",
            Local.timestamp_millis_opt(db::now_ms()).single().unwrap().format("%Y%m%d-%H%M%S")
        );
        std::fs::write(dir.join(&name), vec![0u8; 4]).unwrap();
        match create_backup(&conn, 60) {
            Err(e) => assert!(e.contains("уже существует")),
            Ok(b) => assert_ne!(b.name, name),
        }
    }

    #[test]
    fn restore_backup_creates_missing_table() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = testkit::tmp_dir("backup-restore-new");
        set_backup_dir(dir.clone());
        // копия с таблицей, которой нет в текущей базе
        let src = Connection::open(dir.join("src.db")).unwrap();
        src.execute_batch("CREATE TABLE FutureTable (id INTEGER PRIMARY KEY, val TEXT); INSERT INTO FutureTable(val) VALUES ('x');").unwrap();
        let name = "DiskWarden-20200101-010000.db";
        std::fs::copy(dir.join("src.db"), dir.join(name)).unwrap();
        // текущая база — без FutureTable
        let mut conn = Connection::open(dir.join("data.db")).unwrap();
        conn.execute_batch("CREATE TABLE AppSetting (key TEXT PRIMARY KEY, value TEXT);").unwrap();
        restore_backup(&mut conn, name).unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM FutureTable", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        let v: String = conn.query_row("SELECT val FROM FutureTable", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "x");
        assert!(last_backup_at().is_some()); // страховочная копия сделана
        // отсутствующая копия → ошибка
        assert!(restore_backup(&mut conn, "DiskWarden-missing.db").is_err());
    }

    #[test]
    fn compact_folds_and_vacuums() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = testkit::tmp_dir("compact");
        set_backup_dir(dir.clone());
        let mut conn = Connection::open(dir.join("data.db")).unwrap();
        schema(&conn);
        let now = db::now_ms();
        let old_noon = local_midnight(now - 40 * DAY) + 12 * 3_600_000;
        for i in 0..3 {
            conn.execute("INSERT INTO DiskHistory (diskId, usedBytes, recordedAt) VALUES ('C:', ?1, ?2)", params![100 + i, old_noon + i * 3_600_000]).unwrap();
        }
        conn.execute("INSERT INTO DiskHistory (diskId, usedBytes, recordedAt) VALUES ('C:', 500, ?1)", params![now]).unwrap();
        let (before, after, h, l) = compact(&mut conn, now).unwrap();
        assert!(before >= 0 && after >= 0); // размеры реальной базы (только metadata-чтение)
        assert_eq!(h, 3); // свёрнуты старые замеры
        assert_eq!(l, 0);
        let raw: i64 = conn.query_row("SELECT COUNT(*) FROM DiskHistory", [], |r| r.get(0)).unwrap();
        assert_eq!(raw, 1); // свежий замер остался
    }

    #[test]
    fn daily_history_and_events_filters() {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn);
        let now = db::now_ms();
        // свёрнутые дни
        conn.execute("INSERT INTO DiskHistoryDaily (diskId, day, usedAvg, usedMin, usedMax, samples) VALUES ('C:', ?1, 100, 90, 110, 2)", params![now - 10 * DAY]).unwrap();
        conn.execute("INSERT INTO DiskHistoryDaily (diskId, day, usedAvg, usedMin, usedMax, samples) VALUES ('C:', ?1, 200, 190, 210, 3)", params![now - 2 * DAY]).unwrap();
        // сырой замер сегодня
        conn.execute("INSERT INTO DiskHistory (id, diskId, usedBytes, recordedAt) VALUES (1, 'C:', 300, ?1)", params![now]).unwrap();

        let map = daily_history(&conn, "C:", now - 5 * DAY);
        assert_eq!(map.len(), 2); // день −2d (свёрнутый) + сегодня (сырой); −10d отсечён
        let folded = map.get(&(now - 2 * DAY)).unwrap();
        assert_eq!(folded.used_avg, 200);
        assert_eq!(folded.samples, 3);
        let today = map.get(&day_key(now)).unwrap();
        assert_eq!(today.used_avg, 300);
        assert_eq!(today.samples, 1);
        // другой диск — пусто
        assert!(daily_history(&conn, "D:", 0).is_empty());

        // события: свёрнутые + сырые, раскладка уровней (info, success, warning, error)
        conn.execute("INSERT INTO EventLogDaily (day, category, severity, cnt) VALUES (?1, 'cleanup', 'success', 2)", params![now - DAY]).unwrap();
        conn.execute("INSERT INTO EventLogDaily (day, category, severity, cnt) VALUES (?1, 'system', 'warning', 1)", params![now - DAY]).unwrap();
        conn.execute("INSERT INTO EventLog (category, severity, message, createdAt) VALUES ('system', 'error', 'x', ?1)", params![now]).unwrap();
        conn.execute("INSERT INTO EventLog (category, severity, message, createdAt) VALUES ('system', 'info', 'y', ?1)", params![now]).unwrap();
        let ev = daily_events(&conn, now - 2 * DAY);
        assert_eq!(*ev.get(&(now - DAY)).unwrap(), (0, 2, 1, 0));
        assert_eq!(*ev.get(&day_key(now)).unwrap(), (1, 0, 0, 1));
    }
}
