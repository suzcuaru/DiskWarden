// Трей-иконка для режима без окна (Windows 8/8.1, Server 2012/2012 R2).
// Окно интерфейса там невозможно: WebView2 не новее 109. Программа работает как
// локальное веб-приложение, но при этом остаётся нормальным десктопным
// процессом: значок в трее, меню «Открыть в браузере» и «Выход».
//
// Только Win32 + windows-rs: никакого WebView2, Tauri и второго рантайма.
// Работает в обеих сборках (с gui и без), но вызывается только на Legacy.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, HWND_MESSAGE, IMAGE_FLAGS,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    TrackPopupMenu, TranslateMessage, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WNDCLASSW, WM_COMMAND,
    WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
};

const CLASS: PCWSTR = w!("DiskWardenLegacyTray");
const TRAY_MSG: u32 = 0x0400 + 1; // WM_USER + 1
const ID_OPEN: u16 = 1;
const ID_EXIT: u16 = 2;

/// Запустить поток с трей-иконкой. `exit` выставляется из меню «Выход» —
/// основной поток headless-режима завершается.
pub fn spawn(url: Arc<String>, exit: &'static AtomicBool) {
    let _ = std::thread::Builder::new().name("dw-legacy-tray".into()).spawn(move || unsafe {
        run(&url, exit);
    });
}

unsafe fn run(url: &str, exit: &'static AtomicBool) {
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
        hIcon: tray_icon().unwrap_or_default(),
        ..Default::default()
    };
    let tip: Vec<u16> = "DiskWarden (web)".encode_utf16().collect();
    let n = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    let added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();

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
                    crate::headless::open_in_browser(url);
                }
            }
            WM_COMMAND => match msg.wParam.0 as u16 {
                ID_OPEN => crate::headless::open_in_browser(url),
                ID_EXIT => {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                    exit.store(true, Ordering::SeqCst);
                    PostQuitMessage(0);
                }
                _ => {}
            },
            WM_DESTROY => {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                PostQuitMessage(0);
            }
            _ => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let _ = AppendMenuW(menu, MF_STRING, ID_OPEN as usize, w!("Открыть в браузере"));
    let _ = AppendMenuW(menu, MF_STRING, ID_EXIT as usize, w!("Выход"));

    let mut pt = windows::Win32::Foundation::POINT::default();
    let _ = GetCursorPos(&mut pt);
    // перед TrackPopupMenu окно должно быть на переднем плане, иначе меню
    // не закрывается по щелчку вне его
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> windows::Win32::Foundation::LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// HICON из встроенного ICO (16×16, 32 bpp) — без внешних файлов.
/// Используется и упрощённым треем сервера (server_tray.rs).
pub(crate) fn tray_icon() -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    const ICO: &[u8] = include_bytes!("../icons/icon.ico");
    let count = u16::from_le_bytes(ICO.get(4..6)?.try_into().ok()?) as usize;
    for i in 0..count {
        let e = 6 + i * 16;
        if ICO.get(e) != Some(&16) || ICO.get(e + 1) != Some(&16) {
            continue;
        }
        let size = u32::from_le_bytes(ICO.get(e + 8..e + 12)?.try_into().ok()?) as usize;
        let off = u32::from_le_bytes(ICO.get(e + 12..e + 16)?.try_into().ok()?) as usize;
        let bits = ICO.get(off..off + size)?;
        return unsafe {
            CreateIconFromResourceEx(bits, BOOL(1), 0x0003_0000, 16, 16, IMAGE_FLAGS::default()).ok()
        };
    }
    None
}
