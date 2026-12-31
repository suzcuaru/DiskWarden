// ИИ-подписи анализа места (опционально): маленькая LLM из пака
// (SmolLM2-360M-Instruct Q4_K_M, llama-server.exe из того же пака)
// размечает папки — категория (id из space-ext), метка system|junk|user
// и подпись на языке интерфейса. Модели нет — классификация молча
// пропускается, анализ работает как раньше.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const MODEL_FILE: &str = "SmolLM2-360M-Instruct.Q4_K_M.gguf";
/// максимум папок на один скан (крупные сверху)
pub const MAX_NAMES: usize = 120;
const BATCH: usize = 30;
const CTX_TOKENS: &str = "1024";
const HEALTH_TOTAL_SECS: u64 = 90;
const IDLE_STOP_MS: u64 = 90_000;

/// допустимые id категорий (совпадают с space-ext / space_cats)
const CAT_IDS: &[&str] = &[
    "video", "images", "audio", "docs", "ebooks", "archives", "diskimages", "software", "code",
    "db", "fonts", "cad3d", "configs", "logs", "dumps", "torrents", "mail", "contacts", "games",
    "system", "noext",
];

struct Side {
    child: Child,
    port: u16,
}

static SIDE: Mutex<Option<Side>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
static JANITOR_UP: AtomicBool = AtomicBool::new(false);
static LAST_USE: Mutex<Option<Instant>> = Mutex::new(None);
/// кэш по имени папки (lowercase) → (cat, tag, подпись)
type TagCache = HashMap<String, (String, String, String)>;
static CACHE: LazyLock<Mutex<TagCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Модель и llama-server установлены (пак)?
pub fn available() -> bool {
    model_path().is_some() && crate::ops::ocr_pack::installed()
}

fn model_path() -> Option<std::path::PathBuf> {
    let p = crate::ops::ocr_pack::pack_dir().join(MODEL_FILE);
    p.is_file().then_some(p)
}

/// Модель на месте и компонент пака не выключен: «ИИ-подписи» включаются
/// автоматически при установке модели из пака, отдельного тумблера нет.
pub fn enabled(conn: &rusqlite::Connection) -> bool {
    available() && !crate::ops::ocr_pack::component_disabled(conn, "llm")
}

fn lang_of(conn: &rusqlite::Connection) -> String {
    let l = crate::db::get_settings(conn).language;
    if l.is_empty() || l == "system" {
        "ru".to_string()
    } else {
        l
    }
}

fn free_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .ok()
        .and_then(|l| l.local_addr().ok().map(|a| a.port()))
}

fn stop(reason: &str) {
    let taken = SIDE.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(mut s) = taken {
        let _ = s.child.kill();
        let _ = s.child.wait();
        let _ = crate::db::log_event(
            &crate::db::open(),
            "space",
            "info",
            &format!("ИИ-классификатор остановлен ({reason})"),
            None,
        );
    }
}

fn start_janitor() {
    if JANITOR_UP.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("dw-llm-janitor".into())
        .spawn(|| loop {
            std::thread::sleep(Duration::from_secs(30));
            let idle = LAST_USE
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .map(|t| t.elapsed() > Duration::from_millis(IDLE_STOP_MS))
                .unwrap_or(true);
            if idle && !BUSY.load(Ordering::SeqCst) && SIDE.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
                stop("простой");
            }
        })
        .ok();
}

fn wait_health(port: u16) -> Result<(), String> {
    let url = format!("http://127.0.0.1:{port}/health");
    let t0 = Instant::now();
    loop {
        if t0.elapsed() > Duration::from_secs(HEALTH_TOTAL_SECS) {
            return Err("llama-server (ИИ) не ответил на /health".into());
        }
        match ureq::get(&url).timeout(Duration::from_secs(2)).call() {
            Ok(_) => return Ok(()),
            Err(ureq::Error::Status(503, _)) => {}
            Err(ureq::Error::Status(404, _)) => return Ok(()),
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_millis(700));
    }
}

fn ensure_server() -> Result<u16, String> {
    {
        let guard = SIDE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(s) = guard.as_ref() {
            return Ok(s.port);
        }
    }
    let model = model_path().ok_or_else(|| "модели нет в паке".to_string())?;
    let port = free_port().ok_or_else(|| "нет свободного порта".to_string())?;
    let dir = crate::ops::ocr_pack::pack_dir();
    let mut cmd = std::process::Command::new(dir.join(crate::ops::ocr_pack::SERVER_EXE));
    cmd.arg("-m").arg(&model)
        .arg("--host").arg("127.0.0.1")
        .arg("--port").arg(port.to_string())
        .arg("-c").arg(CTX_TOKENS)
        .arg("--threads").arg("1");
    let log_path = dir.join("llm-server.log");
    match std::fs::OpenOptions::new().create(true).truncate(true).write(true).open(&log_path) {
        Ok(f) => {
            let err = f.try_clone().ok();
            cmd.stdout(std::process::Stdio::from(f));
            cmd.stderr(err.map(std::process::Stdio::from).unwrap_or_else(std::process::Stdio::null));
        }
        Err(_) => {
            cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("не удалось запустить llama-server (ИИ): {e}"))?;
    *SIDE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Side { child, port });
    *LAST_USE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    start_janitor();
    crate::db::log_event(
        &crate::db::open(),
        "space",
        "info",
        &format!("ИИ-классификатор запущен на 127.0.0.1:{port} (SmolLM2-360M, 1 поток)"),
        None,
    );
    if let Err(e) = wait_health(port) {
        stop("не поднялся");
        return Err(e);
    }
    Ok(port)
}

fn chat(port: u16, user: &str, lang: &str) -> Result<String, String> {
    let sys = format!(
        "You classify filesystem folder names. Reply with STRICT JSON only: an array of objects \
         {{\"n\":<index>,\"cat\":\"<category id>\",\"tag\":\"system\"|\"junk\"|\"user\",\"label\":\"<short name in {lang}>\"}}. \
         cat must be one of: {}. No markdown, no commentary.",
        CAT_IDS.join(", ")
    );
    let body = json!({
        "messages": [
            {"role": "system", "content": sys},
            {"role": "user", "content": user}
        ],
        "max_tokens": 1600,
        "temperature": 0.1,
        "stream": false
    })
    .to_string();
    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let resp = ureq::post(&url)
        .timeout(Duration::from_secs(180))
        .set("Content-Type", "application/json")
        .send_string(&body)
        .map_err(|e| format!("запрос к llama-server: {e}"))?;
    let text = resp.into_string().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("ответ llama-server: {e}"))?;
    Ok(v["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string())
}

/// Вытащить JSON-массив из ответа модели (терпимо к ```-обёрткам и мусору вокруг).
fn extract_json_array(content: &str) -> Option<Vec<Value>> {
    let s = content.trim();
    let start = s.find('[')?;
    let end = s.rfind(']')?;
    if end <= start {
        return None;
    }
    serde_json::from_str(&s[start..=end]).ok()
}

fn normalize_tag(t: &str) -> &'static str {
    match t {
        "system" | "junk" => if t == "system" { "system" } else { "junk" },
        _ => "user",
    }
}

/// Классифицировать имена папок (крупные сверху). Возвращает карту
/// lowercase(путь) → (cat id, tag, подпись на языке интерфейса).
/// Ошибки/нет модели — пустая карта (анализ не ломается).
pub fn classify_dir_names(conn: &rusqlite::Connection, names: &[(String, i64)]) -> TagCache {
    let mut out: TagCache = HashMap::new();
    if names.is_empty() {
        return out;
    }
    // сначала кэш
    let mut todo: Vec<(String, i64)> = {
        let cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
        names
            .iter()
            .filter(|(p, _)| !cache.contains_key(&p.to_lowercase()))
            .cloned()
            .collect()
    };
for (p, _s) in names {
        if let Some(hit) = CACHE.lock().unwrap_or_else(|p| p.into_inner()).get(&p.to_lowercase()) {
            out.insert(p.to_lowercase(), hit.clone());
        }
    }
    if todo.is_empty() {
        return out;
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        return out; // другой скан уже классифицирует
    }
    let lang = lang_of(conn);
    let port = match ensure_server() {
        Ok(p) => p,
        Err(e) => {
            crate::db::log_event(&crate::db::open(), "space", "warning", &format!("ИИ-подписи: {e}"), None);
            BUSY.store(false, Ordering::SeqCst);
            return out;
        }
    };
    todo.sort_by(|a, b| b.1.cmp(&a.1));
    for chunk in todo.chunks(BATCH) {
        let mut list = String::new();
        for (i, (p, s)) in chunk.iter().enumerate() {
            let name = std::path::Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.clone());
            list.push_str(&format!("{}. {} ({})\n", i, name, crate::ops::gb_label(*s)));
        }
        let user = format!(
            "Reply language: {}. Classify each numbered folder: cat (category id), \
             tag (system = OS/service data, junk = caches/temp/garbage, user = user content), \
             label (2-4 words in reply language).\n{}",
            lang, list
        );
        match chat(port, &user, &lang) {
            Ok(content) => {
                if let Some(items) = extract_json_array(&content) {
                    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
                    for it in items {
                        let n = it.get("n").and_then(|x| x.as_u64()).unwrap_or(u64::MAX) as usize;
                        let Some((path, _)) = chunk.get(n) else { continue };
                        let cat = it
                            .get("cat")
                            .and_then(|x| x.as_str())
                            .map(|c| {
                                let c = c.trim().to_lowercase();
                                if CAT_IDS.contains(&c.as_str()) { c } else { "other".to_string() }
                            })
                            .unwrap_or_else(|| "other".into());
                        let tag = it
                            .get("tag")
                            .and_then(|x| x.as_str())
                            .map(normalize_tag)
                            .unwrap_or("user")
                            .to_string();
                        let label = it
                            .get("label")
                            .and_then(|x| x.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty() && s.chars().count() <= 40)
                            .unwrap_or_else(|| match tag.as_str() {
                                "system" => "Системные".into(),
                                "junk" => "Мусор".into(),
                                _ => "Пользовательские".into(),
                            });
                        cache.insert(path.to_lowercase(), (cat.clone(), tag.clone(), label.clone()));
                        out.insert(path.to_lowercase(), (cat, tag, label));
                    }
                }
            }
            Err(e) => {
                crate::db::log_event(&crate::db::open(), "space", "warning", &format!("ИИ-подписи: {e}"), None);
                stop("ошибка запроса");
                BUSY.store(false, Ordering::SeqCst);
                return out;
            }
        }
    }
    *LAST_USE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    BUSY.store(false, Ordering::SeqCst);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_json_array_variants() {
        assert_eq!(extract_json_array("[{\"n\":0}]").unwrap().len(), 1);
        assert_eq!(
            extract_json_array("```json\n[{\"n\":1,\"cat\":\"code\",\"tag\":\"user\",\"label\":\"Код\"}]\n```")
                .unwrap()
                .len(),
            1
        );
        assert!(extract_json_array("нет json").is_none());
    }

    #[test]
    fn normalize_tag_enum() {
        assert_eq!(normalize_tag("system"), "system");
        assert_eq!(normalize_tag("junk"), "junk");
        assert_eq!(normalize_tag("мусор"), "user");
        assert_eq!(normalize_tag(""), "user");
    }
}
