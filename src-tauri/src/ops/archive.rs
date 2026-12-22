// Архивация по правилам: перемещение файлов в target\ГГГГ\ММ\ДД\ + index.MD
// на каждом уровне (глобальный / год / месяц / день).

use crate::db::{log_event, now_ms};
use crate::dto::ArchiveMovedFile;
use rusqlite::{params, Connection as Conn};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use super::cleanup::match_ext;
use super::{mtime_ms, GB, MB};
/// Файлы, попадающие под правило архивации (реальный листинг sourcePath).
fn archive_candidates(rule_id: &str, conn: &Conn) -> Option<(String, String, String, String, String, String)> {
    conn.query_row(
        "SELECT name, sourcePath, targetPath, fileTypes, dateSource, originalAction FROM ArchiveRule WHERE id=?1",
        [rule_id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        },
    )
    .ok()
}

fn list_candidates(src: &Path, file_types: &str) -> Vec<(PathBuf, i64, i64)> {
    let mut out = Vec::new();
    for e in WalkDir::new(src).max_depth(4).into_iter().filter_map(|e| e.ok()) {
        if !e.file_type().is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if !match_ext(&name, file_types) {
            continue;
        }
        if let Ok(md) = fs::metadata(e.path()) {
            out.push((e.path().to_path_buf(), md.len() as i64, mtime_ms(&md)));
        }
    }
    out
}

fn iso_ms(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

fn fmt_md_size(n: i64) -> String {
    if n >= GB {
        format!("{:.1} ГБ", n as f64 / GB as f64)
    } else {
        format!("{} МБ", (n as f64 / MB as f64).round() as i64)
    }
}

const MONTHS_RU: [&str; 12] = [
    "Январь", "Февраль", "Март", "Апрель", "Май", "Июнь",
    "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь",
];

/// Превью архивации: какие реальные файлы будут перемещены + индексы index.MD.
pub fn archive_preview(conn: &Conn, rule_id: &str) -> Option<(String, String, i64, String, i64, Vec<ArchiveMovedFile>, String, String, String, String)> {
    let (name, src, dst, file_types, _date_source, _action) = archive_candidates(rule_id, conn)?;
    let files = list_candidates(Path::new(&src), &file_types);

    let now = chrono::Local::now();
    let year = now.format("%Y").to_string();
    let month = now.format("%m").to_string();
    let day = now.format("%d").to_string();
    let day_n: i64 = day.parse().unwrap_or(1);

    let moved: Vec<ArchiveMovedFile> = files
        .iter()
        .map(|(p, sz, m)| ArchiveMovedFile {
            name: p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
            size: *sz,
            fromPath: p.to_string_lossy().to_string(),
            toPath: format!(r"{}\{}\{}\{}\{}", dst, year, month, day, p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()),
            date: iso_ms(*m),
        })
        .take(200)
        .collect();

    let total: i64 = moved.iter().map(|f| f.size).sum();
    let list_md = moved
        .iter()
        .map(|f| format!("- [[{}|{}]] — {}", f.toPath, f.name, fmt_md_size(f.size)))
        .collect::<Vec<_>>()
        .join("\n");

    let global_index = format!(
        "# DiskWarden · Глобальный архивный индекс\n\nКорень архива: `{dst}`\nПравило: **{name}** · фильтр: `{file_types}`\n\n## Годы\n\n- [[{dst}\\{year}\\index.MD|{year}]] — текущий год\n\n> Индексы обновляются движком DiskWarden после каждой архивации."
    );
    let month_idx: usize = now.format("%m").to_string().parse::<usize>().unwrap_or(1) - 1;
    let year_index = format!(
        "# Архив {year} · {dst}\n\n## Месяцы\n\n- [[{dst}\\{year}\\{month}\\index.MD|{}]]\n\n> Всего файлов за {year}: {} · объём: {}",
        MONTHS_RU[month_idx.min(11)],
        moved.len(),
        fmt_md_size(total)
    );
    let month_index = format!(
        "# {} {year}\n## Дни\n\n- [[{dst}\\{year}\\{month}\\{day}\\index.MD|{d} число — сегодня]]\n\n> Файлов за месяц: {}",
        MONTHS_RU[month_idx.min(11)],
        moved.len(),
        d = day_n
    );
    let day_index = format!(
        "# {day}.{month}.{year} · {dst}\\{year}\\{month}\\{day}\n\n## Файлы\n\n{list_md}\n\n---\n*Создано автоматически движком DiskWarden · {}*",
        now.format("%d.%m.%Y %H:%M")
    );

    Some((
        name,
        global_index,
        year.parse().unwrap_or(2026),
        month,
        day_n,
        moved,
        year_index,
        month_index,
        day_index,
        dst,
    ))
}

/// Реальная архивация: перемещение файлов в target\ГГГГ\ММ\ДД\ + index.MD.
pub fn archive_run(conn: &Conn, rule_id: &str) -> Option<(i64, i64, i64, Vec<ArchiveMovedFile>, Vec<String>)> {
    archive_run_with(conn, rule_id, None, None)
}

/// То же, но с подменой источника/действия на один запуск (нужно для MTP:
/// клиент сначала копирует файлы телефона в локальный staging, затем архивирует
/// уже его; originals при этом обрабатывает клиент через Shell COM).
pub fn archive_run_with(
    conn: &Conn,
    rule_id: &str,
    source_override: Option<&str>,
    action_override: Option<&str>,
) -> Option<(i64, i64, i64, Vec<ArchiveMovedFile>, Vec<String>)> {
    let t0 = std::time::Instant::now();
    let (name, src_rule, dst, file_types, date_source, action_rule) = archive_candidates(rule_id, conn)?;
    let src = crate::disks::resolve_net_path(source_override.filter(|s| !s.trim().is_empty()).unwrap_or(&src_rule));
    let dst = crate::disks::resolve_net_path(&dst);
    let action = action_override.filter(|s| !s.trim().is_empty()).unwrap_or(&action_rule);
    let files = list_candidates(Path::new(&src), &file_types);

    let now = chrono::Local::now();
    let year = now.format("%Y").to_string();
    let month = now.format("%m").to_string();
    let day = now.format("%d").to_string();
    let day_dir = format!(r"{}\{}\{}\{}", dst, year, month, day);
    let _ = fs::create_dir_all(&day_dir);

    let mut moved: Vec<ArchiveMovedFile> = Vec::new();
    let mut moved_bytes = 0i64;

    for (p, sz, m) in &files {
        let fname = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let to = PathBuf::from(&day_dir).join(&fname);
        let ok = match action {
            // копия в архив, оригинал остаётся на месте
            "keep" => fs::copy(p, &to).is_ok(),
            // копия в архив, затем удаление оригинала
            "delete" => fs::copy(p, &to).map(|_| ()).and_then(|_| fs::remove_file(p)).is_ok(),
            // по умолчанию — перемещение: rename, при跨界 томах копия + удаление
            _ => {
                if fs::rename(p, &to).is_ok() {
                    true
                } else {
                    fs::copy(p, &to).map(|_| ()).and_then(|_| fs::remove_file(p)).is_ok()
                }
            }
        };
        if ok {
            moved_bytes += sz;
            let date = if date_source == "moved" { iso_ms(now_ms()) } else { iso_ms(*m) };
            moved.push(ArchiveMovedFile {
                name: fname.clone(),
                size: *sz,
                fromPath: p.to_string_lossy().to_string(),
                toPath: to.to_string_lossy().to_string(),
                date,
            });
        }
    }

    // index.MD на всех уровнях
    let list_md = moved
        .iter()
        .map(|f| format!("- [[{}|{}]] — {}", f.toPath, f.name, fmt_md_size(f.size)))
        .collect::<Vec<_>>()
        .join("\n");
    let day_index = format!(
        "# {day}.{month}.{year} · {dst}\\{year}\\{month}\\{day}\n\n## Файлы\n\n{list_md}\n\n---\n*Создано автоматически движком DiskWarden · {}*",
        now.format("%d.%m.%Y %H:%M")
    );
    let indexes = [
        format!(r"{}\index.MD", dst),
        format!(r"{}\{}\index.MD", dst, year),
        format!(r"{}\{}\{}\index.MD", dst, year, month),
        format!(r"{}\{}\{}\{}\index.MD", dst, year, month, day),
    ];
    for (i, path) in indexes.iter().enumerate() {
        if i == 3 {
            let _ = fs::write(path, &day_index);
        } else if !Path::new(path).exists() {
            let _ = fs::write(path, "");
        }
    }

    let action_word = match action {
        "keep" => "Скопировано",
        "delete" => "Скопировано и удалено оригиналов",
        _ => "Перемещено",
    };
    let result_text = format!(
        "{}: {} файлов ({}), создано 4 индексов index.MD",
        action_word,
        moved.len(),
        fmt_md_size(moved_bytes)
    );
    let _ = conn.execute(
        "UPDATE ArchiveRule SET lastRunAt=?1, lastRunResult=?2 WHERE id=?3",
        params![now_ms(), result_text, rule_id],
    );
    log_event(
        conn,
        "archive",
        "success",
        &format!("Архивация «{name}»: {result_text}"),
        Some(&format!(r#"{{"source":"{src}","target":"{dst}","files":{},"movedBytes":{}}}"#, moved.len(), moved_bytes)),
    );

    Some((
        moved.len() as i64,
        moved_bytes,
        t0.elapsed().as_millis() as i64,
        moved,
        indexes.to_vec(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testkit;

    #[test]
    fn list_candidates_filters_by_type() {
        let dir = testkit::tmp_dir("archive-cands");
        std::fs::write(dir.join("a.tmp"), vec![1u8; 10]).unwrap();
        std::fs::write(dir.join("b.log"), vec![2u8; 20]).unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("c.tmp"), vec![3u8; 30]).unwrap();

        // "*.tmp" → только .tmp (включая подкаталог)
        let cands = list_candidates(&dir, "*.tmp");
        assert_eq!(cands.len(), 2);
        assert!(cands.iter().all(|(p, _, _)| p.extension().map(|e| e == "tmp").unwrap_or(false)));
        // "*" → все три файла
        assert_eq!(list_candidates(&dir, "*").len(), 3);
        // размер корректен
        let a = cands.iter().find(|(p, _, _)| p.file_name().unwrap().to_string_lossy() == "a.tmp").unwrap();
        assert_eq!(a.1, 10);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn iso_ms_rfc3339() {
        assert_eq!(iso_ms(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso_ms(i64::MAX), ""); // вне диапазона → пусто
    }

    #[test]
    fn fmt_md_size_gb_mb() {
        assert_eq!(fmt_md_size(GB), "1.0 ГБ");
        assert_eq!(fmt_md_size(GB * 3 / 2), "1.5 ГБ");
        assert_eq!(fmt_md_size(MB), "1 МБ");
        assert_eq!(fmt_md_size(MB * 3), "3 МБ");
        assert_eq!(fmt_md_size(0), "0 МБ");
        assert_eq!(fmt_md_size(MB / 4), "0 МБ"); // 0.25 → round 0
    }
}
