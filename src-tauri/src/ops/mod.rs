// Реальные операции с файловой системой: скан/удаление мусора, дубликаты
// (sha256), индексация (walkdir), архивация с index.MD.
//
// Разбивка: cleanup (категории мусора, правила очистки, умный поиск мусора),
// dups (дубликаты), space (анализ места, удаление), index (индексация),
// archive (архивация с index.MD); здесь — константы, форматтеры байт,
// справочник категорий и экспорт журнала.

pub mod archive;
mod cleanup;
mod dups;
mod index;
pub mod ocr_pack;
mod ocr_index;
pub mod pack;
pub mod profiles;
pub mod space_auto;
pub mod llm;
mod space;

pub use archive::{archive_preview, archive_run, archive_run_with};
pub use cleanup::*;
pub use dups::*;
pub use index::*;
pub use ocr_index::*;
pub use space::*;

use std::fs;
use std::time::UNIX_EPOCH;

pub const MB: i64 = 1024 * 1024;
pub const GB: i64 = 1024 * 1024 * 1024;
pub(crate) fn mtime_ms(md: &fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn fmt_gb(b: i64) -> String {
    // адаптивные единицы: «212 Б» / «14.5 КБ» / «3.2 МБ» / «1.4 ГБ» / «2.1 ТБ» —
    // иначе даже мегабайты печатались «0.0 ГБ» и журнал выглядел сломанным
    let v = b as f64;
    if v >= GB as f64 * 1024.0 {
        format!("{:.1} ТБ", v / (GB as f64 * 1024.0))
    } else if v >= GB as f64 {
        format!("{:.1} ГБ", v / GB as f64)
    } else if v >= MB as f64 {
        format!("{:.1} МБ", v / MB as f64)
    } else if v >= 1024.0 {
        format!("{:.1} КБ", v / 1024.0)
    } else {
        format!("{b} Б")
    }
}

/// Публичный форматтер «N.N ГБ» для сообщений журнала.
pub fn gb_label(b: i64) -> String {
    fmt_gb(b)
}
// ───────────────────────── Категории мусора ─────────────────────────

pub struct CategoryDef {
    pub id: &'static str,
    pub label: &'static str,
    pub network_only: bool,
    pub path_label: &'static str,
}

pub const CATEGORIES: &[CategoryDef] = &[
    CategoryDef { id: "win-temp", label: "Временные файлы Windows", network_only: false, path_label: r"C:\Windows\Temp" },
    CategoryDef { id: "user-temp", label: "Временные файлы пользователя", network_only: false, path_label: "%TEMP% · AppData\\Local\\Temp" },
    CategoryDef { id: "browser-cache", label: "Кэш браузеров", network_only: false, path_label: "Chrome · Edge · Firefox Cache" },
    CategoryDef { id: "recycle-bin", label: "Корзина", network_only: false, path_label: r"$Recycle.Bin (выбранные диски)" },
    CategoryDef { id: "thumbnails", label: "Кэш эскизов проводника", network_only: false, path_label: r"%LOCALAPPDATA%\Microsoft\Windows\Explorer" },
    CategoryDef { id: "updates", label: "Остатки обновлений Windows", network_only: false, path_label: r"SoftwareDistribution\Download · WinSxS\Temp" },
    CategoryDef { id: "store-cache", label: "Кэш Microsoft Store", network_only: false, path_label: r"%LOCALAPPDATA%\Packages\WinStore" },
    CategoryDef { id: "dump-logs", label: "Дампы памяти и отчёты", network_only: false, path_label: r"C:\Windows\Minidump · WER" },
    CategoryDef { id: "downloads", label: "Старые загрузки (30+ дней)", network_only: false, path_label: "%USERPROFILE%\\Downloads (старше 30 дней)" },
    CategoryDef { id: "shader-cache", label: "Кэш шейдеров и графики", network_only: false, path_label: r"D3DSCache · NVIDIA · AMD" },
    CategoryDef { id: "app-cache", label: "Кэш приложений", network_only: false, path_label: "Discord · Slack · Teams · Spotify" },
    CategoryDef { id: "inet-cache", label: "Кэш Интернета Windows", network_only: false, path_label: r"%LOCALAPPDATA%\Microsoft\Windows\INetCache" },
    CategoryDef { id: "dev-caches", label: "Кэш пакетных менеджеров", network_only: false, path_label: "npm · yarn · pip" },
    CategoryDef { id: "windows-logs", label: "Логи и отчёты Windows", network_only: false, path_label: r"C:\Windows\Logs · LiveKernelReports" },
    CategoryDef { id: "net-temp", label: "Временные папки ресурса", network_only: true, path_label: r"{target}\@tmp · {target}\.tmp" },
    CategoryDef { id: "net-cache", label: "Кэш превью NAS", network_only: true, path_label: r"{target}\@eaDir" },
];

pub fn category(id: &str) -> Option<&'static CategoryDef> {
    CATEGORIES.iter().find(|c| c.id == id)
}
pub fn logs_to_md(rows: &[(i64, String, String, String)]) -> String {
    let sev_ru = [("info", "инфо"), ("success", "успех"), ("warning", "внимание"), ("error", "ошибка")]
        .iter()
        .cloned()
        .collect::<std::collections::HashMap<_, _>>();
    let cat_ru = [
        ("cleanup", "очистка"),
        ("archive", "архив"),
        ("index", "индексация"),
        ("smart", "SMART"),
        ("system", "система"),
        ("trash", "корзина"),
        ("duplicates", "дубликаты"),
    ]
    .iter()
    .cloned()
    .collect::<std::collections::HashMap<_, _>>();

    let mut lines = vec![
        "# DiskWarden — журнал событий".to_string(),
        String::new(),
        format!("- Экспорт: {}", chrono::Local::now().format("%d.%m.%Y %H:%M:%S")),
        format!("- Записей: {}", rows.len()),
        String::new(),
        "| Время | Категория | Уровень | Событие |".to_string(),
        "|---|---|---|---|".to_string(),
    ];
    for (ts, cat, sev, msg) in rows {
        let t = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(*ts)
            .map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M:%S").to_string())
            .unwrap_or_default();
        lines.push(format!(
            "| {} | {} | {} | {} |",
            t,
            cat_ru.get(cat.as_str()).copied().unwrap_or(cat.as_str()),
            sev_ru.get(sev.as_str()).copied().unwrap_or(sev.as_str()),
            msg.replace('|', "\\|")
        ));
    }
    lines.push(String::new());
    lines.push("---".to_string());
    lines.push("*Экспортировано движком DiskWarden 2.0*".to_string());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_gb_adaptive_units() {
        assert_eq!(fmt_gb(0), "0 Б");
        assert_eq!(fmt_gb(1000), "1000 Б");
        assert_eq!(fmt_gb(1024), "1.0 КБ");
        assert_eq!(fmt_gb(MB), "1.0 МБ");
        assert_eq!(fmt_gb(GB), "1.0 ГБ");
        assert_eq!(fmt_gb(GB * 1024), "1.0 ТБ");
        assert_eq!(fmt_gb((GB * 3) / 2), "1.5 ГБ");
        assert_eq!(gb_label(MB), fmt_gb(MB)); // публичный = тот же форматтер
    }

    #[test]
    fn category_lookup() {
        let c = category("win-temp").unwrap();
        assert_eq!(c.id, "win-temp");
        assert!(!c.network_only);
        assert!(category("net-temp").unwrap().network_only);
        assert!(category("no-such").is_none());
        // id категорий уникальны
        let mut ids: Vec<&str> = CATEGORIES.iter().map(|c| c.id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }

    #[test]
    fn logs_to_md_markdown() {
        let ts = 0i64;
        let rows = vec![
            (ts, "cleanup".to_string(), "success".to_string(), "удалено 5 файлов".to_string()),
            (ts, "smart".to_string(), "warning".to_string(), "a|b".to_string()),
        ];
        let md = logs_to_md(&rows);
        assert!(md.starts_with("# DiskWarden — журнал событий"));
        assert!(md.contains("| Время | Категория | Уровень | Событие |"));
        assert!(md.contains("очистка"));  // cleanup → очистка
        assert!(md.contains("успех"));    // success → успех
        assert!(md.contains("внимание")); // warning → внимание
        assert!(md.contains("a\\|b"));    // pipe экранирован
        assert!(md.contains("- Записей: 2"));
        assert!(md.ends_with("*Экспортировано движком DiskWarden 2.0*"));
        assert!(logs_to_md(&[]).contains("- Записей: 0"));
    }
}
