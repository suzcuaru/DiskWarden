// Локальный IPC «тонкий клиент ↔ служба»: именованный пайп, без сетевых портов.
//
// Протокол (фрейминг одинаков с обеих сторон, см. frame.rs):
//   запрос:  u32 LE (длина) + JSON IpcRequest
//   ответ:   u32 LE (длина) + JSON IpcResponse
// Одна пара «запрос → ответ» на соединение: клиент открывает пайп на каждый
// вызов, сервер держит по потоку на экземпляр пайпа — длинный скан диска не
// блокирует короткие запросы.

pub mod client;
pub mod frame;
#[cfg(windows)]
pub mod server;

/// Имя пайпа службы. Общий IPC: все команды API, не только SMART.
pub const IPC_PIPE_NAME: &str = r"\\.\pipe\diskwarden-ipc";

/// Обёртка над HANDLE именованного пайпа для std::io::Read/Write —
/// общий транспорт клиента и службы.
#[cfg(windows)]
pub(crate) struct PipeFile(pub(crate) windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for PipeFile {}

#[cfg(windows)]
impl std::io::Read for PipeFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n: u32 = 0;
        unsafe {
            windows::Win32::Storage::FileSystem::ReadFile(self.0, Some(buf), Some(&mut n), None)?;
        }
        Ok(n as usize)
    }
}

#[cfg(windows)]
impl std::io::Write for PipeFile {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let mut n: u32 = 0;
        unsafe {
            windows::Win32::Storage::FileSystem::WriteFile(self.0, Some(data), Some(&mut n), None)?;
        }
        Ok(n as usize)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        unsafe {
            windows::Win32::Storage::FileSystem::FlushFileBuffers(self.0)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
        }
    }
}

/// Запрос клиента: HTTP-вызов, перенаправленный в службу.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct IpcRequest {
    /// метод HTTP (GET/POST/PUT/DELETE)
    pub method: String,
    /// путь с query, начиная с /api/…
    pub path: String,
    /// тело запроса в base64 (serde_json не кодирует Vec<u8> напрямую)
    pub body_b64: String,
}

impl IpcRequest {
    pub fn new(method: &str, path: &str, body: &[u8]) -> Self {
        Self { method: method.to_string(), path: path.to_string(), body_b64: frame::b64_encode(body) }
    }

    pub fn body(&self) -> Result<Vec<u8>, String> {
        frame::b64_decode(&self.body_b64)
    }
}

/// Ответ службы.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct IpcResponse {
    pub status: u16,
    /// тело ответа в base64 (JSON как есть либо пусто)
    pub body_b64: String,
    #[serde(default)]
    pub content_type: Option<String>,
}

impl IpcResponse {
    pub fn new(status: u16, content_type: Option<String>, body: &[u8]) -> Self {
        Self { status, body_b64: frame::b64_encode(body), content_type }
    }

    pub fn body(&self) -> Result<Vec<u8>, String> {
        frame::b64_decode(&self.body_b64)
    }

    /// Служба недоступна (нет соединения с пайпом) — единый ответ для клиента.
    pub fn unavailable() -> Self {
        let body = serde_json::json!({ "error": "Служба DiskWarden не запущена" }).to_string();
        Self::new(503, Some("application/json".into()), body.as_bytes())
    }
}

/// Вызвать API службы из клиентского Rust-кода (трей, уведомления, автозапуск):
/// GET/POST/PUT/DELETE по пути, тело — JSON. None — служба недоступна.
#[cfg(feature = "gui")]
pub fn api_get(path: &str) -> Option<serde_json::Value> {
    api_call("GET", path, None)
}

#[cfg(feature = "gui")]
pub fn api_call(method: &str, path: &str, body: Option<serde_json::Value>) -> Option<serde_json::Value> {
    let body = body.map(|v| v.to_string().into_bytes()).unwrap_or_default();
    let req = IpcRequest::new(method, path, &body);
    let resp = client::call(&req, 5_000, 90).ok()?;
    let bytes = resp.body().ok()?;
    if bytes.is_empty() {
        return Some(serde_json::Value::Null);
    }
    serde_json::from_slice(&bytes).ok()
}

/// Настройки службы (для трея). None — служба не отвечает.
#[cfg(feature = "gui")]
pub fn settings() -> Option<crate::dto::SettingsDTO> {
    api_get("/api/settings").and_then(|v| serde_json::from_value(v).ok())
}
