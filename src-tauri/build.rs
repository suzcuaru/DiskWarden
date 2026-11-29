fn main() {
    println!("cargo:rerun-if-env-changed=DW_NO_ADMIN");
    // Сборка БЕЗ фичи «gui» (headless, Linux): tauri-build нельзя — он требует
    // зависимость tauri («missing cargo:dev instruction»). Манифест Windows
    // нужен только Windows-GUI; headless-Windows без манифеста работает
    // как asInvoker (та же деградация, что у DW_NO_ADMIN-сборок).
    if std::env::var("CARGO_FEATURE_GUI").is_err() {
        println!("cargo:rerun-if-changed=tauri.conf.json");
        return;
    }
    // Базовый манифест Tauri (зависимость Common-Controls обязательна — без неё
    // SxS даёт «параллельная конфигурация неправильна») + requireAdministrator
    // (реальный SMART/очистка системных каталогов) + PerMonitorV2 DPI.
    // DW_NO_ADMIN=1 — собрать без запроса UAC (тесты/пользователи без прав).
    // Таблицы SMART SATA-дисков Windows отдаёт только процессу с правами администратора
    // (root\wmi и IOCTL_STORAGE_PREDICT_FAILURE), поэтому по умолчанию — requireAdministrator.
    // Ресурсы бандла (../out → ui/) tauri_build требует существующими даже для
    // cargo check — на чистом дереве кладём заглушку (настоящий out/ перезапишет).
    let out_dir = std::path::Path::new("../out");
    if !out_dir.exists() {
        let _ = std::fs::create_dir_all(out_dir);
        let _ = std::fs::write(out_dir.join("index.html"), "<!doctype html><title>DiskWarden</title>");
    }
    let level = if std::env::var("DW_NO_ADMIN").is_ok() { "asInvoker" } else { "requireAdministrator" };
    let manifest = format!(include_str!("app-manifest.xml"), level = level);
    let attrs = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new().app_manifest(manifest));
    tauri_build::try_build(attrs).expect("build error");
}
