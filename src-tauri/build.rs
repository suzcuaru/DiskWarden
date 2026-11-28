fn main() {
    println!("cargo:rerun-if-env-changed=DW_NO_ADMIN");
    // Базовый манифест Tauri (зависимость Common-Controls обязательна — без неё
    // SxS даёт «параллельная конфигурация неправильна») + requireAdministrator
    // (реальный SMART/очистка системных каталогов) + PerMonitorV2 DPI.
    // DW_NO_ADMIN=1 — собрать без запроса UAC (тесты/пользователи без прав).
    // Таблицы SMART SATA-дисков Windows отдаёт только процессу с правами администратора
    // (root\wmi и IOCTL_STORAGE_PREDICT_FAILURE), поэтому по умолчанию — requireAdministrator.
    // DW_NO_ADMIN=1 — сборка без UAC (тесты): тогда SMART есть только у NVMe и температуры.
    let level = if std::env::var("DW_NO_ADMIN").is_ok() { "asInvoker" } else { "requireAdministrator" };
    let manifest = format!(include_str!("app-manifest.xml"), level = level);
    let attrs = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new().app_manifest(manifest));
    tauri_build::try_build(attrs).expect("build error");
}
