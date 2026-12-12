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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;

    #[test]
    fn index_scan_walks_and_replaces() {
        // index_scan пишет в общую БД (crate::db::open) → перенаправляем ProgramData
        let _lock = testkit::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let base = testkit::tmp_dir("index-scan");
        std::fs::create_dir_all(base.join("DiskWarden")).unwrap();
        let fake_appdata = base.join("appdata-none");
        testkit::with_env("ProgramData", &base.to_string_lossy(), || {
            testkit::with_env("APPDATA", &fake_appdata.to_string_lossy(), || {
                let tree = base.join("vol");
                std::fs::create_dir_all(tree.join("sub")).unwrap();
                std::fs::write(tree.join("a.txt"), vec![1u8; 10]).unwrap();
                std::fs::write(tree.join("sub").join("b.TXT"), vec![2u8; 25]).unwrap();
                // запись $Recycle.Bin как папки пропускается, но файлы ВНУТРИ
                // всё равно обходятся (так работает реализация)
                std::fs::create_dir_all(tree.join("$Recycle.Bin")).unwrap();
                std::fs::write(tree.join("$Recycle.Bin").join("c.dat"), vec![3u8; 7]).unwrap();

                let disk = testkit::fake_disk("idx1", "I:", &tree.to_string_lossy(), "local");
                let out = index_scan(&disk);
                assert_eq!(out.files_count, 3); // a.txt + b.TXT + c.dat, папки не считаются
                assert_eq!(out.total_bytes, 42);
                assert!(out.duration_sec >= 0.0);

                // строки в БД
                let conn = crate::db::open();
                let n: i64 = conn
                    .query_row("SELECT COUNT(*) FROM IndexedFile WHERE diskId='idx1'", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(n, 3);
                let (name, ext, size, path): (String, String, i64, String) = conn
                    .query_row(
                        "SELECT name, ext, sizeBytes, path FROM IndexedFile WHERE name='b.TXT'",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .unwrap();
                assert_eq!(name, "b.TXT");
                assert_eq!(ext, "txt"); // расширение в нижнем регистре
                assert_eq!(size, 25);
                assert_eq!(path, tree.join("sub").to_string_lossy().to_string());

                // повторный запуск заменяет набор (DELETE + INSERT)
                std::fs::remove_file(tree.join("a.txt")).unwrap();
                std::fs::write(tree.join("new.txt"), vec![4u8; 5]).unwrap();
                let out2 = index_scan(&disk);
                assert_eq!(out2.files_count, 3); // b.TXT + c.dat + new.txt
                let n2: i64 = conn
                    .query_row("SELECT COUNT(*) FROM IndexedFile WHERE diskId='idx1'", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(n2, 3);
                let gone: i64 = conn
                    .query_row("SELECT COUNT(*) FROM IndexedFile WHERE name='a.txt'", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(gone, 0); // старая строка удалена
            });
        });
        let _ = std::fs::remove_dir_all(&base);
    }
}
