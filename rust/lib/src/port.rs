//! The Rust port of `src/lib/` — чистые функции (форматирование, категории
//! мусора, строковый хеш). Проверено rust-anything: record (TS) → diff (Rust).

#![forbid(unsafe_code)]

const UNITS: [&str; 6] = ["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ"];

/// JS Number.prototype.toFixed: точность усекается (NaN → 0), диапазон 0..=100,
/// половина округляется вверх; вне диапазона — RangeError как в JS.
fn to_fixed(v: f64, digits: f64) -> Result<String, String> {
    let mut d = digits.trunc();
    if d.is_nan() {
        d = 0.0;
    }
    if !(0.0..=100.0).contains(&d) {
        return Err("toFixed() digits argument must be between 0 and 100".into());
    }
    if v.is_infinite() {
        return Ok(if v > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        });
    }
    if v.is_nan() {
        return Ok("NaN".into());
    }
    // при |v| ≥ 1e21 JS toFixed отдаёт экспоненциальную запись (как toString)
    if v.abs() >= 1e21 {
        return Ok(crate::js::number_to_string(v));
    }
    let d = d as usize;
    let out = to_fixed_exact(v.abs(), d);
    if v < 0.0 {
        return Ok(format!("-{out}"));
    }
    Ok(out)
}

/// Точный toFixed по спеке ECMAScript: n = floor(x·10^f + ½) в целых числах,
/// затем десятичная строка n с точкой на f разрядов (BigInt — без ошибок f64).
fn to_fixed_exact(x: f64, d: usize) -> String {
    use num_bigint::BigInt;
    let bits = x.to_bits();
    let mant = (bits & ((1u64 << 52) - 1)) | (1u64 << 52); // с неявной единицей
    let exp = ((bits >> 52) & 0x7ff) as i64 - 1075; // value = mant * 2^exp
    let mant: BigInt = mant.into();
    let pow10: BigInt = BigInt::from(10u32).pow(d as u32);
    // num/den = mant * pow10 * 2^exp
    let (num, den) = if exp >= 0 {
        ((mant * pow10) << exp as usize, BigInt::from(1))
    } else {
        (mant * pow10, BigInt::from(1) << (-exp) as usize)
    };
    // n = floor(num/den + 1/2) = (2*num + den) / (2*den) целочисленно
    let n: BigInt = (num * 2 + den.clone()) / (den * 2);
    let digits = n.to_string();
    if d == 0 {
        return digits;
    }
    let len = digits.len();
    if len > d {
        format!("{}.{}", &digits[..len - d], &digits[len - d..])
    } else {
        format!("0.{}{}", "0".repeat(d - len), digits)
    }
}

/// Port of `fmtBytes` (`src/lib/format.ts:3`).
pub fn fmt_bytes(bytes: f64, digits: Option<f64>) -> Result<String, String> {
    let digits = digits.unwrap_or(1.0);
    if !bytes.is_finite() || bytes <= 0.0 {
        return Ok("0 Б".into());
    }
    // JS: Math.min(units.length-1, Math.floor(log/log)) — floor может дать -1 при bytes<1
    let i_f = (bytes.ln() / 1024f64.ln())
        .floor()
        .min((UNITS.len() - 1) as f64);
    let v = bytes / 1024f64.powi(i_f as i32);
    #[allow(clippy::if_same_then_else)]
    let d = if i_f == 0.0 {
        0.0
    } else if v >= 100.0 {
        0.0
    } else {
        digits
    };
    let num = to_fixed(v, d)?;
    let unit = if i_f < 0.0 {
        "undefined".to_string()
    } else {
        UNITS[i_f as usize].to_string()
    };
    Ok(format!("{num} {unit}"))
}

/// Port of `fmtPercent` (`src/lib/format.ts:11`).
pub fn fmt_percent(p: f64, digits: Option<f64>) -> Result<String, String> {
    let digits = digits.unwrap_or(1.0);
    let num = to_fixed(p, digits)?;
    Ok(format!("{num}%"))
}

/// Port of `fmtDurationSec` (`src/lib/format.ts:36`).
pub fn fmt_duration_sec(sec: f64) -> Result<String, String> {
    // строки чисел — как JS `${n}`: NaN/Infinity/1e21 печатаются своими представлениями
    let js = crate::js::number_to_string;
    if sec < 1.0 {
        // JS Math.round: половина всегда вверх
        let ms = ((sec * 1000.0).abs() + 0.5).floor() * (sec * 1000.0).signum();
        return Ok(format!("{} мс", js(ms)));
    }
    if sec < 60.0 {
        return Ok(format!("{} с", to_fixed(sec, 1.0)?));
    }
    let m = js((sec / 60.0).floor());
    let s_val = sec % 60.0;
    let s = js(if s_val.is_nan() {
        f64::NAN
    } else {
        (s_val.abs() + 0.5).floor() * s_val.signum()
    });
    Ok(format!("{m} мин {s} с"))
}

/// Port of `fmtIn` (`src/lib/format.ts:53`).
pub fn fmt_in(ms: Option<f64>) -> Result<String, String> {
    // JS: проверяется только ===null; undefined/NaN идут дальше и дают NaN-ветки
    let js = crate::js::number_to_string;
    let ms = ms.unwrap_or(f64::NAN);
    if ms.is_nan() {
        return Ok(format!("через {} дн", js(f64::NAN)));
    }
    // JS: ms <= 0 (включая -0) → «сейчас»
    if ms <= 0.0 {
        return Ok("сейчас".into());
    }
    let min = (ms / 60_000.0).floor();
    if min < 60.0 {
        return Ok(format!("через {} мин", js(min)));
    }
    let h = (min / 60.0).floor();
    if h < 48.0 {
        return Ok(format!("через {} ч", js(h)));
    }
    Ok(format!("через {} дн", js((h / 24.0).floor())))
}

const MONTHS_RU: [&str; 12] = [
    "Январь",
    "Февраль",
    "Март",
    "Апрель",
    "Май",
    "Июнь",
    "Июль",
    "Август",
    "Сентябрь",
    "Октябрь",
    "Ноябрь",
    "Декабрь",
];

/// Port of `monthNameRu` (`src/lib/format.ts:68`).
pub fn month_name_ru(m1: f64) -> Result<Option<String>, String> {
    // JS Math.max(0, Math.min(11, x)); нецелое/NaN → массив даёт undefined
    let idx = if m1.is_nan() {
        f64::NAN
    } else {
        m1.clamp(0.0, 11.0)
    };
    if idx.fract() != 0.0 || idx.is_nan() {
        return Ok(None);
    }
    Ok(Some(MONTHS_RU[idx as usize].into()))
}

/// Port of `pluralRu` (`src/lib/format.ts:72`).
pub fn plural_ru(n: f64, one: String, few: String, many: String) -> Result<String, String> {
    // JS % для чисел сохраняет знак; сравнения с целыми точны для конечных n
    let mod10 = n % 10.0;
    let mod100 = n % 100.0;
    if mod10 == 1.0 && mod100 != 11.0 {
        return Ok(one);
    }
    if (2.0..=4.0).contains(&mod10) && !(10.0..20.0).contains(&mod100) {
        return Ok(few);
    }
    Ok(many)
}

// ── категории мусора (junk.ts) ──

fn junk_category(
    id: &str,
    label: &str,
    path: &str,
    hint: &str,
    local_only: bool,
    network_only: bool,
    min_bytes: f64,
    max_bytes: f64,
    samples: &[&str],
) -> serde_json::Value {
    serde_json::json!({
        "id": id, "label": label, "path": path, "hint": hint,
        "localOnly": local_only, "networkOnly": network_only,
        "minBytes": min_bytes, "maxBytes": max_bytes,
        "samples": samples,
    })
}

fn junk_categories() -> Vec<serde_json::Value> {
    let mib = 1024.0 * 1024.0;
    let gib = mib * 1024.0;
    vec![
        junk_category(
            "win-temp",
            "Временные файлы Windows",
            r"C:\Windows\Temp",
            "Остатки установщиков и временные данные системы",
            true,
            false,
            80.0 * mib,
            1.9 * gib,
            &[
                r"\WPR\dump.etl.tmp",
                r"\nxupgrade_3412\package.pkg",
                r"\~DF8A21.tmp",
                r"\dd_wcf_ca_2026.txt",
            ],
        ),
        junk_category(
            "user-temp",
            "Временные файлы пользователя",
            "%TEMP% · C:\\Users\\user\\AppData\\Local\\Temp",
            "Кэш приложений пользователя",
            true,
            false,
            60.0 * mib,
            1.4 * gib,
            &[
                r"\chrome_TEMP_8213.js",
                r"\excel-utf8~1\Book1.xlsx",
                r"\vscode-update\inno.tmp",
                r"\~wininst-7.log",
            ],
        ),
        junk_category(
            "browser-cache",
            "Кэш браузеров",
            "Chrome · Edge · Firefox Cache",
            "Chrome: 2.1 ГБ · Edge: 0.8 ГБ · Firefox: 0.4 ГБ",
            true,
            false,
            120.0 * mib,
            2.2 * gib,
            &[
                r"\Chrome\Default\Cache\f_00b21",
                r"\Edge\Cache\data_3.cdx",
                r"\Firefox\profile\cache2\entry\0B4A",
            ],
        ),
        junk_category(
            "recycle-bin",
            "Корзина",
            "$Recycle.Bin (все локальные диски)",
            "Удалённые файлы, ожидающие очистки",
            true,
            false,
            150.0 * mib,
            3.2 * gib,
            &[
                "$R0QK41\\old-report.docx",
                "$R1TQ8S\\vm-ubuntu.vmdk",
                "$R2ZQ11\\movie-cut.mp4",
            ],
        ),
        junk_category(
            "thumbnails",
            "Кэш эскизов проводника",
            r"%LOCALAPPDATA%\Microsoft\Windows\Explorer",
            "thumbcache_*.db · iconcache_*.db",
            true,
            false,
            15.0 * mib,
            420.0 * mib,
            &[
                r"\thumbcache_1024.db",
                r"\thumbcache_2560.db",
                r"\iconcache_16.db",
            ],
        ),
        junk_category(
            "updates",
            "Остатки обновлений Windows",
            r"SoftwareDistribution\Download · WinSxS\Temp",
            "Скачанные пакеты обновлений, резервные компоненты",
            true,
            false,
            200.0 * mib,
            4.4 * gib,
            &[
                r"\Download\windows10.0-kb5041585-x64.cab",
                r"\Download\ndp48-x86.exe.tmp",
                r"\Temp\amd64_microsoft-windows..payload",
            ],
        ),
        junk_category(
            "store-cache",
            "Кэш Microsoft Store",
            r"%LOCALAPPDATA%\Packages\WinStore",
            "Загруженные приложения и временные пакеты",
            true,
            false,
            40.0 * mib,
            900.0 * mib,
            &[
                r"\AC\INetCache\V0S4P32X",
                r"\TempState\downloads\appx_8214.bin",
            ],
        ),
        junk_category(
            "dump-logs",
            "Дампы памяти и отчёты",
            r"C:\Windows\Minidump · WER",
            "MEMORY.DMP, minidump, отчёты ошибок",
            true,
            false,
            30.0 * mib,
            1.8 * gib,
            &[
                r"\Minidump\021426-9081-01.dmp",
                r"\WER\ReportArchive\AppCrash_excel_2a81",
                r"\MEMORY.DMP",
            ],
        ),
        junk_category(
            "net-temp",
            "Временные папки ресурса",
            r"{target}\@tmp · {target}\.tmp",
            "Временные папки сетевого ресурса (@tmp, .tmp)",
            false,
            true,
            90.0 * mib,
            2.4 * gib,
            &[
                r"\@tmp\smb-session-2813\part.bin",
                r"\.tmp\render-chunk-04.mp4.part",
                r"\@tmp\uploader\stage2.zip",
            ],
        ),
        junk_category(
            "net-cache",
            "Кэш превью NAS",
            r"{target}\@eaDir",
            "Synology @eaDir: эскизы и метаданные",
            false,
            true,
            20.0 * mib,
            680.0 * mib,
            &[
                r"\@eaDir\SYNO.PhotoThumbnail",
                r"\@eaDir\video.mp4\SYNOPHOTO_THUMB_M.jpg",
            ],
        ),
    ]
}

/// Port of `categoriesForDisk` (`src/lib/junk.ts:78`).
pub fn categories_for_disk(kind: String) -> Result<Vec<serde_json::Value>, String> {
    Ok(junk_categories()
        .into_iter()
        .filter(|c| {
            let network_only = c["networkOnly"].as_bool().unwrap_or(false);
            let local_only = c["localOnly"].as_bool().unwrap_or(false);
            if kind == "local" {
                !network_only
            } else {
                !local_only
            }
        })
        .collect())
}

/// Port of `categoryById` (`src/lib/junk.ts:82`).
pub fn category_by_id(id: String) -> Result<Option<serde_json::Value>, String> {
    Ok(junk_categories()
        .into_iter()
        .find(|c| c["id"] == id.as_str()))
}

/// Port of `hashStr` (`src/lib/prng.ts:3`).
pub fn hash_str(s: String) -> Result<f64, String> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut h: u32 = 1779033703u32 ^ (units.len() as u32);
    for &u in &units {
        h = (h ^ (u as u32)).wrapping_mul(3432918353u32);
        h = h.rotate_left(13); // JS: (h << 13) | (h >>> 19)
    }
    Ok(h as f64)
}
