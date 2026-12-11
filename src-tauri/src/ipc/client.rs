// Клиент IPC: сторона тонкого клиента. Один вызов = одно соединение с пайпом.
// Таймаут на подключение (служба может быть занята/остановлена) — клиент
// получает Err, а не висит.

#[cfg(windows)]
pub fn call(req: &super::IpcRequest, timeout_ms: u32) -> std::io::Result<super::IpcResponse> {
    use std::io::Write;
    use std::time::Duration;

    // WaitNamedPipe: ждём свободный экземпляр, если все заняты.
    // Возвращает false, если служба не запущена (пайпа ещё нет).
    if !wait_pipe(timeout_ms) {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "служба DiskWarden не запущена"));
    }
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(super::IPC_PIPE_NAME)?;
    // таймаут на чтение: не даём потоку клиента зависнуть на нерадивой службе
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms as u64 * 10);
    let payload = serde_json::to_vec(req).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    super::frame::write_frame(&mut f, &payload)?;
    let mut reader = DeadlineReader { inner: f, deadline };
    let resp = super::frame::read_frame(&mut reader)?;
    serde_json::from_slice(&resp).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(windows)]
struct DeadlineReader {
    inner: std::fs::File,
    deadline: std::time::Instant,
}

#[cfg(windows)]
impl std::io::Read for DeadlineReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if std::time::Instant::now() > self.deadline {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "служба не ответила за отведённое время"));
        }
        self.inner.read(buf)
    }
}

/// Подождать свободный экземпляр пайпа. false — служба не запущена
/// (ERROR_FILE_NOT_FOUND: пайп ещё не создан) или истёк таймаут.
#[cfg(windows)]
fn wait_pipe(timeout_ms: u32) -> bool {
    use windows::core::PCWSTR;
    let name: Vec<u16> = super::IPC_PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let ok = unsafe { windows::Win32::System::Pipes::WaitNamedPipeW(PCWSTR(name.as_ptr()), timeout_ms).as_bool() };
    if ok {
        return true;
    }
    // если пайп существует, но все экземпляры заняты — ошибка ERROR_PIPE_BUSY (231):
    // это «служба работает», даём открыть и подождать
    std::io::Error::last_os_error().raw_os_error() == Some(231)
}

/// Служба запущена? (пайп существует). Без сетевых портов — только пайп.
#[cfg(windows)]
pub fn service_available() -> bool {
    wait_pipe(500)
}

#[cfg(not(windows))]
pub fn call(_req: &super::IpcRequest, _timeout_ms: u32) -> std::io::Result<super::IpcResponse> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "IPC доступен только в Windows"))
}

#[cfg(not(windows))]
pub fn service_available() -> bool {
    false
}
