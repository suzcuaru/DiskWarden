// Клиент IPC: сторона тонкого клиента. Один вызов = одно соединение с пайпом.
// Подключение и чтение ответа ограничены таймерами: если служба занята или
// молчит, клиент получает Err, а не висит.

/// Сколько ждать ответ службы (с) для пути запроса. Долгие операции — сканы,
/// удаления, индексация — идут минутами; всё остальное отвечает быстро.
pub fn read_timeout_secs(path_q: &str) -> u64 {
    let path = path_q.split('?').next().unwrap_or(path_q);
    let long = matches!(
        path,
        "/api/cleanup/scan"
            | "/api/cleanup/run"
            | "/api/duplicates/scan"
            | "/api/duplicates/delete"
            | "/api/space/scan"
            | "/api/space/delete"
            | "/api/space/move"
            | "/api/space/compress"
            | "/api/rules/{id}/run"
            | "/api/archive-rules/{id}/run"
            | "/api/maintenance/backup/restore"
            | "/api/maintenance/compact"
            | "/api/maintenance/summarize"
            | "/api/update/install"
            | "/api/admin/reset"
    ) || (path.starts_with("/api/index/") && path.ends_with("/scan"));
    if long { 60 * 30 } else { 90 }
}

#[cfg(windows)]
pub fn call(req: &super::IpcRequest, connect_ms: u32, read_secs: u64) -> std::io::Result<super::IpcResponse> {
    use std::time::Duration;
    let mut f = open_pipe(connect_ms)?;
    let payload = serde_json::to_vec(req).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    super::frame::write_frame(&mut f, &payload)?;
    // таймаут на чтение: не даём потоку клиента зависнуть на нерадивой службе
    let mut reader = DeadlineReader { inner: f, deadline: std::time::Instant::now() + Duration::from_secs(read_secs) };
    let resp = super::frame::read_frame(&mut reader)?;
    serde_json::from_slice(&resp).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Открыть экземпляр пайпа службы.
/// `NotFound` — пайпа нет (служба не запущена); `TimedOut` — все экземпляры
/// заняты дольше `connect_ms` (служба работает, но не успевает).
#[cfg(windows)]
fn open_pipe(connect_ms: u32) -> std::io::Result<super::PipeFile> {
    use windows::core::{HRESULT, PCWSTR};
    use windows::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_MODE, OPEN_EXISTING,
    };
    let name: Vec<u16> = super::IPC_PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(connect_ms as u64);
    loop {
        let opened = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        match opened {
            Ok(h) => return Ok(super::PipeFile(h)),
            // ERROR_PIPE_BUSY: служба работает, но все экземпляры заняты — ждём освобождения
            Err(e) if e.code() == HRESULT::from_win32(ERROR_PIPE_BUSY.0) => {
                if std::time::Instant::now() >= deadline {
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "служба DiskWarden занята"));
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            // пайпа нет — служба не запущена
            Err(e)
                if e.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0)
                    || e.code() == HRESULT::from_win32(ERROR_PATH_NOT_FOUND.0) =>
            {
                return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "служба DiskWarden не запущена"));
            }
            Err(e) => return Err(std::io::Error::new(std::io::ErrorKind::Other, e)),
        }
    }
}

/// Читает только уже пришедшие байты: блокирующийся read пустого пайпа по
/// таймеру не прервать, поэтому данные ждём короткими шагами и следим за дедлайном.
#[cfg(windows)]
struct DeadlineReader {
    inner: super::PipeFile,
    deadline: std::time::Instant,
}

#[cfg(windows)]
impl std::io::Read for DeadlineReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use windows::core::HRESULT;
        use windows::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA};
        use windows::Win32::System::Pipes::PeekNamedPipe;
        loop {
            let mut avail: u32 = 0;
            if let Err(e) = unsafe { PeekNamedPipe(self.inner.0, None, 0, None, Some(&mut avail), None) } {
                let closed = e.code() == HRESULT::from_win32(ERROR_BROKEN_PIPE.0)
                    || e.code() == HRESULT::from_win32(ERROR_NO_DATA.0);
                return if closed {
                    Ok(0) // служба закрыла соединение
                } else {
                    Err(std::io::Error::new(std::io::ErrorKind::Other, e))
                };
            }
            if avail > 0 {
                let want = buf.len().min(avail as usize);
                return self.inner.read(&mut buf[..want]);
            }
            if std::time::Instant::now() > self.deadline {
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "служба не ответила за отведённое время"));
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
}

/// Служба запущена? (пайп существует). Без сетевых портов — только пайп.
#[cfg(windows)]
pub fn service_available() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Pipes::WaitNamedPipeW;
    let name: Vec<u16> = super::IPC_PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let ok = unsafe { WaitNamedPipeW(PCWSTR(name.as_ptr()), 500).as_bool() };
    // false + ERROR_PIPE_BUSY (231): все экземпляры заняты — служба всё равно работает
    ok || std::io::Error::last_os_error().raw_os_error() == Some(231)
}

#[cfg(not(windows))]
pub fn call(_req: &super::IpcRequest, _connect_ms: u32, _read_secs: u64) -> std::io::Result<super::IpcResponse> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "IPC доступен только в Windows"))
}

#[cfg(not(windows))]
pub fn service_available() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::read_timeout_secs;

    #[test]
    fn long_operations_wait_longer_than_queries() {
        assert_eq!(read_timeout_secs("/api/cleanup/scan"), 60 * 30);
        assert_eq!(read_timeout_secs("/api/space/scan?disk=c"), 60 * 30);
        assert_eq!(read_timeout_secs("/api/index/c/scan"), 60 * 30);
        assert_eq!(read_timeout_secs("/api/state"), 90);
        assert_eq!(read_timeout_secs("/api/disks/c/activity?x=1"), 90);
        // обычный индексный запрос не считается сканом
        assert_eq!(read_timeout_secs("/api/index/c"), 90);
    }
}
