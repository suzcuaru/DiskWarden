// Ключ шифрования БД (SQLCipher) — стабильный машинный ключ.
//
// Источники (первый доступный; выбор запоминается в data_dir\dbkey.source):
//   disk   — серийный номер системного диска: загрузочный раздел
//            (Win32_DiskPartition, BootPartition=True) → его диск (Win32_DiskDrive)
//   guid   — MachineGuid (HKLM\SOFTWARE\Microsoft\Cryptography) — уникальный
//            id системы, если серийник диска получить не удалось
//   static — встроенная константа (последний резерв, чтобы база всегда открывалась)
// На Linux — /etc/machine-id, затем константа.
//
// Строка источника → SHA-256 → PRAGMA key = "x'<64 hex>'" (raw-ключ 32 байта).
// Ключ не меняется при перезапусках, обновлениях и переустановках программы:
// серийник диска и MachineGuid переживают всё это. Пометка dbkey.source
// фиксирует выбор первого открытия: временный сбой WMI при следующем запуске
// не сменит ключ и не заблокирует базу.

use rusqlite::Connection;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// База мигрирована с незашифрованной при этом запуске (для записи в журнал).
pub static MIGRATED: AtomicBool = AtomicBool::new(false);

/// Попытка миграции уже была в этом процессе: повторные попытки при каждой
/// проверке только переписывали бы базу и заваливали журнал событиями.
static ATTEMPTED: AtomicBool = AtomicBool::new(false);

static KEY: OnceLock<String> = OnceLock::new();

const STATIC_FALLBACK: &str = "DiskWarden-DB-Static-Key";

fn key_hex() -> &'static str {
    KEY.get_or_init(|| {
        let raw = source_value();
        let digest = <sha2::Sha256 as sha2::Digest>::digest(raw.as_bytes());
        digest.iter().map(|b| format!("{b:02X}")).collect()
    })
}

/// Значение ключа-источника: пометка первого выбора или цепочка по приоритету.
fn source_value() -> String {
    let marker = crate::db::data_dir().map(|d| d.join("dbkey.source"));
    // 1. зафиксированный при первом открытии источник
    if let Some(p) = &marker {
        if let Ok(saved) = std::fs::read_to_string(p) {
            if let Some(v) = source_by_name(saved.trim()) {
                return v;
            }
        }
    }
    // 2. цепочка по убыванию надёжности
    for name in ["disk", "guid", "static"] {
        if let Some(v) = source_by_name(name) {
            if let Some(p) = &marker {
                let _ = std::fs::write(p, name);
            }
            return v;
        }
    }
    STATIC_FALLBACK.to_string()
}

#[cfg(windows)]
fn source_by_name(name: &str) -> Option<String> {
    match name {
        "disk" => disk_serial(),
        "guid" => machine_guid(),
        "static" => Some(STATIC_FALLBACK.to_string()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn source_by_name(name: &str) -> Option<String> {
    match name {
        "disk" => machine_id(), // на Linux «серийник диска» не читаем — machine-id
        "static" => Some(STATIC_FALLBACK.to_string()),
        _ => None,
    }
}

/// Серийный номер системного диска через WMI: раздел с BootPartition=True
/// (на системном диске это «Зарезервировано системой») → его физический диск.
#[cfg(windows)]
fn disk_serial() -> Option<String> {
    use serde::Deserialize;
    #[derive(Deserialize)]
    struct Partition {
        #[allow(non_snake_case)]
        DiskIndex: u32,
    }
    #[derive(Deserialize)]
    struct Drive {
        #[allow(non_snake_case)]
        SerialNumber: Option<String>,
    }
    let com = wmi::COMLibrary::new().ok()?;
    let wmi = wmi::WMIConnection::new(com).ok()?;
    let parts: Vec<Partition> = wmi
        .raw_query("SELECT DiskIndex FROM Win32_DiskPartition WHERE BootPartition = True")
        .ok()?;
    let idx = parts.first()?.DiskIndex;
    let drives: Vec<Drive> = wmi
        .raw_query(&format!(
            "SELECT SerialNumber FROM Win32_DiskDrive WHERE Index = {idx}"
        ))
        .ok()?;
    let s = drives.first()?.SerialNumber.clone()?;
    // нормализация: пробелы/разделители убираем, регистр фиксируем —
    // форма вывода WMI может отличаться, важно лишь её постоянство
    let s: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_uppercase();
    if s.is_empty() { None } else { Some(format!("dw-disk:{s}")) }
}

/// MachineGuid — уникальный id системы (HKLM\SOFTWARE\Microsoft\Cryptography).
#[cfg(windows)]
fn machine_guid() -> Option<String> {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 96];
    let mut len = buf.len() as u32;
    let res = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Cryptography"),
            w!("MachineGuid"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if res.is_err() {
        return None;
    }
    let end = (len as usize / 2).saturating_sub(1).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..end]);
    let s = s.trim().to_string();
    if s.is_empty() { None } else { Some(format!("dw-guid:{s}")) }
}

/// Linux: /etc/machine-id (или dbus-эквивалент) — уникальный id системы.
#[cfg(not(windows))]
fn machine_id() -> Option<String> {
    for p in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
        if let Ok(s) = std::fs::read_to_string(p) {
            let s = s.trim().to_string();
            if !s.is_empty() {
                return Some(format!("dw-machine:{s}"));
            }
        }
    }
    None
}

/// Задать ключ SQLCipher — первым оператором соединения, до любых запросов.
pub fn apply_key(conn: &Connection) {
    // Читаемая НЕпустая база — legacy до 2.8.4: ключ применять не нужно,
    // SQLCipher прочитал бы её как шифр и упал с NotADatabase; её шифрует
    // migrate_if_plain при следующем запуске.
    // Пустая база (новая установка) ключится сразу — чтобы база была
    // зашифрована с первого запуска, а не после повторного цикла миграции.
    let legacy_plain = conn
        .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)
        .unwrap_or(false);
    if legacy_plain {
        return;
    }
    let hex = key_hex();
    // raw-ключ: 32 байта в hex-нотации x'...'
    let _ = conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"));
}

/// Миграция старой незашифрованной базы на SQLCipher (один раз при обновлении
/// с версии до 2.8.4). План Б — экспорт через sqlcipher_export в новый файл с
/// последующей подменой: при сбое старый файл не трогается.
pub fn migrate_if_plain(path: &Path) {
    // одна попытка на процесс — иначе цикл «мигрировали, но не зашифровали»
    // повторялся бесконечно, каждый раз переписывая базу целиком
    if ATTEMPTED.swap(true, Ordering::SeqCst) {
        return;
    }
    if !path.exists() {
        return;
    }
    // Незашифрованная база без ключа читается; зашифрованная отвечает NOTADB.
    let plain = match Connection::open(path) {
        Ok(c) => c,
        Err(_) => return,
    };
    let is_plain = plain
        .query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok();
    if !is_plain {
        return; // уже зашифрована — готово
    }
    // слить WAL в основной файл, чтобы не потерять последние данные
    let _ = plain.pragma_update(None, "wal_checkpoint", "TRUNCATE");
    drop(plain);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
    // зашифрованная копия рядом, затем подмена
    let new = path.with_extension("db-new");
    let _ = std::fs::remove_file(&new);
    let conn = match Connection::open(&new) {
        Ok(c) => c,
        Err(_) => return,
    };
    // свежий пустой файл ключится НАПРЯМУЮ: apply_key пропустил бы ключ
    // (пустая база читается — срабатывает его plain-эвристика), экспорт
    // ушёл бы в незашифрованный файл, и миграция повторялась бы бесконечно
    let hex = key_hex();
    let _ = conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"));
    let plain_path = path.to_string_lossy().replace('\'', "''");
    let ok = conn
        .execute_batch(&format!(
            "ATTACH DATABASE '{plain_path}' AS plain KEY '';
             SELECT sqlcipher_export('main', 'plain');
             DETACH DATABASE plain;"
        ))
        .is_ok();
    drop(conn);
    // проверка результата: без ключа новый файл открываться НЕ должен
    // (зашифрован). Если читается — экспорт не зашифровал данные,
    // подменять базу нельзя.
    let encrypted = Connection::open(&new)
        .map(|c| c.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(())).is_err())
        .unwrap_or(true);
    if ok && encrypted {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::rename(&new, path);
        MIGRATED.store(true, Ordering::SeqCst);
    } else {
        let _ = std::fs::remove_file(&new);
    }
}
