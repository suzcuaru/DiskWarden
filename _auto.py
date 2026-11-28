import io
ROOT = r"C:\Users\Suzuc\Downloads\disk-manager (2)\src-tauri\src"


def edit(p, pairs):
    p = ROOT + "\\" + p
    s = io.open(p, encoding="utf-8").read()
    for a, b in pairs:
        assert a in s, (p, a[:80])
        s = s.replace(a, b, 1)
    io.open(p, "w", encoding="utf-8", newline="\n").write(s)


edit("main.rs", [
    ('''fn toggle_autostart(app: &tauri::AppHandle) {
    let conn = db::open();
    let want = !db::get_settings(&conn).autostart;
    db::set_setting(&conn, "autostart", &want.to_string());
    let _ = if want { app.autolaunch().enable() } else { app.autolaunch().disable() };
    rebuild_tray(app);
}''', '''// ───────────────────────── автозапуск с Windows ─────────────────────────
// Через планировщик задач (ONLOGON, с наивысшими правами): программа работает
// от администратора, и обычная запись в реестре вызывала бы запрос UAC при каждом
// входе. Задача запускает программу с ключом --autostart — она открывается сразу
// в трее, не показывая окно.
const AUTOSTART_TASK: &str = "DiskWarden Autostart";

#[cfg(windows)]
fn schtasks(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks")
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn autostart_registered() -> bool {
    schtasks(&["/Query", "/TN", AUTOSTART_TASK])
}

#[cfg(windows)]
fn autostart_apply(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    if on {
        schtasks(&[
            "/Create", "/TN", AUTOSTART_TASK, "/SC", "ONLOGON", "/RL", "HIGHEST", "/F",
            &format!("/TR \\"{exe}\\" --autostart"),
        ]);
    } else {
        schtasks(&["/Delete", "/TN", AUTOSTART_TASK, "/F"]);
    }
}

#[cfg(not(windows))]
fn autostart_registered() -> bool {
    false
}

#[cfg(not(windows))]
fn autostart_apply(_on: bool) {}

/// Привести задачу в соответствие с настройкой (вызывается при старте и смене).
fn autostart_sync() {
    let want = db::get_settings(&db::open()).autostart;
    if autostart_registered() != want {
        autostart_apply(want);
    }
}

fn toggle_autostart(app: &tauri::AppHandle) {
    let conn = db::open();
    let want = !db::get_settings(&conn).autostart;
    db::set_setting(&conn, "autostart", &want.to_string());
    drop(conn);
    autostart_apply(want);
    rebuild_tray(app);
}'''),
    ('''            let start_minimized = {
                let c = db::open();
                db::get_settings(&c).startMinimized
            };''', '''            let start_minimized = std::env::args().any(|a| a == "--autostart") || {
                let c = db::open();
                db::get_settings(&c).startMinimized
            };'''),
    ('''            // автозапуск согласно настройке
            {
                let c = db::open();
                let s = db::get_settings(&c);
                let _ = if s.autostart { app.autolaunch().enable() } else { app.autolaunch().disable() };
            }''', '''            // автозапуск согласно настройке; старую запись в реестре (без прав) убираем
            {
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    let _ = std::process::Command::new("reg")
                        .args(["delete", r"HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run", "/v", "DiskWarden", "/f"])
                        .creation_flags(0x0800_0000)
                        .output();
                }
                let _ = app;
                autostart_sync();
            }'''),
    ('''                let c = db::open();
                let s = db::get_settings(&c);
                drop(c);
                let _ = if s.autostart { poll_app.autolaunch().enable() } else { poll_app.autolaunch().disable() };
            });''', '''            });'''),
    ("use tauri_plugin_autostart::ManagerExt;\n", ""),
])
s = (ROOT + r"\main.rs")
s = io.open(s, encoding="utf-8").read()
a = '''        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
'''
assert a in s
s = s.replace(a, "", 1)
io.open(s, "w", encoding="utf-8", newline="\n").write(s)
print("ok")
