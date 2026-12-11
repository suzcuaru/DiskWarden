// Индексация тома в поисковый индекс: обход без блокировки БД, запись одной транзакцией.

use crate::db::new_id;
use crate::dto::RealDisk;
use rusqlite::params;
use std::fs;
use std::path::PathBuf;
use walkdir::WalkDir;

use super::mtime_ms;
pub struct IndexScanOut {
    pub files_count: i64,
    pub total_bytes: i64,
    pub duration_sec: f64,
}

/// Реальное сканирование тома в поисковый индекс.
/// ВАЖНО: обход выполняется БЕЗ блокировки общей БД (иначе API замирает на
/// минуты), запись — отдельным соединением в одной транзакции.
pub fn index_scan(disk: &RealDisk) -> IndexScanOut {
    let t0 = std::time::Instant::now();
    let root = PathBuf::from(&disk.target);
    let mut count = 0i64;
    let mut bytes = 0i64;

    // 1) обход — без БД
    struct Rec { id: String, path: String, name: String, ext: String, size: i64, mtime: i64 }
    let mut recs: Vec<Rec> = Vec::new();
        for e in WalkDir::new(&root)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let p = e.path();
            // системные каталоги пропускаем
            if e.file_type().is_dir() {
                let n = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
                if n == "$recycle.bin" || n == "system volume information" {
                    continue;
                }
            }
            if !e.file_type().is_file() {
                continue;
            }
            let Ok(md) = fs::metadata(p) else { continue };
            let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let parent = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
            recs.push(Rec { id: new_id(), path: parent, name, ext, size: md.len() as i64, mtime: mtime_ms(&md) });
            count += 1;
            bytes += md.len() as i64;
        }

    // 2) запись — отдельное соединение, одной транзакцией
    let mut conn = crate::db::open();
    let tx = conn.transaction().unwrap();
    tx.execute("DELETE FROM IndexedFile WHERE diskId=?1", [&disk.id]).unwrap();
    {
        let mut stmt = tx
            .prepare("INSERT INTO IndexedFile(id,diskId,path,name,ext,sizeBytes,modifiedAt) VALUES(?1,?2,?3,?4,?5,?6,?7)")
            .unwrap();
        for r in &recs {
            let _ = stmt.execute(params![r.id, disk.id, r.path, r.name, r.ext, r.size, r.mtime]);
        }
    }
    tx.commit().unwrap();

    IndexScanOut { files_count: count, total_bytes: bytes, duration_sec: t0.elapsed().as_secs_f64() }
}
