// Мапперы между строками БД / реальными дисками и DTO фронтенда.
// Используются несколькими доменными модулями routes/.

use crate::db;
use crate::dto::*;
use crate::ops;
use axum::response::Response;
use rusqlite::params;
use serde_json::{json, Value};

use super::{bad, not_found, SharedState};

/// Настройки с динамическими полями; без полного доступа ключ API не отдаётся.
pub fn settings_dto(st: &SharedState, full: bool) -> SettingsDTO {
    let conn = st.db.0.lock().unwrap_or_else(|p| p.into_inner());
    let mut s = db::get_settings(&conn);
    drop(conn);
    let port = st.port.load(std::sync::atomic::Ordering::SeqCst);
    s.webPortActual = port as i64;
    s.lanUrls = if s.lanAccess { crate::webaccess::lan_urls(port) } else { vec![] };
    if !full {
        s.apiKey.clear();
    }
    s
}
pub(crate) fn disk_dto(_conn: &rusqlite::Connection, d: &RealDisk, sparkline: Vec<HistoryPoint>) -> DiskDTO {
    let used = d.total_bytes - d.free_bytes;
    let net = d.kind == "network";
    // сервер из \\server\share: какая учётная запись за ним закреплена (netCreds)
    let server = d.target.trim().trim_start_matches('\\').split('\\').next().unwrap_or("").to_string();
    let pinned = if net && !server.is_empty() { crate::netcreds::pinned_user(&server) } else { None };
    DiskDTO {
        id: d.id.clone(),
        code: d.code.clone(),
        name: d.name.clone(),
        target: d.target.clone(),
        kind: d.kind.clone(),
        protocol: d.protocol.clone(),
        driveType: d.drive_type.clone(),
        model: d.model.clone(),
        serialNumber: d.serial.clone(),
        fileSystem: d.file_system.clone(),
        totalBytes: d.total_bytes,
        usedBytes: used.max(0),
        freeBytes: d.free_bytes.max(0),
        usagePercent: if d.total_bytes > 0 { used as f64 * 100.0 / d.total_bytes as f64 } else { 0.0 },
        smartSupported: d.smart_supported,
        smartSource: if d.smart_source.is_empty() { "unavailable".into() } else { d.smart_source.clone() },
        smartUnavailableReason: d.smart_unavailable_reason.clone(),
        virtualDisk: d.virtual_disk,
        hidden: d.hidden,
        health: d.health.clone(),
        healthCause: d.health_cause.clone(),
        isSystem: d.is_system,
        temperatureC: d.temperature_c,
        latencyMs: if net { d.latency_ms } else { 0.0 },
        scanSlow: net,
        sparkline,
        driveLife: d.drive_life.clone(),
        connected: true,
        lastSeenAt: None,
        credUser: pinned.clone(),
        accessLimited: net && pinned.is_none(),
    }
}

/// Запомнить подключённые диски (флешки, сетевые, локальные) в таблице RememberedDisk.
pub(crate) fn remember_disks(conn: &rusqlite::Connection, disks: &[RealDisk], now: i64) {
    for d in disks {
        if d.hidden { continue; } // скрытые разделы не запоминаем
        let used = (d.total_bytes - d.free_bytes).max(0);
        let pct = if d.total_bytes > 0 { used as f64 * 100.0 / d.total_bytes as f64 } else { 0.0 };
        let life_json = d.drive_life.as_ref().and_then(|v| serde_json::to_string(v).ok());
        // дедуп по отпечатку: тот же носитель под другой буквой — переносим историю
        let fp = if d.fingerprint.is_empty() { crate::disks::disk_fingerprint(d) } else { d.fingerprint.clone() };
        if !fp.is_empty() {
            if let Ok(mut stmt) = conn.prepare("SELECT diskId FROM RememberedDisk WHERE fingerprint=?1 AND diskId<>?2 LIMIT 1") {
                match stmt.query_row(rusqlite::params![fp, d.id], |r| r.get::<_, String>(0)) {
                    Ok(old) => {
                        let _ = conn.execute("UPDATE DiskHistory SET diskId=?1 WHERE diskId=?2", rusqlite::params![d.id, old]);
                        let _ = conn.execute("UPDATE DiskHistoryDaily SET diskId=?1 WHERE diskId=?2", rusqlite::params![d.id, old]);
                        let _ = conn.execute("UPDATE SpaceCache SET diskId=?1 WHERE diskId=?2", rusqlite::params![d.id, old]);
                        let _ = conn.execute("DELETE FROM RememberedDisk WHERE diskId=?1", rusqlite::params![old]);
                    }
                    Err(rusqlite::Error::QueryReturnedNoRows) => {}
                    Err(_) => {}
                }
            }
        }
        let _ = conn.execute(
            "INSERT INTO RememberedDisk(diskId,code,name,target,kind,protocol,driveType,model,serialNumber,fileSystem,totalBytes,usedBytes,freeBytes,usagePercent,smartSupported,health,healthCause,isSystem,temperatureC,latencyMs,driveLife,fingerprint,firstSeenAt,lastSeenAt)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?23)
             ON CONFLICT(diskId) DO UPDATE SET code=excluded.code,name=excluded.name,target=excluded.target,kind=excluded.kind,protocol=excluded.protocol,driveType=excluded.driveType,model=excluded.model,serialNumber=excluded.serialNumber,fileSystem=excluded.fileSystem,totalBytes=excluded.totalBytes,usedBytes=excluded.usedBytes,freeBytes=excluded.freeBytes,usagePercent=excluded.usagePercent,smartSupported=excluded.smartSupported,health=excluded.health,healthCause=excluded.healthCause,isSystem=excluded.isSystem,temperatureC=excluded.temperatureC,latencyMs=excluded.latencyMs,driveLife=excluded.driveLife,fingerprint=excluded.fingerprint,lastSeenAt=excluded.lastSeenAt",
            params![
                d.id, d.code, d.name, d.target, d.kind, d.protocol, d.drive_type, d.model, d.serial, d.file_system,
                d.total_bytes, used, d.free_bytes.max(0), pct, d.smart_supported as i64, d.health, d.health_cause,
                d.is_system as i64, d.temperature_c, d.latency_ms, life_json, fp, now
            ],
        );
    }
}

/// Запомненные, сейчас отсутствующие диски (connected=false).
pub(crate) fn remembered_disks(conn: &rusqlite::Connection, present: &[String]) -> Vec<DiskDTO> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT diskId,code,name,target,kind,protocol,driveType,model,serialNumber,fileSystem,totalBytes,usedBytes,freeBytes,usagePercent,smartSupported,health,healthCause,isSystem,temperatureC,latencyMs,driveLife,lastSeenAt FROM RememberedDisk ORDER BY lastSeenAt DESC",
    ) else { return Vec::new() };
    let rows = stmt
        .query_map([], |r| {
            let life_json: Option<String> = r.get(20)?;
            let drive_life = life_json.and_then(|j| serde_json::from_str::<DriveLifeDTO>(&j).ok());
            Ok(DiskDTO {
                hidden: false,
                credUser: None,
                accessLimited: false,
                id: r.get(0)?,
                code: r.get(1)?,
                name: r.get(2)?,
                target: r.get(3)?,
                kind: r.get(4)?,
                protocol: r.get(5)?,
                driveType: r.get(6)?,
                model: r.get(7)?,
                serialNumber: r.get(8)?,
                fileSystem: r.get(9)?,
                totalBytes: r.get(10)?,
                usedBytes: r.get(11)?,
                freeBytes: r.get(12)?,
                usagePercent: r.get(13)?,
                smartSupported: r.get::<_, i64>(14)? != 0,
                smartSource: "unavailable".into(),
                smartUnavailableReason: Some("remembered".into()),
                virtualDisk: false,
                health: r.get(15)?,
                healthCause: r.get(16)?,
                isSystem: r.get::<_, i64>(17)? != 0,
                temperatureC: r.get(18)?,
                latencyMs: r.get(19)?,
                scanSlow: false,
                sparkline: Vec::new(),
                driveLife: drive_life,
                connected: false,
                lastSeenAt: Some(r.get(21)?),
            })
        })
        .ok();
    let mut out = Vec::new();
    if let Some(rows) = rows {
        for d in rows.flatten() {
            if !present.contains(&d.id) {
                let mut d = d;
                d.sparkline = sparkline_for(conn, &d.id);
                out.push(d);
            }
        }
    }
    out
}

/// Один запомненный диск по id или коду.
pub(crate) fn remembered_disk(conn: &rusqlite::Connection, id: &str) -> Option<DiskDTO> {
    remembered_disks(conn, &[]).into_iter().find(|d| d.id == id || d.code == id)
}

/// Буква тома из target ("C:\"): "C"
pub(crate) fn letter_of(target: &str) -> Option<String> {
    let c = target.chars().next()?;
    if target.len() >= 2 && c.is_ascii_alphabetic() {
        Some(format!("{}:", c.to_ascii_uppercase()))
    } else {
        None
    }
}

pub(crate) fn sparkline_for(conn: &rusqlite::Connection, disk_id: &str) -> Vec<HistoryPoint> {
    let now = db::now_ms();
    let rows: Vec<HistoryPoint> = conn
        .prepare("SELECT recordedAt, usedBytes, tempC, lifeP, powerOnH, realloc, pending, uncorrect, tbw FROM DiskHistory WHERE diskId=?1 AND recordedAt>=?2 ORDER BY recordedAt ASC LIMIT 200")
        .unwrap()
        .query_map(params![disk_id, now - 24 * 3_600_000], hist_row)
        .unwrap()
        .flatten()
        .collect();
    let step = (rows.len() as f64 / 30.0).floor().max(1.0) as usize;
    rows.iter().step_by(step).cloned().collect()
}

/// HistoryPoint из строки DiskHistory (колонки по порядку SELECT).
pub(crate) fn hist_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryPoint> {
    Ok(HistoryPoint {
        t: r.get(0)?,
        used: r.get(1)?,
        tempC: r.get(2)?,
        lifeP: r.get(3)?,
        powerOnH: r.get(4)?,
        realloc: r.get(5)?,
        pending: r.get(6)?,
        uncorrect: r.get(7)?,
        tbw: r.get(8)?,
    })
}

pub(crate) fn find_disk<'a>(disks: &'a [RealDisk], id: &str) -> Option<&'a RealDisk> {
    disks.iter().find(|d| d.id == id || d.code == id)
}

/// Диски, выбранные в запросе: diskIds (несколько) или diskId (один).
pub(crate) fn selected_disks(body: &Value) -> Result<Vec<RealDisk>, Response> {
    let all = crate::disks::enumerate();
    let ids: Vec<String> = body
        .get("diskIds")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .or_else(|| body.get("diskId").and_then(|v| v.as_str()).map(|s| vec![s.to_string()]))
        .unwrap_or_default();
    if ids.is_empty() {
        return Err(bad("Укажите диск"));
    }
    let picked: Vec<RealDisk> = ids.iter().filter_map(|i| all.iter().find(|d| &d.id == i || &d.code == i)).cloned().collect();
    if picked.is_empty() {
        Err(not_found("Диск не найден"))
    } else {
        Ok(picked)
    }
}

/// Для какой пары «категория — диск» выполнять работу: локальные категории —
/// на КАЖДОМ выбранном локальном диске (корзина живёт на каждом томе, а
/// системные каталоги Windows и профиль фильтруются по букве тома в ops),
/// сетевые — на каждом выбранном сетевом.
pub(crate) fn junk_targets(cat: &str, sel: &[RealDisk]) -> Vec<RealDisk> {
    if ops::category(cat).is_some_and(|c| c.network_only) {
        sel.iter().filter(|d| d.kind == "network").cloned().collect()
    } else {
        sel.iter().filter(|d| d.kind == "local").cloned().collect()
    }
}

/// Подпись пути категории из фактически просканированных корней: для корзины —
/// «$Recycle.Bin (C:, D:)», для остальных — реальные пути через « · ».
pub(crate) fn junk_path_label(path_label: &str, paths: &[String]) -> String {
    if paths.len() > 1 && paths.iter().all(|p| p.ends_with("$Recycle.Bin")) {
        // «C:\$Recycle.Bin» → «C:» (буква тома уже с двоеточием)
        let letters: Vec<String> = paths
            .iter()
            .map(|p| p.split('\\').next().unwrap_or_default().to_uppercase())
            .collect();
        format!("$Recycle.Bin ({})", letters.join(", "))
    } else if !paths.is_empty() {
        paths.join(" · ")
    } else {
        // нечего было сканировать — показываем статичную подпись пути из справочника
        path_label.to_string()
    }
}
/// Размер файлов базы данных (data.db + журнал WAL).
pub(crate) fn db_size_bytes() -> i64 {
    let dir = match db::data_dir() {
        Some(d) => d,
        None => return 0,
    };
    let mut total = 0i64;
    for name in ["data.db", "data.db-wal", "data.db-shm"] {
        if let Ok(md) = std::fs::metadata(dir.join(name)) {
            total += md.len() as i64;
        }
    }
    total
}
/// Сведения о диске для API (буквы, объём, SMART).
pub(crate) fn api_disk_brief(d: &RealDisk) -> Value {
    let total = d.total_bytes;
    let used = total.saturating_sub(d.free_bytes);
    let life = d.drive_life.as_ref();
    json!({
        "id": d.id, "letter": d.code, "name": d.name, "kind": d.kind, "driveType": d.drive_type,
        "target": d.target, "model": d.model, "serialNumber": d.serial, "fileSystem": d.file_system,
        "isSystem": d.is_system,
        "totalBytes": total, "usedBytes": used, "freeBytes": d.free_bytes,
        "usagePercent": if total > 0 { used as f64 * 100.0 / total as f64 } else { 0.0 },
        "temperatureC": d.temperature_c,
        "health": d.health,
        "smartSupported": d.smart_supported,
        "smartSource": if d.smart_source.is_empty() { "unavailable" } else { d.smart_source.as_str() },
        "smartUnavailableReason": d.smart_unavailable_reason,
        "virtualDisk": d.virtual_disk,
        "lifeLeftPercent": life.and_then(|l| l.lifeLeftPercent),
        "powerOnHours": life.and_then(|l| l.powerOnHours),
        "powerCycles": life.and_then(|l| l.powerCycles),
        "unsafeShutdowns": life.and_then(|l| l.unsafeShutdowns),
        "tbwBytes": life.and_then(|l| l.tbwBytes),
    })
}
pub(crate) fn rule_dto(disks: &[RealDisk], row: &rusqlite::Row) -> rusqlite::Result<CleanupRuleDTO> {
    let id: String = row.get(0)?;
    let disk_id: Option<String> = row.get(2)?;
    // порядок колонок = RULE_COLS: id,name,diskId,path,fileTypes,olderThanDays,
    // triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,
    // deleteEmptyFolders,enabled,lastRunAt,lastRunResult,createdAt
    let enabled: bool = row.get(12)?;
    let trig: String = row.get(6)?;
    let interval: Option<i64> = row.get(7)?;
    let last_run: Option<i64> = row.get(13)?;
    let (disk_name, disk_kind) = disk_id
        .as_ref()
        .and_then(|did| disks.iter().find(|d| &d.id == did))
        .map(|d| (Some(d.name.clone()), Some(d.kind.clone())))
        .unwrap_or((None, None));
    let sched_days: Vec<i64> = serde_json::from_str(&row.get::<_, Option<String>>(19)?.unwrap_or_else(|| "[]".into())).unwrap_or_default();
    let sched_time: Option<String> = row.get(20)?;
    let next_run_at = if enabled && trig == "schedule" {
        match crate::engine::parse_hm(&sched_time.clone().unwrap_or_default()) {
            // режим «в HH:MM»: ближайший разрешённый слот после текущего момента
            Some((h, m)) => crate::engine::next_occurrence(db::now_ms(), h, m, &sched_days),
            None => interval
                .map(|h| last_run.unwrap_or_else(db::now_ms) + h * 3_600_000)
                .map(|t| crate::engine::advance_to_allowed_day(t, &sched_days)),
        }
    } else {
        None
    };
    Ok(CleanupRuleDTO {
        id,
        name: row.get(1)?,
        diskId: disk_id,
        diskName: disk_name,
        diskKind: disk_kind,
        path: row.get(3)?,
        fileTypes: row.get(4)?,
        olderThanDays: row.get(5)?,
        triggerType: trig,
        intervalHours: interval,
        usagePercent: row.get(8)?,
        freeSpaceMb: row.get(9)?,
        includeSubfolders: row.get(10)?,
        deleteEmptyFolders: row.get(11)?,
        enabled,
        lastRunAt: last_run,
        lastRunResult: row.get(14)?,
        nextRunAt: next_run_at,
        scheduleDays: sched_days,
        scheduleTime: sched_time,
        kind: row.get::<_, Option<String>>(16)?.unwrap_or_else(|| "files".into()),
        diskIds: serde_json::from_str(&row.get::<_, Option<String>>(17)?.unwrap_or_else(|| "[]".into())).unwrap_or_default(),
        junkCategories: serde_json::from_str(&row.get::<_, Option<String>>(18)?.unwrap_or_else(|| "[]".into())).unwrap_or_default(),
        archiveRuleId: row.get(21)?,
        archiveEnabled: row.get::<_, Option<bool>>(22)?.unwrap_or(false),
        archivePath: row.get::<_, Option<String>>(23)?.unwrap_or_default(),
        archiveFormat: row.get::<_, Option<String>>(24)?.unwrap_or_else(|| "zip".into()),
        archiveLevel: row.get::<_, Option<i64>>(25)?.unwrap_or(6),
        archiveKeep: row.get::<_, Option<i64>>(26)?.unwrap_or(5),
    })
}

pub(crate) const RULE_COLS: &str = "id,name,diskId,path,fileTypes,olderThanDays,triggerType,intervalHours,usagePercent,freeSpaceMb,includeSubfolders,deleteEmptyFolders,enabled,lastRunAt,lastRunResult,createdAt,kind,diskIds,junkCategories,scheduleDays,scheduleTime,archiveRuleId,archiveEnabled,archivePath,archiveFormat,archiveLevel,archiveKeep";

/// Список из тела запроса: массив строк (или пусто).
pub(crate) fn json_list(body: &Value, key: &str) -> String {
    let v: Vec<String> = body.get(key).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    serde_json::to_string(&v).unwrap_or_else(|_| "[]".into())
}
pub(crate) fn archive_dto(row: &rusqlite::Row) -> rusqlite::Result<ArchiveRuleDTO> {
    Ok(ArchiveRuleDTO {
        id: row.get(0)?,
        name: row.get(1)?,
        sourcePath: row.get(2)?,
        targetPath: row.get(3)?,
        fileTypes: row.get(4)?,
        dateSource: row.get(5)?,
        intervalHours: row.get(6)?,
        enabled: row.get(7)?,
        lastRunAt: row.get(8)?,
        lastRunResult: row.get(9)?,
        scheduleDays: serde_json::from_str(&row.get::<_, String>(10).unwrap_or_default()).unwrap_or_default(),
        scheduleTime: row.get(11)?,
        triggerType: row.get(12)?,
        deviceKey: row.get(13)?,
        originalAction: row.get(14)?,
        archiveMode: row.get(15)?,
        structure: row.get(16)?,
        archiveName: row.get(17)?,
        zipLevel: row.get(18)?,
        retentionMode: row.get(19)?,
        retentionValue: row.get(20)?,
        compressFormat: row.get(21)?,
        quietStart: row.get(22)?,
        quietEnd: row.get(23)?,
        minFreeMb: row.get(24)?,
        versioning: row.get::<_, i64>(25)? != 0,
        versionKeepMode: row.get(26)?,
        versionKeepValue: row.get(27)?,
        runState: row.get(28)?,
        runProgress: row.get(29)?,
        versionSource: row.get(30)?,
        versionTrigger: row.get(31)?,
    })
}

pub(crate) const ARCH_COLS: &str = "id,name,sourcePath,targetPath,fileTypes,dateSource,intervalHours,enabled,lastRunAt,lastRunResult,scheduleDays,scheduleTime,triggerType,deviceKey,originalAction,COALESCE(archiveMode,'plain'),COALESCE(structure,'ymd'),COALESCE(archiveName,''),COALESCE(zipLevel,6),COALESCE(retentionMode,'none'),COALESCE(retentionValue,0),COALESCE(compressFormat,'zip'),COALESCE(quietStart,''),COALESCE(quietEnd,''),COALESCE(minFreeMB,0),COALESCE(versioning,0),COALESCE(versionKeepMode,'count'),COALESCE(versionKeepValue,10),COALESCE(runState,'idle'),COALESCE(runProgress,0),COALESCE(versionSource,''),COALESCE(versionTrigger,'schedule')";
pub(crate) fn index_dto_for(conn: &rusqlite::Connection, d: &RealDisk) -> IndexDTO {
    let (enabled, watch, files, total, db_mb, last_scan, dur, status): (bool, bool, i64, i64, f64, Option<i64>, f64, String) = conn
        .query_row(
            "SELECT enabled,watchChanges,filesCount,totalBytes,dbSizeMb,lastScanAt,scanDurationSec,status FROM DiskIndex WHERE diskId=?1",
            [&d.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
        )
        .unwrap_or((false, false, 0, 0, 0.0, None, 0.0, "idle".into()));
    IndexDTO {
        diskId: d.id.clone(),
        diskName: d.name.clone(),
        diskTarget: d.target.clone(),
        diskKind: d.kind.clone(),
        enabled,
        watchChanges: watch,
        filesCount: files,
        totalBytes: total,
        dbSizeMb: db_mb,
        lastScanAt: last_scan,
        scanDurationSec: dur,
        status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;

    #[test]
    fn letter_of_extracts_drive_letter() {
        assert_eq!(letter_of("C:\\Users"), Some("C:".to_string()));
        assert_eq!(letter_of("c:\\x"), Some("C:".to_string())); // приводится к верхнему регистру
        assert_eq!(letter_of(""), None);
        assert_eq!(letter_of("x"), None); // короче 2 символов
        assert_eq!(letter_of("\\\\server\\share"), None); // первый символ не буква
        assert_eq!(letter_of("123"), None);
    }

    #[test]
    fn find_disk_matches_by_id_or_code() {
        let a = testkit::fake_disk("id-a", "A:", "A:\\", "local");
        let b = testkit::fake_disk("id-b", "B:", "B:\\", "local");
        let disks = [a, b];
        assert!(find_disk(&disks, "id-a").is_some());
        assert!(find_disk(&disks, "B:").is_some()); // по code
        assert!(find_disk(&disks, "nope").is_none());
    }

    #[test]
    fn junk_targets_filters_by_category_kind() {
        let local = testkit::fake_disk("l1", "L:", "L:\\", "local");
        let net = testkit::fake_disk("n1", "N:", "\\\\srv\\share", "network");
        let sel = [local, net];
        // сетевая категория (network_only) → только сетевые диски
        let t = junk_targets("net-temp", &sel);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].kind, "network");
        // локальная категория → только локальные диски
        let t2 = junk_targets("win-temp", &sel);
        assert_eq!(t2.len(), 1);
        assert_eq!(t2[0].kind, "local");
    }

    #[test]
    fn junk_path_label_forms() {
        // несколько корзин → «$Recycle.Bin (C:, D:)»
        let lbl = junk_path_label(
            "$Recycle.Bin",
            &["C:\\$Recycle.Bin".to_string(), "D:\\$Recycle.Bin".to_string()],
        );
        assert_eq!(lbl, "$Recycle.Bin (C:, D:)");
        // обычные пути → через « · »
        let lbl2 = junk_path_label("X", &["C:\\a".to_string(), "C:\\b".to_string()]);
        assert_eq!(lbl2, "C:\\a · C:\\b");
        // пусто → статичная подпись из справочника
        assert_eq!(junk_path_label("статично", &[]), "статично");
    }

    #[test]
    fn json_list_extracts_string_array() {
        let body = json!({"diskIds": ["a", "b", 3, null]});
        assert_eq!(json_list(&body, "diskIds"), "[\"a\",\"b\"]"); // не-строки отброшены
        assert_eq!(json_list(&json!({}), "diskIds"), "[]"); // ключа нет
    }

    #[test]
    fn api_disk_brief_maps_fields() {
        let d = testkit::fake_disk("id1", "C:", "C:\\", "local");
        let v = api_disk_brief(&d);
        assert_eq!(v["id"], "id1");
        assert_eq!(v["letter"], "C:");
        assert_eq!(v["totalBytes"], 1_000_000_000);
        assert_eq!(v["freeBytes"], 500_000_000);
        assert_eq!(v["usedBytes"], 500_000_000); // total - free
        assert!((v["usagePercent"].as_f64().unwrap() - 50.0).abs() < 1e-9);
    }

    #[test]
    fn disk_dto_maps_disk() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let d = testkit::fake_disk("id1", "C:", "C:\\", "local");
        let dto = disk_dto(&conn, &d, vec![]);
        assert_eq!(dto.id, "id1");
        assert_eq!(dto.code, "C:");
        assert_eq!(dto.usedBytes, 500_000_000);
        assert_eq!(dto.freeBytes, 500_000_000);
        assert!((dto.usagePercent - 50.0).abs() < 1e-9);
        assert_eq!(dto.latencyMs, 0.0); // не network
        assert!(!dto.scanSlow);
        assert!(dto.sparkline.is_empty());
    }
}
