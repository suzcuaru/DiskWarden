// Значок в системном трее:
//  - правый клик → быстрая панель DiskWarden (диски, состояние, правила, действия);
//    Shift + правый клик → классическое меню;
//  - левый клик → главное окно.
// Панель — прозрачное webview-окно без рамки, создаётся при первом открытии.
#![allow(dead_code)]

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::OnceLock;

use tauri::menu::Menu;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const PANEL_LABEL: &str = "tray-panel";
/// Логический размер панели.
const PANEL_SIZE: (f64, f64) = (416.0, 470.0);

static BASE_URL: OnceLock<String> = OnceLock::new();
/// Момент последнего показа/скрытия панели и последнего клика по значку (мс).
static LAST_TOGGLE_MS: AtomicI64 = AtomicI64::new(0);
static LAST_TRAY_CLICK_MS: AtomicI64 = AtomicI64::new(0);
/// Наше собственное знание о том, открыта ли панель: события системы unreliable.
static PANEL_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Классическое меню трея (показывается только по Shift + правый клик).
pub static NATIVE_MENU: OnceLock<Menu<tauri::Wry>> = OnceLock::new();

pub fn set_base_url(url: String) {
    let _ = BASE_URL.set(url);
}

fn native_menu() -> Option<Menu<tauri::Wry>> {
    NATIVE_MENU.get().cloned()
}

fn shift_pressed() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
        unsafe { (GetKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Вертикальная координата позиции (физическая или логическая — в тех же единицах).
fn pos_y(p: &tauri::Position) -> f64 {
    match p {
        tauri::Position::Physical(v) => v.y as f64,
        tauri::Position::Logical(v) => v.y,
    }
}

/// Создать (или взять существующее) окно панели.
fn popup(app: &AppHandle) -> Option<WebviewWindow> {
    if let Some(w) = app.get_webview_window(PANEL_LABEL) {
        return Some(w);
    }
    let base = BASE_URL.get()?;
    let url: tauri::Url = format!("{base}/tray.html").parse().ok()?;
    WebviewWindowBuilder::new(app, PANEL_LABEL, WebviewUrl::External(url))
        .title("DiskWarden")
        .inner_size(PANEL_SIZE.0, PANEL_SIZE.1)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .build()
        .ok()
}

/// Разместить панель над значком: (x, top) — физические координаты курсора и значка.
fn place(win: &WebviewWindow, cursor_x: f64, top: f64) {
    let (sc, mon_x, mon_y, mon_w) = match win.primary_monitor() {
        Ok(Some(m)) => (m.scale_factor(), m.position().x as f64, m.position().y as f64, m.size().width as f64),
        _ => (1.0, 0.0, 0.0, 1920.0),
    };
    let (w, h) = (PANEL_SIZE.0 * sc, PANEL_SIZE.1 * sc);
    // правый край панели — у курсора
    let mut x = cursor_x - w + 16.0 * sc;
    let mut y = top - h - 6.0 * sc;
    x = x.clamp(mon_x + 8.0 * sc, (mon_x + mon_w - w - 8.0 * sc).max(mon_x));
    if y < mon_y {
        y = mon_y + 8.0 * sc;
    }
    let _ = win.set_size(tauri::PhysicalSize::new(w as u32, h as u32));
    let _ = win.set_position(PhysicalPosition::new(x as i32, y as i32));
}

pub fn hide_panel(app: &AppHandle) {
    PANEL_OPEN.store(false, Ordering::Relaxed);
    if let Some(w) = app.get_webview_window(PANEL_LABEL) {
        let _ = w.hide();
    }
}

/// Быстрая панель: открыта — скрыть, закрыта — показать. Без проверки фокуса:
/// правый клик по значку всегда переключает детерминированно.
fn toggle_panel(app: &AppHandle, cursor_x: f64, top: f64) {
    // дребезг: события Click Down/Up приходят парами, а shell иногда шлёт несколько подряд
    let now = now_ms();
    if now - LAST_TOGGLE_MS.load(Ordering::Relaxed) < 350 {
        return;
    }
    LAST_TOGGLE_MS.store(now, Ordering::Relaxed);
    // повторный правый клик закрывает открытую панель — состояние ведём сами,
    // is_visible() не доверяем: к моменту клика окно могло скрыться по потере фокуса
    if PANEL_OPEN.load(Ordering::Relaxed) {
        hide_panel(app);
        return;
    }
    if let Some(w) = popup(app) {
        place(&w, cursor_x, top);
        let _ = w.show();
        PANEL_OPEN.store(true, Ordering::Relaxed);
        // фокус нужен для закрытия по клику мимо панели; берём его после показа
        let _ = w.set_focus();
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Панель потеряла фокус. Клик по самому значку тоже снимает фокус с окна —
/// такой случай игнорируем: показать/скрыть решает обработчик клика.
pub fn on_focus_lost(app: &AppHandle) {
    if now_ms() - LAST_TRAY_CLICK_MS.load(Ordering::Relaxed) < 700 {
        return;
    }
    hide_panel(app);
}

/// Предсоздать окно панели скрытым — чтобы первый правый клик открывал мгновенно.
pub fn init(app: &AppHandle) {
    let _ = popup(app);
}

/// Обработчик событий значка (вызывается из on_tray_icon_event).
pub fn on_event(tray: &tauri::tray::TrayIcon<tauri::Wry>, event: TrayIconEvent) {
    let app = tray.app_handle().clone();
    match event {
        TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Down, position, rect, .. } => {
            LAST_TRAY_CLICK_MS.store(now_ms(), Ordering::Relaxed);
            // классическое меню — только с Shift: иначе его место занимает панель
            if shift_pressed() {
                let _ = tray.set_menu(native_menu());
            } else {
                let _ = tray.set_menu(None::<Menu<tauri::Wry>>);
                toggle_panel(&app, position.x, pos_y(&rect.position));
            }
        }
        TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Up, .. } => {
            // меню (если было) уже показано — снова отвязываем, чтобы ПКМ открывал панель
            let _ = tray.set_menu(None::<Menu<tauri::Wry>>);
        }
        _ => {}
    }
}
