use std::path::Path;

/// Единый список языков программы и установщика: src/locales/languages.json.
/// Из него генерируются installer-languages.nsh (MUI_LANGUAGE) и файлы
/// nsis-languages/<lang>.nsh с переводами служебных сообщений Tauri.
/// Чтобы появиться в установщике, язык достаточно добавить в манифест.
#[derive(serde::Deserialize, Clone)]
struct LangDef {
    code: String,
    nsis: String,
}

// Служебные сообщения шаблона Tauri (см. nsis/x64/English.nsh). Ключ — имя
// LangString, значение — английский текст (fallback для языков без перевода).
const MESSAGES: &[(&str, &str)] = &[
    ("addOrReinstall", "Add/Reinstall components"),
    ("alreadyInstalled", "Already Installed"),
    ("alreadyInstalledLong", "${PRODUCTNAME} ${VERSION} is already installed. Select the operation you want to perform and click Next to continue."),
    ("appRunning", "{{product_name}} is running! Please close it first then try again."),
    ("noPermissionToCloseApp", "Insufficient permissions to close {{product_name}}, please close it and try again"),
    ("appRunningOkKill", "{{product_name}} is running!$\\nClick OK to kill it"),
    ("chooseMaintenanceOption", "Choose the maintenance option to perform."),
    ("chooseHowToInstall", "Choose how you want to install ${PRODUCTNAME}."),
    ("createDesktop", "Create desktop shortcut"),
    ("dontUninstall", "Do not uninstall"),
    ("dontUninstallDowngrade", "Do not uninstall (Downgrading without uninstall is disabled for this installer)"),
    ("failedToKillApp", "Failed to kill {{product_name}}. Please close it first then try again"),
    ("installingWebview2", "Installing WebView2..."),
    ("newerVersionInstalled", "A newer version of ${PRODUCTNAME} is already installed! It is not recommended that you install an older version. Select the operation you want to perform and click Next to continue."),
    ("older", "older"),
    ("olderOrUnknownVersionInstalled", "An $ExistingVersionKind version of ${PRODUCTNAME} is installed on your system. It's recommended that you uninstall the current version before installing. Select the operation you want to perform and click Next to continue."),
    ("silentDowngrades", "Downgrades are disabled for this installer, can't proceed with the silent installer, please use the graphical interface installer instead.$\\n"),
    ("unableToUninstall", "Unable to uninstall!"),
    ("uninstallApp", "Uninstall ${PRODUCTNAME}"),
    ("uninstallBeforeInstalling", "Uninstall before installing"),
    ("unknown", "unknown"),
    ("webview2AbortError", "Failed to install WebView2! The app can't run without it. Try restarting the installer."),
    ("webview2DownloadError", "Error: Downloading WebView2 Failed - $Webview2DownloadResult"),
    ("webview2DownloadSuccess", "WebView2 bootstrapper downloaded successfully"),
    ("webview2Downloading", "Downloading WebView2 bootstrapper..."),
    ("webview2InstallError", "Error: Installing WebView2 failed with exit code $Webview2InstallExitCode"),
    ("webview2InstallSuccess", "WebView2 installed successfully"),
    ("deleteAppData", "Delete the application data"),
];

// Переводы для русского; остальные языки получают английский fallback —
// страницы MUI всё равно будут на выбранном языке (переводит сам NSIS).
fn ru(key: &str) -> Option<&'static str> {
    Some(match key {
        "addOrReinstall" => "Добавить/переустановить компоненты",
        "alreadyInstalled" => "Уже установлено",
        "alreadyInstalledLong" => "${PRODUCTNAME} ${VERSION} уже установлен. Выберите действие и нажмите «Далее», чтобы продолжить.",
        "appRunning" => "{{product_name}} запущен! Закройте его и попробуйте снова.",
        "noPermissionToCloseApp" => "Недостаточно прав для закрытия {{product_name}}. Закройте его вручную и попробуйте снова.",
        "appRunningOkKill" => "{{product_name}} запущен!$\\nНажмите OK, чтобы завершить его",
        "chooseMaintenanceOption" => "Выберите действие обслуживания.",
        "chooseHowToInstall" => "Выберите способ установки ${PRODUCTNAME}.",
        "createDesktop" => "Создать ярлык на рабочем столе",
        "dontUninstall" => "Не удалять",
        "dontUninstallDowngrade" => "Не удалять (установка более старой версии без удаления отключена)",
        "failedToKillApp" => "Не удалось завершить {{product_name}}. Закройте его вручную и попробуйте снова",
        "installingWebview2" => "Установка WebView2...",
        "newerVersionInstalled" => "Более новая версия ${PRODUCTNAME} уже установлена! Установка старой версии не рекомендуется. Выберите действие и нажмите «Далее», чтобы продолжить.",
        "older" => "старую",
        "olderOrUnknownVersionInstalled" => "В системе установлена $ExistingVersionKind версия ${PRODUCTNAME}. Перед установкой рекомендуется удалить текущую версию. Выберите действие и нажмите «Далее», чтобы продолжить.",
        "silentDowngrades" => "Для этого установщика отключено понижение версии; тихая установка невозможна. Используйте обычный установщик.$\\n",
        "unableToUninstall" => "Не удалось удалить!",
        "uninstallApp" => "Удалить ${PRODUCTNAME}",
        "uninstallBeforeInstalling" => "Удалить перед установкой",
        "unknown" => "неизвестную",
        "webview2AbortError" => "Не удалось установить WebView2! Без него приложение не работает. Попробуйте запустить установщик ещё раз.",
        "webview2DownloadError" => "Ошибка загрузки WebView2: $Webview2DownloadResult",
        "webview2DownloadSuccess" => "Средство загрузки WebView2 успешно скачано",
        "webview2Downloading" => "Загрузка средства установки WebView2...",
        "webview2InstallError" => "Ошибка установки WebView2 (код $Webview2InstallExitCode)",
        "webview2InstallSuccess" => "WebView2 успешно установлен",
        "deleteAppData" => "Удалить данные приложения",
        _ => return None,
    })
}

fn generate_languages() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = root.join("../src/locales/languages.json");
    println!("cargo:rerun-if-changed={}", manifest.display());

    let langs: Vec<LangDef> = std::fs::read_to_string(&manifest)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| {
            vec![
                LangDef { code: "ru".into(), nsis: "Russian".into() },
                LangDef { code: "en".into(), nsis: "English".into() },
            ]
        });

    // NSIS 3.x читает UTF-8 и без BOM; Tauri копирует custom language files
    // как есть, и BOM ломает makensis в скопированном файле.

    // Языки Russian/English задаются в tauri.conf.json (вставляются после
    // страниц MUI — иначе NSIS ругается). Для остальных языков из манифеста
    // дописываем вставку в сгенерированный English.nsh: Tauri подключает его
    // как раз в нужном месте.
    let mut extras = String::new();
    for l in langs.iter().filter(|l| l.nsis != "Russian" && l.nsis != "English") {
        let name: String = l.nsis.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        extras.push_str(&format!("!insertmacro MUI_LANGUAGE \"{}\"\n", l.nsis));
        extras.push_str(&format!("!include \"${{TAURIDIR}}\\nsis-languages\\{name}.nsh\"\n"));
    }

    let dir = root.join("nsis-languages");
    let _ = std::fs::create_dir_all(&dir);
    for l in &langs {
        let constant = format!("LANG_{}", l.nsis.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
        let mut file = String::from("; Сгенерировано build.rs из src/locales/languages.json — НЕ ПРАВИТЬ\n");
        for (key, en) in MESSAGES {
            let text = if l.code == "ru" { ru(key).unwrap_or(en) } else { en };
            file.push_str(&format!("LangString {key} ${{{constant}}} \"{text}\"\n"));
        }
        let name: String = l.nsis.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        if l.nsis == "English" {
            file.push_str(&extras);
        }
        let _ = std::fs::write(dir.join(format!("{name}.nsh")), file);
    }
}

/// Единый источник версии — файл VERSION в корне репозитория.
/// Превращает её в переменную окружения DW_VERSION (в коде: env!("DW_VERSION")).
/// Падает, если файла нет/версия не «X.Y.Z» или она расходится с Cargo.toml —
/// значит, забыли `node scripts/sync-version.cjs` после правки VERSION.
fn apply_version() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../VERSION");
    println!("cargo:rerun-if-changed={}", file.display());
    let v = std::fs::read_to_string(&file).unwrap_or_else(|e| {
        panic!(
            "Нет файла версии {}: {e}\nСоздайте файл с номером (например «2.8.0») и запустите `node scripts/sync-version.cjs`.",
            file.display()
        )
    });
    let v = v.trim();
    let ok = !v.is_empty()
        && v.split('.').count() == 3
        && v.chars().all(|c| c.is_ascii_digit() || c == '.');
    if !ok {
        panic!("VERSION должен содержать «X.Y.Z», сейчас: «{v}»");
    }
    let cargo = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    if cargo != v {
        panic!("VERSION ({v}) расходится с версией в Cargo.toml ({cargo}) — запустите `node scripts/sync-version.cjs`");
    }
    println!("cargo:rustc-env=DW_VERSION={v}");
}

fn main() {
    apply_version();
    generate_languages();

    // Сборка БЕЗ фичи «gui» (headless, Linux): tauri-build нельзя — он требует
    // зависимость tauri («missing cargo:dev instruction»). Манифест Windows
    // нужен только Windows-GUI; headless-Windows без манифеста работает
    // как asInvoker.
    if std::env::var("CARGO_FEATURE_GUI").is_err() {
        println!("cargo:rerun-if-changed=tauri.conf.json");
        return;
    }
    // Базовый манифест Tauri (зависимость Common-Controls обязательна — без неё
    // SxS даёт «параллельная конфигурация неправильна») + asInvoker + PerMonitorV2 DPI.
    //
    // asInvoker, а не requireAdministrator: привилегированные операции (SMART
    // SATA-таблицы, очистка системных каталогов) выполняет СЛУЖБА DiskWardenService
    // (LocalSystem) — клиент ходит в неё по именованному пайпу. Повышенный клиент
    // не видел сетевые диски, подключённые в обычной сессии, и требовал UAC при каждом запуске.
    // Ресурсы бандла (../out → ui/) tauri_build требует существующими даже для
    // cargo check — на чистом дереве кладём заглушку (настоящий out/ перезапишет).
    let out_dir = std::path::Path::new("../out");
    if !out_dir.exists() {
        let _ = std::fs::create_dir_all(out_dir);
        let _ = std::fs::write(out_dir.join("index.html"), "<!doctype html><title>DiskWarden</title>");
    }
    // В релизе клиент запускается от имени администратора (UAC при старте,
    // единый уровень целостности для single-instance); отладочная сборка
    // остаётся asInvoker, чтобы работал DW_NO_ADMIN без прав администратора.
    let level = if std::env::var("PROFILE").as_deref() == Ok("release") { "requireAdministrator" } else { "asInvoker" };
    let manifest = format!(include_str!("app-manifest.xml"), level = level);
    let attrs = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new().app_manifest(manifest));
    tauri_build::try_build(attrs).expect("build error");
}
