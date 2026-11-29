// Самообновление: программа скачивает установщик из последнего GitHub-релиза,
// кладёт рядом маркер update.flag и запускает его тихо (/UPDATE /S).
// Дальше работает сам установщик (см. installer.nsh): PREINSTALL-хук закрывает
// работающий экземпляр, ставится новая версия, POSTINSTALL-хук удаляет мусор
// от обновления (папку update) и запускает свежую программу — миграция базы
// выполняется штатно при её старте, журнал живёт по своему сроку хранения.

use std::io::Write;

const RELEASE_API: &str = "https://api.github.com/repos/suzcuaru/DiskWarden/releases/latest";

/// curl.exe (штатный в Windows 10+) → байты ответа; HTTP-ошибки не проходят (--fail).
fn curl_bytes(args: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = std::process::Command::new("curl.exe");
    cmd.args(args).arg("--fail").arg("--location").arg("--silent").arg("--show-error");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("curl.exe недоступен: {e}"))?;
    if !out.status.success() {
        return Err(format!("curl: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

/// Скачать установщик из последнего релиза и запустить его в режиме обновления.
/// Ok — установщик запущен и всё сделает сам; Err — текст для тоста.
pub fn download_and_launch() -> Result<(), String> {
    // механизм обновления через NSIS-установщик — только Windows
    #[cfg(not(windows))]
    {
        let _ = RELEASE_API;
        return Err("обновление через установщик поддерживается только в Windows".into());
    }
    #[cfg(windows)]
    {
        download_and_launch_windows()
    }
}

#[cfg(windows)]
fn download_and_launch_windows() -> Result<(), String> {
    // 1) метаданные последнего релиза
    let meta = curl_bytes(&["-H", "Accept: application/vnd.github+json", RELEASE_API])?;
    let meta: serde_json::Value = serde_json::from_slice(&meta).map_err(|e| format!("ответ GitHub не JSON: {e}"))?;
    let tag = meta["tag_name"].as_str().ok_or("в ответе GitHub нет тега релиза")?.trim().trim_start_matches('v').to_string();
    let name = format!("DiskWarden-Setup-{tag}.exe");
    let asset = meta["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"].as_str() == Some(name.as_str())))
        .ok_or_else(|| format!("в релизе нет файла {name}"))?;
    let url = asset["browser_download_url"].as_str().ok_or("у файла релиза нет ссылки")?.to_string();
    let expect_size = asset["size"].as_i64().unwrap_or(0);

    // 2) папка обновления: старое содержимое — мусор, удаляем
    let dir = crate::db::data_dir()
        .map(|d| d.join("update"))
        .ok_or("не найдена папка данных")?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("не создать {display}: {e}", display = dir.display()))?;
    let setup = dir.join(&name);

    // 3) скачивание; сверяем размер с манифестом релиза — целостность без хэшей
    let bytes = curl_bytes(&[&url])?;
    if expect_size > 0 && bytes.len() as i64 != expect_size {
        return Err(format!("файл скачался не полностью: {} из {} байт", bytes.len(), expect_size));
    }
    let mut f = std::fs::File::create(&setup).map_err(|e| format!("не создать файл установщика: {e}"))?;
    f.write_all(&bytes).map_err(|e| format!("не записать установщик: {e}"))?;
    drop(f);

    // 4) маркер режима обновления — по нему POSTINSTALL-хук понимает, что это апдейт
    std::fs::write(dir.join("update.flag"), b"1").map_err(|e| format!("не записать маркер: {e}"))?;

    // 5) тихая установка; установщик сам закроет работающий экземпляр и запустит новую версию
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "start", "", &format!("{}", setup.display()), "/UPDATE", "/S"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn().map_err(|e| format!("не запустить установщик: {e}"))?;
    Ok(())
}
