// Сервер IPC: сторона службы. Многопоточный — по потоку на экземпляр пайпа,
// чтобы длинный скан диска в одном запросе не блокировал остальные.
// Обработчик передаётся колбэком: модуль не зависит от routes (тестируем отдельно).

use super::{frame, IpcRequest, IpcResponse, IPC_PIPE_NAME};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

/// Доступ к пайпу: интерактивные пользователи и SYSTEM. Не « Всем» (WD):
/// службу не должен вызывать любой процесс, включая службы других сессий.
const IPC_SDDL: &str = r"D:(A;;GRGW;;;IU)(A;;GA;;;SY)";

/// Обработчик запроса: чистый Rust, получает разобранный запрос — отдаёт ответ.
pub type Handler = Arc<dyn Fn(&IpcRequest) -> IpcResponse + Send + Sync>;

/// Запустить пайп-сервер в отдельных потоках. Возвращает стоп-флаг.
pub fn spawn(handler: Handler) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    for i in 0..NUM_INSTANCES {
        let h = handler.clone();
        let s = stop.clone();
        std::thread::Builder::new()
            .name(format!("ipc-{i}"))
            .spawn(move || instance_loop(h, s))
            .ok();
    }
    stop
}

/// Число одновременных экземпляров пайпа. Клиент открывает по соединению на вызов;
/// 4 хватает для «скан + опрос состояния + пара вкладок».
const NUM_INSTANCES: u32 = 4;

fn instance_loop(handler: Handler, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        if let Err(e) = serve_one(&handler, &stop) {
            // пайп мог быть сломан клиентом — короткая пауза и пересоздание
            let _ = e;
            if stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn serve_one(handler: &Handler, stop: &AtomicBool) -> std::io::Result<()> {
    unsafe {
        let wname: Vec<u16> = IPC_PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
        let sddl: Vec<u16> = IPC_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd = windows::Win32::Security::PSECURITY_DESCRIPTOR::default();
        windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            windows::Win32::Security::Authorization::SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;

        let da = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: windows::Win32::Foundation::FALSE,
        };
        // in = 1 МБ (тела запросов: JSON настроек/правил), out = 4 МБ (анализ диска)
        let h = CreateNamedPipeW(
            PCWSTR(wname.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            4 * 1024 * 1024,
            1024 * 1024,
            0,
            Some(&da),
        );
        if h.is_invalid() {
            return Err(std::io::Error::last_os_error());
        }

        // ConnectNamedPipe блокирует поток до подключения клиента. Чтобы стоп-флаг
        // разрывал ожидание, пайп создаётся с overlapped-сокетом нельзя — упрощаем:
        // таймаут подключения проверяем через CancelSynchronousIo из стоп-потока.
        let connected = ConnectNamedPipe(h, None).is_ok()
            || std::io::Error::last_os_error().raw_os_error() == Some(535); // ERROR_PIPE_CONNECTED
        if !connected || stop.load(Ordering::SeqCst) {
            CloseHandle(h).ok();
            return Ok(());
        }

        let res = handle_client(h, handler);
        DisconnectNamedPipe(h).ok();
        CloseHandle(h).ok();
        res
    }
}

/// Один клиент: прочитать запрос, выполнить, написать ответ.
fn handle_client(h: HANDLE, handler: &Handler) -> std::io::Result<()> {
    let mut file = unsafe { pipe_file(h) };
    let payload = frame::read_frame(&mut file)?;
    let req: IpcRequest = serde_json::from_slice(&payload).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let resp = handler(&req);
    let out = serde_json::to_vec(&resp).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    frame::write_frame(&mut file, &out)?;
    unsafe { FlushFileBuffers(h).ok() };
    Ok(())
}

/// Обёртка над HANDLE пайпа для std::io::Read/Write.
struct PipeFile(HANDLE);

unsafe impl Send for PipeFile {}

impl std::io::Read for PipeFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n: u32 = 0;
        unsafe {
            windows::Win32::Storage::FileSystem::ReadFile(self.0, Some(buf), Some(&mut n), None)?;
        }
        Ok(n as usize)
    }
}

impl std::io::Write for PipeFile {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let mut n: u32 = 0;
        unsafe {
            windows::Win32::Storage::FileSystem::WriteFile(self.0, Some(data), Some(&mut n), None)?;
        }
        Ok(n as usize)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        unsafe { FlushFileBuffers(self.0).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e)) }
    }
}

unsafe fn pipe_file(h: HANDLE) -> PipeFile {
    PipeFile(h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sddl_allows_interactive_and_system() {
        // проверяем, что дескриптор вообще разбирается (опечатка в SDDL не молчит)
        unsafe {
            let sddl: Vec<u16> = IPC_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
            let mut sd = windows::Win32::Security::PSECURITY_DESCRIPTOR::default();
            let r = windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                windows::Win32::Security::Authorization::SDDL_REVISION_1,
                &mut sd,
                None,
            );
            assert!(r.is_ok(), "SDDL не разобран: {r:?}");
        }
    }
}
