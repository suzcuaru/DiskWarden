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
