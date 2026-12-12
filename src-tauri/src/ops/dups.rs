// Поиск дубликатов: группировка по размеру → сравнение sha256.

use crate::db::new_id;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use super::{mtime_ms, MB};
fn sha256_file(p: &Path) -> Option<String> {
    let mut h = Sha256::new();
    let mut f = fs::File::open(p).ok()?;
    let mut buf = vec![0u8; 1024 * 1024];
    use std::io::Read;
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(format!("{:x}", h.finalize()))
}

pub struct DupGroupOut {
    pub id: String,
    pub hash: String,
    pub file_name: String,
    pub files: Vec<(String, i64, i64)>, // path, size, modifiedAt
    pub wasted: i64,
}
/// Поиск дубликатов сразу по нескольким корням: одинаковые файлы на разных дисках
/// попадают в одну группу.
pub fn scan_duplicates_many(roots: &[PathBuf], min_size_mb: i64) -> (i64, Vec<DupGroupOut>) {
    let min_size = min_size_mb.max(1) * MB;
    let mut scanned = 0i64;
    let mut by_size: std::collections::HashMap<i64, Vec<(PathBuf, i64)>> = std::collections::HashMap::new();

    let roots: Vec<PathBuf> = if roots.is_empty() { vec![PathBuf::from(".")] } else { roots.to_vec() };
    for e in roots
        .iter()
        .flat_map(|r| WalkDir::new(r).into_iter().filter_map(|e| e.ok()))
        .collect::<Vec<_>>()
    {
        if !e.file_type().is_file() {
            continue;
        }
        scanned += 1;
        if let Ok(md) = fs::metadata(e.path()) {
            let sz = md.len() as i64;
            if sz >= min_size {
                by_size.entry(sz).or_default().push((e.path().to_path_buf(), mtime_ms(&md)));
            }
        }
    }

    let mut groups = Vec::new();
    for (sz, files) in by_size {
        if files.len() < 2 {
            continue;
        }
        // полный sha256 внутри групп одинакового размера
        let mut by_hash: std::collections::HashMap<String, Vec<(PathBuf, i64)>> = std::collections::HashMap::new();
        for (p, m) in &files {
            if let Some(h) = sha256_file(p) {
                by_hash.entry(h).or_default().push((p.clone(), *m));
            }
        }
        for (h, mut fl) in by_hash {
            if fl.len() < 2 {
                continue;
            }
            fl.sort_by_key(|(p, _)| p.to_string_lossy().to_string());
            let name = fl[0]
                .0
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            groups.push(DupGroupOut {
                id: format!("dup-{}", new_id()),
                hash: format!("sha256:{}…{}", &h[..12.min(h.len())], &h[h.len().saturating_sub(4)..]),
                file_name: name,
                wasted: sz * (fl.len() as i64 - 1),
                files: fl
                    .iter()
                    .map(|(p, m)| (p.to_string_lossy().to_string(), sz, *m))
                    .collect(),
            });
        }
    }
    groups.sort_by(|a, b| b.wasted.cmp(&a.wasted));
    (scanned, groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;
    use std::io::Write;

    const MB1: i64 = 1_048_576;

    fn write_bytes(p: &Path, bytes: usize) {
        let mut f = fs::File::create(p).unwrap();
        let mut w = std::io::BufWriter::new(f);
        let buf = vec![0u8; MB1 as usize];
        for _ in 0..(bytes + MB1 as usize - 1) / MB1 as usize {
            w.write_all(&buf).unwrap();
        }
        w.flush().unwrap();
    }

    // ───────────── sha256_file ─────────────

    #[test]
    fn sha256_file_known_vectors() {
        let tree = testkit::tmp_dir("dups-hash");
        std::fs::write(tree.join("abc.txt"), b"abc").unwrap();
        assert_eq!(
            sha256_file(&tree.join("abc.txt")).as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        std::fs::write(tree.join("empty.txt"), b"").unwrap();
        assert_eq!(
            sha256_file(&tree.join("empty.txt")).as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        // отсутствующий файл → None (без паники)
        assert!(sha256_file(&tree.join("nope.txt")).is_none());
    }

    // ───────────── scan_duplicates_many ─────────────

    #[test]
    fn duplicates_identical_files_grouped() {
        let tree = testkit::tmp_dir("dups-group");
        let payload = vec![7u8; MB1 as usize];
        std::fs::write(tree.join("a.bin"), &payload).unwrap();
        std::fs::write(tree.join("b.bin"), &payload).unwrap();
        // тот же размер, другое содержимое → разные sha256 → не группируется
        let mut other = payload.clone();
        other[0] ^= 0xFF;
        std::fs::write(tree.join("c.bin"), &other).unwrap();

        let (scanned, groups) = scan_duplicates_many(&[tree.clone()], 1);
        assert_eq!(scanned, 3); // все три файлы посчитаны
        assert_eq!(groups.len(), 1); // только пара a+b
        let g = &groups[0];
        assert_eq!(g.files.len(), 2);
        assert_eq!(g.wasted, MB1); // size * (n - 1)
        assert_eq!(g.id.starts_with("dup-"), true);
        // формат хэша: "sha256:" + 12 симв + "…" + 4 симв = 24
        assert!(g.hash.starts_with("sha256:"));
        assert!(g.hash.contains('…'));
        assert_eq!(g.hash.chars().count(), 24);
        // имена внутри группы отсортированы по пути → a.bin первое
        assert_eq!(g.file_name, "a.bin");
        for (p, sz, mtime) in &g.files {
            assert!(p.ends_with("a.bin") || p.ends_with("b.bin"));
            assert_eq!(*sz, MB1);
            assert!(*mtime > 0);
        }
    }

    #[test]
    fn duplicates_across_roots_group_together() {
        let t1 = testkit::tmp_dir("dups-root1");
        let t2 = testkit::tmp_dir("dups-root2");
        let payload = vec![9u8; MB1 as usize];
        std::fs::write(t1.join("x.bin"), &payload).unwrap();
        std::fs::write(t2.join("y.bin"), &payload).unwrap();
        let (scanned, groups) = scan_duplicates_many(&[t1.clone(), t2.clone()], 1);
        assert_eq!(scanned, 2);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files.len(), 2);
        assert_eq!(groups[0].wasted, MB1);
    }

    #[test]
    fn duplicates_min_size_clamped_to_one_mb() {
        // min_size_mb = 0 → минимум 1 МБ: пара 1МБ всё равно группируется
        let tree = testkit::tmp_dir("dups-clamp");
        let payload = vec![3u8; MB1 as usize];
        std::fs::write(tree.join("p1.bin"), &payload).unwrap();
        std::fs::write(tree.join("p2.bin"), &payload).unwrap();
        let (_, groups) = scan_duplicates_many(&[tree.clone()], 0);
        assert_eq!(groups.len(), 1);
    }

    #[test]
    fn duplicates_small_files_ignored_but_counted() {
        // одинаковые, но меньше минимального размера — в группы не попадают
        let tree = testkit::tmp_dir("dups-small");
        std::fs::write(tree.join("s1.bin"), vec![1u8; 100_000]).unwrap();
        std::fs::write(tree.join("s2.bin"), vec![1u8; 100_000]).unwrap();
        let (scanned, groups) = scan_duplicates_many(&[tree.clone()], 1);
        assert_eq!(scanned, 2); // учтены в общем счётчике
        assert!(groups.is_empty());
    }

    #[test]
    fn duplicates_missing_root_counts_zero() {
        // несуществующий корень: обход молча пуст, без паники
        let (scanned, groups) = scan_duplicates_many(&[PathBuf::from(r"Z:\definitely-not-here")], 1);
        assert_eq!(scanned, 0);
        assert!(groups.is_empty());
    }
}
