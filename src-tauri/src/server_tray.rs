// Упрощённая трей-иконка серверного режима (аргумент --tray, сборка без GUI).
// Отдельный процесс рядом со службой: меню ПКМ — «Открыть веб», «Перезапустить»,
// «Выключить». Службой управляет через svcctl (права запуска/остановки
// пользователям выданы установщиком службы), адрес веб-панели берёт из
// настроек службы по IPC. Только Win32 + windows-rs, без WebView2 и Tauri.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, HWND_MESSAGE, IMAGE_FLAGS,
    KillTimer, MF_GRAYED, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetTimer, TrackPopupMenu, TranslateMessage, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, WNDCLASSW, WM_COMMAND, WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
    WM_TIMER,
};

const CLASS: PCWSTR = w!("DiskWardenServerTray");
const TRAY_MSG: u32 = 0x0400 + 1; // WM_USER + 1
const TIMER_ID: usize = 1;
const ID_OPEN: u16 = 1;
const ID_RESTART: u16 = 2;
const ID_STOP: u16 = 3;

/// Состояние службы для доступности пунктов меню: 0 — не установлена,
/// 1 — остановлена, 2 — работает.
static STATE: AtomicU8 = AtomicU8::new(2);
/// Язык меню: 0 — английский, 1 — русский (язык системы пользователя).
static LANG_RU: AtomicU8 = AtomicU8::new(0);
/// Данные трей-иконки — доступны обработчику таймера.
/// HWND внутри NOTIFYICONDATAW не Send — оборачиваем для static (доступ только из UI-потока трея).
struct SendNid(Option<NOTIFYICONDATAW>);
unsafe impl Send for SendNid {}
unsafe impl Sync for SendNid {}
static NID: Mutex<SendNid> = Mutex::new(SendNid(None));

/// Запустить трей в текущем потоке (блокирует до «Выключить»/WM_QUIT).
pub fn run() {
    // второй экземпляр трея не нужен
    let mutex = unsafe { CreateMutexW(None, false, w!("DiskWardenServerTrayMutex")) };
    match mutex {
        Ok(_) => {}
        Err(e) if e.code() == windows::core::HRESULT::from_win32(ERROR_ALREADY_EXISTS.0) => return,
        Err(_) => return,
    }
    let _mutex = mutex.expect("CreateMutexW"); // HANDLE живёт до конца процесса
    LANG_RU.store(is_russian() as u8, Ordering::Relaxed);
    unsafe { tray_loop() };
}

/// Язык системы: русский → 1049. Для остальных языков меню на английском.
fn is_russian() -> bool {
    unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() == 1049 }
}

fn menu_open() -> &'static str {
    if LANG_RU.load(Ordering::Relaxed) == 1 { "Открыть веб" } else { "Open web" }
}
fn menu_restart() -> &'static str {
    if LANG_RU.load(Ordering::Relaxed) == 1 { "Перезапустить" } else { "Restart" }
}
fn menu_stop() -> &'static str {
    if LANG_RU.load(Ordering::Relaxed) == 1 { "Выключить" } else { "Shut down" }
}
fn tip() -> &'static str {
    match STATE.load(Ordering::Relaxed) {
        2 if LANG_RU.load(Ordering::Relaxed) == 1 => "DiskWarden Server (работает)",
        2 => "DiskWarden Server (running)",
        1 if LANG_RU.load(Ordering::Relaxed) == 1 => "DiskWarden Server (остановлен)",
        1 => "DiskWarden Server (stopped)",
        _ => "DiskWarden Server",
    }
}

unsafe fn tray_loop() {
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: HINSTANCE::default(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        return;
    }
    let Ok(hwnd) = CreateWindowExW(
        Default::default(),
        CLASS,
        w!(""),
        Default::default(),
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        None,
        HINSTANCE::default(),
        None,
    ) else {
        return;
    };

    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_MSG,
        hIcon: crate::legacy_tray::tray_icon().unwrap_or_default(),
        ..Default::default()
    };
    set_tip(&mut nid);
    let added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
    *NID.lock().expect("NID") = SendNid(added.then_some(nid));

    // статус службы — раз в 5 с: подсказка и доступность пунктов меню
    SetTimer(hwnd, TIMER_ID, 5000, None);
    refresh_tip(hwnd);

    let mut msg = MSG::default();
    while added {
        if GetMessageW(&mut msg, HWND::default(), 0, 0).0 <= 0 {
            break; // 0 — WM_QUIT, -1 — ошибка
        }
        match msg.message {
            TRAY_MSG => {
                let mouse = msg.lParam.0 as u32;
                if mouse == WM_RBUTTONUP {
                    show_menu(hwnd);
                } else if mouse == WM_LBUTTONUP {
                    open_web();
                }
            }
            WM_COMMAND => match msg.wParam.0 as u16 {
                ID_OPEN => open_web(),
                ID_RESTART => {
                    crate::svcctl::restart();
                    refresh_tip(hwnd);
                }
                ID_STOP => {
                    crate::svcctl::stop();
                    // «Выключить» — служба остановлена, трей тоже уходит
                    if let Ok(mut g) = NID.lock() {
                        if let Some(n) = g.0.as_ref() {
                            let _ = Shell_NotifyIconW(NIM_DELETE, n);
                        }
                        g.0 = None;
                    }
                    PostQuitMessage(0);
                }
                _ => {}
            },
            WM_TIMER if msg.wParam.0 as usize == TIMER_ID => refresh_tip(hwnd),
            WM_DESTROY => {
                KillTimer(hwnd, TIMER_ID);
                if let Ok(mut g) = NID.lock() {
                    if let Some(n) = g.0.as_ref() {
                        let _ = Shell_NotifyIconW(NIM_DELETE, n);
                    }
                    g.0 = None;
                }
                PostQuitMessage(0);
            }
            _ => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

unsafe fn set_tip(nid: &mut NOTIFYICONDATAW) {
    let text = tip();
    let wide: Vec<u16> = text.encode_utf16().collect();
    let n = wide.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&wide[..n]);
    nid.szTip[n] = 0;
    nid.uFlags |= NIF_TIP;
}

/// Обновить подсказку по текущему состоянию службы (вызывается таймером).
unsafe fn refresh_tip(hwnd: HWND) {
    let st = crate::svcctl::status();
    STATE.store(
        if !st.installed {
            0
        } else if st.running {
            2
        } else {
            1
        },
        Ordering::Relaxed,
    );
    if let Ok(mut g) = NID.lock() {
        if let Some(nid) = g.0.as_mut() {
            set_tip(nid);
            let _ = Shell_NotifyIconW(NIM_MODIFY, nid);
        }
    }
    let _ = hwnd;
}

/// Адрес веб-панели из настроек службы (IPC): фактический порт, TLS по умолчанию.
fn web_url() -> Option<String> {
    // трей — тонкий клиент: настройки только через IPC, без прямого доступа к БД
    let s = crate::ipc::settings()?;
    let port = if s.webPortActual > 0 { s.webPortActual } else { s.webPort };
    if port <= 0 {
        return None;
    }
    Some(format!("https://127.0.0.1:{port}/"))
}

fn open_web() {
    if STATE.load(Ordering::Relaxed) != 2 {
        return; // служба не работает — веб-панели нет
    }
    if let Some(url) = web_url() {
        crate::headless::open_in_browser(&url);
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let running = STATE.load(Ordering::Relaxed) == 2;
    let installed = STATE.load(Ordering::Relaxed) != 0;
    let flags_open = if running { MF_STRING } else { MF_STRING | MF_GRAYED };
    let flags_stop = if running { MF_STRING } else { MF_STRING | MF_GRAYED };
    let flags_restart = if installed { MF_STRING } else { MF_STRING | MF_GRAYED };
    let _ = AppendMenuW(menu, flags_open, ID_OPEN as usize, wide(menu_open()));
    let _ = AppendMenuW(menu, flags_restart, ID_RESTART as usize, wide(menu_restart()));
    let _ = AppendMenuW(menu, flags_stop, ID_STOP as usize, wide(menu_stop()));

    let mut pt = windows::Win32::Foundation::POINT::default();
    let _ = GetCursorPos(&mut pt);
    // перед TrackPopupMenu окно должно быть на переднем плане, иначе меню
    // не закрывается по щелчку вне его
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
}

/// Строка меню в UTF-16 с нулём на конце.
fn wide(text: &'static str) -> PCWSTR {
    // утечка допустима: строк три, размер константный, живут до конца процесса
    let mut v: Vec<u16> = text.encode_utf16().collect();
    v.push(0);
    PCWSTR(Box::leak(v.into_boxed_slice()).as_ptr())
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
