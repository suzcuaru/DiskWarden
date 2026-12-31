// Доступ к сетевым папкам от имени указанной учётной записи.
// Служба работает от LocalSystem и не видит сеансовые подключения пользователя
// (`net use`), поэтому для сетевых томов (SMB/NAS/доменные шары) сохраняем
// учётные данные (шифрование DPAPI machine-scope) и подключаемся к шаре через
// WNetAddConnection2W перед операциями с файлами (анализ места, правила и т.д.).
// Данные учётной записи на диск в открытом виде не пишутся — только шифроблок.
use serde_json::{json, Value};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::NetworkManagement::WNet::{NETRESOURCEW, NET_CONNECT_FLAGS, RESOURCETYPE_DISK, WNetAddConnection2W};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_LOCAL_MACHINE,
    CRYPTPROTECT_UI_FORBIDDEN,
};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Cred {
    host: String,
    user: String,
    #[serde(rename = "pass")]
    pass: String,
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{:02x}", b)).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

/// UTF-16 c нулём на конце для Win32-строк.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn load() -> Vec<Cred> {
    let conn = crate::db::open();
    let Some(blob) = crate::db::get_setting(&conn, "netCredsBlob").filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let Some(raw) = unhex(&blob) else { return Vec::new() };
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: raw.len() as u32,
            pbData: raw.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .is_err()
        {
            return Vec::new();
        }
        let slice = std::slice::from_raw_parts(out.pbData, out.cbData as usize);
        let parsed: Vec<Cred> = serde_json::from_slice(slice).unwrap_or_default();
        let _ = LocalFree(HLOCAL(out.pbData as _));
        parsed
    }
}

fn save(list: &[Cred]) -> Result<(), String> {
    let raw = serde_json::to_vec(list).map_err(|e| e.to_string())?;
    unsafe {
        let desc = wide("DiskWarden net creds");
        let input = CRYPT_INTEGER_BLOB {
            cbData: raw.len() as u32,
            pbData: raw.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        CryptProtectData(
            &input,
            PCWSTR::from_raw(desc.as_ptr()),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN | CRYPTPROTECT_LOCAL_MACHINE,
            &mut out,
        )
        .map_err(|e| format!("Не удалось зашифровать данные: {e}"))?;
        let slice = std::slice::from_raw_parts(out.pbData, out.cbData as usize);
        let hexed = hex(slice);
        let _ = LocalFree(HLOCAL(out.pbData as _));
        if let Ok(conn) = std::sync::Mutex::new(crate::db::open()).lock() {
            crate::db::set_setting(&conn, "netCredsBlob", &hexed);
            Ok(())
        } else {
            Err("Не удалось открыть базу данных".into())
        }
    }
}

fn norm_host(host: &str) -> String {
    host.trim().trim_start_matches('\\').trim_end_matches('/').to_string()
}

/// Добавить/обновить учётные данные сервера; test=true — проверить подключение
/// к \\host\IPC$. Сервер можно не указывать: такая запись становится запасной
/// для всех сетевых ресурсов. Возвращаемое Ok — предупреждение для интерфейса
/// (пустая строка = проверка прошла или не требовалась). Неудачная проверка
/// подключения НЕ отменяет сохранение: запись всё равно может пригодиться.
pub fn store(host: &str, user: &str, password: &str, test: bool) -> Result<String, String> {
    let host = norm_host(host);
    let user = user.trim().to_string();
    if user.is_empty() || password.is_empty() {
        return Err("Укажите логин и пароль учётной записи".into());
    }
    let mut warning = String::new();
    if host.is_empty() {
        warning = "Запись сохранена без сервера — будет применяться как запасная для всех сетевых ресурсов.".into();
    } else if test {
        if let Err(e) = connect_unc(&format!("\\\\{}\\IPC$", host), &user, password) {
            warning = format!("Запись сохранена, но подключение проверить не удалось: {e}");
        }
    }
    let mut list = load();
    if let Some(c) = list.iter_mut().find(|c| c.host.eq_ignore_ascii_case(&host)) {
        c.user = user;
        c.pass = password.to_string();
    } else {
        list.push(Cred { host: host.clone(), user, pass: password.to_string() });
    }
    save(&list)?;
    Ok(warning)
}

pub fn remove(host: &str) {
    let host = norm_host(host);
    let mut list = load();
    list.retain(|c| !c.host.eq_ignore_ascii_case(&host));
    let _ = save(&list);
}

/// Карта соответствий «сервер → хост подошедшей учётной записи». Заполняется
/// автоматически после первого успешного подключения (AppSetting netCredsMatch).
fn match_map() -> Vec<(String, String)> {
    let conn = crate::db::open();
    crate::db::get_setting(&conn, "netCredsMatch")
        .and_then(|s| serde_json::from_str::<serde_json::Map<String, Value>>(&s).ok())
        .map(|m| {
            m.into_iter()
                .filter_map(|(k, v)| v.as_str().map(|h| (k, h.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn remember_match(server: &str, host: &str) {
    let conn = crate::db::open();
    let mut m: serde_json::Map<String, Value> = crate::db::get_setting(&conn, "netCredsMatch")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    m.insert(server.to_lowercase(), Value::String(norm_host(host)));
    // не разрастаемся: максимум 64 записи
    while m.len() > 64 {
        let Some(key) = m.keys().next().cloned() else { break };
        m.remove(&key);
    }
    crate::db::set_setting(&conn, "netCredsMatch", &Value::Object(m).to_string());
}

/// Список сохранённых записей (без паролей) для интерфейса; matched — серверы,
/// для которых эта учётная запись уже подобрана и запомнена.
pub fn list() -> Vec<Value> {
    let map = match_map();
    load()
        .into_iter()
        .map(|c| {
            let matched: Vec<&String> = map
                .iter()
                .filter(|(_, h)| h.eq_ignore_ascii_case(&c.host))
                .map(|(s, _)| s)
                .collect();
            json!({ "host": c.host, "user": c.user, "matched": matched })
        })
        .collect()
}

/// Найти данные для сервера из UNC-пути \\server\share (учёт доменного имени
/// и запомненных соответствий: IP ↔ имя сервера).
fn creds_for(server: &str) -> Option<Cred> {
    let server = norm_host(server);
    if server.is_empty() {
        return None;
    }
    let creds = load();
    // 1) точное совпадение или поддомен
    if let Some(c) = creds.iter().find(|c| {
        c.host.eq_ignore_ascii_case(&server)
            || server.to_lowercase().starts_with(&format!("{}.", c.host.to_lowercase()))
    }) {
        return Some(c.clone());
    }
    // 2) запомненное соответствие с прошлого успешного подключения
    let lc = server.to_lowercase();
    let remembered = match_map()
        .into_iter()
        .find(|(s, _)| *s == lc)
        .map(|(_, h)| h);
    if let Some(h) = remembered {
        if let Some(c) = creds.iter().find(|c| c.host.eq_ignore_ascii_case(&h)) {
            return Some(c.clone());
        }
    }
    None
}

/// Учётная запись, закреплённая за сервером (прямое совпадение или запомненное
/// с прошлого успешного подключения). None — запись не задана/не подобрана.
pub fn pinned_user(server: &str) -> Option<String> {
    creds_for(server).map(|c| c.user)
}

/// Подключиться к UNC-пути с сохранёнными данными. Нет данных — обычный доступ.
/// Учётных записей может быть несколько: сначала пробуем подобранную по имени
/// (или запомненную с прошлого раза), если не подошла — перебираем остальные
/// и запоминаем подошедшую. Система сама подбирает пользователя для сервера.
pub fn ensure_connection(target: &str) -> Result<(), String> {
    let t = target.trim();
    if !t.starts_with("\\\\") {
        return Ok(()); // локальный путь — ничего не нужно
    }
    // server из \\server\share
    let rest = &t[2..];
    let Some(slash) = rest.find('\\') else { return Ok(()) };
    let server = &rest[..slash];
    if server.is_empty() {
        return Ok(());
    }
    let mut creds = load();
    if creds.is_empty() {
        return Ok(()); // нет сохранённых данных — доступ обычным способом
    }
    // порядок попыток: подобранная по имени/памяти → остальные сохранённые
    let mut order: Vec<Cred> = Vec::new();
    if let Some(first) = creds_for(server) {
        creds.retain(|c| !c.host.eq_ignore_ascii_case(&first.host));
        order.push(first);
    }
    // именованные записи — по порядку сохранения, запись без сервера — последней
    order.extend(creds.iter().filter(|c| !c.host.is_empty()).cloned());
    order.extend(creds.iter().filter(|c| c.host.is_empty()).cloned());
    let mut last_err = String::new();
    for cred in order {
        match connect_unc(&format!("\\\\{}\\IPC$", server), &cred.user, &cred.pass) {
            Ok(()) => {
                remember_match(server, &cred.host);
                return Ok(());
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// WNetAddConnection2W к UNC-пути. 0 = OK, 85 (ERROR_ALREADY_ASSIGNED) и
/// 1219 (ERROR_SESSION_CREDENTIAL_CONFLICT) — подключение уже есть.
fn connect_unc(remote: &str, user: &str, pass: &str) -> Result<(), String> {
    let remote_w = wide(remote);
    let user_w = wide(user);
    let pass_w = wide(pass);
    unsafe {
        let mut res = NETRESOURCEW::default();
        res.dwType = RESOURCETYPE_DISK;
        res.lpRemoteName = PWSTR::from_raw(remote_w.as_ptr() as *mut u16);
        res.lpLocalName = PWSTR::null();
        let err: WIN32_ERROR = WNetAddConnection2W(
            &res,
            PCWSTR::from_raw(pass_w.as_ptr()),
            PCWSTR::from_raw(user_w.as_ptr()),
            NET_CONNECT_FLAGS(0),
        );
        match err {
            WIN32_ERROR(0) | WIN32_ERROR(85) | WIN32_ERROR(1219) => Ok(()),
            e => Err(format!(
                "Не удалось подключиться к {remote} от имени {user}: код {}",
                e.0
            )),
        }
    }
}