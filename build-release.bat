@echo off
rem ===========================================================================
rem  DiskWarden - сборка релиза в dst\
rem
rem  1) типы + i18n + Next.js static export (out\)
rem  2) Rust-ядро (Tauri, release) + установщик NSIS
rem  3) установка + портативная версия (exe + ui\) в dst\
rem  4) подпись Authenticode сертификатом CN=SuzucaRU из хранилища пользователя
rem
rem  Версия берётся из src-tauri\tauri.conf.json - в одном месте, вручную
rem  менять ничего не нужно. Ключ аргументы:
rem     build-release.bat          - полная сборка
rem     build-release.bat /nosign  - без подписи
rem     build-release.bat /clean   - чистая пересборка Rust (rm target\release)
rem  Пароль сертификата в файле НЕ хранится: подпись идёт по отпечатку
rem  сертификата из хранилища CurrentUser\My (см. backup-source.bat для pfx).
rem ===========================================================================
setlocal EnableExtensions EnableDelayedExpansion
cd /d "%~dp0"

set SIGN=1
set CLEAN=0
:args
if "%~1"=="" goto args_done
if /i "%~1"=="/nosign" (set SIGN=0 & shift & goto args)
if /i "%~1"=="/clean"  (set CLEAN=1 & shift & goto args)
if /i "%~1"=="/?"      goto usage
echo [!] Неизвестный аргумент: %~1
goto usage
:usage
echo Использование: build-release.bat [/nosign] [/clean]
exit /b 1
:args_done


rem ---- версия из tauri.conf.json -------------------------------------------
set VERSION=
for /f "usebackq tokens=* delims=" %%A in (`powershell -NoProfile -Command "(Get-Content -Raw 'src-tauri\tauri.conf.json' | ConvertFrom-Json).version"`) do set VERSION=%%A
if not defined VERSION (echo [X] Не удалось прочитать версию из src-tauri\tauri.conf.json & exit /b 1)
for /f "usebackq tokens=* delims=" %%A in (`powershell -NoProfile -Command "(Get-Content -Raw 'package.json' | ConvertFrom-Json).version"`) do set PKGVER=%%A
echo.
echo === DiskWarden %VERSION% - сборка релиза ===
echo.

rem ---- [1/5] проверки окружения --------------------------------------------
echo [1/5] Проверка окружения
where cargo >nul 2>&1 || (echo [X] cargo не найден - установите Rust & exit /b 1)
where node  >nul 2>&1 || (echo [X] node не найден - установите Node.js & exit /b 1)
if not exist "node_modules" (
    echo     node_modules отсутствует - выполняю npm install
    call npm install --no-audit --no-fund || (echo [X] npm install завершился ошибкой & exit /b 1)
)
if not exist "suzucaru.pfx" if %SIGN%==1 echo [!] suzucaru.pfx не найден - подпись возможна только по хранилищу сертификатов

rem ---- [2/5] интерфейс ------------------------------------------------------
echo [2/5] Интерфейс: типы, i18n, Next.js export
call npx tsc --noEmit 2>nul
call node scripts\i18n-check.cjs
call npx next build --webpack || (echo [X] Ошибка сборки интерфейса & exit /b 1)
if not exist "out\index.html" (echo [X] out\index.html не создан & exit /b 1)

rem ---- [3/5] Rust-ядро -----------------------------------------------------
echo [3/5] Ядро: Rust release + установщик NSIS
if %CLEAN%==1 (
    echo     чистая пересборка: удаляю src-tauri\target\release
    if exist "src-tauri\target\release" rmdir /s /q "src-tauri\target\release"
)
rem запущенный экземпляр блокирует exe - сообщаем, но не убиваем чужой процесс
tasklist /fi "imagename eq DiskWarden.exe" 2>nul | %SystemRoot%\System32\find.exe /i "DiskWarden.exe" >nul && echo [!] DiskWarden.exe запущен - закройте его, иначе линковка упадёт
pushd src-tauri
call npx @tauri-apps/cli@2 build || (popd & echo [X] Ошибка сборки Tauri & exit /b 1)
popd

set SETUP=src-tauri\target\release\bundle\nsis\DiskWarden_%VERSION%_x64-setup.exe
set EXE=src-tauri\target\release\diskwarden.exe
if not exist "%SETUP%" (echo [X] Не найден установщик %SETUP% & exit /b 1)
if not exist "%EXE%"    (echo [X] Не найден src-tauri\target\release\diskwarden.exe & exit /b 1)
rem ---- [3/5] служба: отдельный установщик (без GUI) ---------------------
echo [3/5] Служба: cargo --no-default-features + NSIS
if exist "dst\DiskWarden-Service-Setup-%VERSION%.exe" del /q "dst\DiskWarden-Service-Setup-%VERSION%.exe" 2>nul
if %SIGN%==0 goto svc_nosign
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-service-installer.ps1
if errorlevel 1 goto svc_fail
goto svc_ok
:svc_nosign
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-service-installer.ps1 -NoSign
if errorlevel 1 goto svc_fail
goto svc_ok
:svc_fail
echo [X] Не собрался установщик службы
exit /b 1
:svc_ok
set SVC_SETUP=dst\DiskWarden-Service-Setup-%VERSION%.exe
if not exist "%SVC_SETUP%" (echo [X] Не найден установщик службы %SVC_SETUP% & exit /b 1)


rem ---- [4/5] dst: установка + портативная ----------------------------------
echo [4/5] Сборка dst\
if not exist dst mkdir dst
rem старые артефакты этой версии убираем, чтобы не подмешать устаревшее
del /q "dst\DiskWarden-Setup-%VERSION%.exe" 2>nul
del /q "dst\DiskWarden-Portable-%VERSION%.zip" 2>nul
if exist "dst\DiskWarden-Portable-%VERSION%" rmdir /s /q "dst\DiskWarden-Portable-%VERSION%"

copy /y "%SETUP%" "dst\DiskWarden-Setup-%VERSION%.exe" >nul || (echo [X] Не удалось скопировать установщик & exit /b 1)

set PORTDIR=dst\DiskWarden-Portable-%VERSION%
mkdir "%PORTDIR%"
copy /y "%EXE%" "%PORTDIR%\DiskWarden.exe" >nul
xcopy /e /i /y out "%PORTDIR%\ui" >nul
powershell -NoProfile -Command "Compress-Archive -Path '%PORTDIR%' -DestinationPath 'dst\DiskWarden-Portable-%VERSION%.zip' -Force" || (echo [X] Не удалось упаковать портативную версию & exit /b 1)

rem ---- [5/5] подпись -------------------------------------------------------
rem Линейная форма с goto: внутри скобочных блоков exit /b после call не выходил
rem из скрипта, и батник возвращал 0 при неудачной подписи.
if %SIGN%==0 goto nosign
echo [5/5] Подпись Authenticode
call :sign_file "dst\DiskWarden-Setup-%VERSION%.exe"
if errorlevel 1 goto fail
call :sign_file "src-tauri\target\release\diskwarden.exe"
if errorlevel 1 goto fail
call :sign_file "%SVC_SETUP%"
if errorlevel 1 goto fail
rem пересобираем портативный zip уже с подписанным exe
copy /y "%EXE%" "%PORTDIR%\DiskWarden.exe" >nul
powershell -NoProfile -Command "Compress-Archive -Path '%PORTDIR%' -DestinationPath 'dst\DiskWarden-Portable-%VERSION%.zip' -Force"
if errorlevel 1 goto fail
goto signed
:nosign
echo [5/5] Подпись пропущена - /nosign
:signed
rmdir /s /q "%PORTDIR%"

rem ---- итог ----------------------------------------------------------------
echo.
echo === Готово ===
dir /b dst
echo.
echo Версия: %VERSION%   Подпись: %SIGN%
echo Установщик:  dst\DiskWarden-Setup-%VERSION%.exe
echo Портативная: dst\DiskWarden-Portable-%VERSION%.zip
echo Служба:     dst\DiskWarden-Service-Setup-%VERSION%.exe
exit /b 0
:fail
if defined PORTDIR if exist "%PORTDIR%" rmdir /s /q "%PORTDIR%"
echo.
echo [X] Сборка прервана с ошибкой.
exit /b 1


rem ---------------------------------------------------------------------------
rem Подписать один файл сертификатом CN=SuzucaRU.
rem Приоритет - suzucaru.pfx - пароль спрашивается интерактивно - ввод не
rem сохраняется в файл. Нет pfx - сертификат из хранилища CurrentUser\My.
rem signtool ищется во всех установленных версиях Windows SDK.
rem ---------------------------------------------------------------------------
:sign_file
rem %~1 - подписываемый файл. Возврат: 0 - подписан, 1 - ошибка.
rem
rem Порядок: 1) suzucaru.pfx + пароль из переменной окружения DW_PFX_PASSWORD
rem          (если она задана), 2) иначе сертификат CN=SuzucaRU из хранилища.
rem Пароль в файле не хранится и НЕ запрашивается интерактивно: батник
rem рассчитан на запуск без ввода - из терминала, планировщика или агента.
rem signtool ищется в x64-подкаталогах всех установленных версий Windows SDK.
set "SIGNTOOL="
rem только x64-подкаталоги версий SDK: dir /s /b без маски первым находит arm\signtool.exe,
rem который не запускается на x64 Windows ("не совместима с версией Windows").
for /f "delims=" %%P in ('dir /b /ad "C:\Program Files (x86)\Windows Kits\10\bin\" 2^>nul') do (
    if not defined SIGNTOOL if exist "C:\Program Files (x86)\Windows Kits\10\bin\%%P\x64\signtool.exe" set "SIGNTOOL=C:\Program Files (x86)\Windows Kits\10\bin\%%P\x64\signtool.exe"
)
if not defined SIGNTOOL (
    echo [!] signtool не найден - установите Windows SDK. Файл не подписан: %~1
    exit /b 1
)
if defined DW_PFX_PASSWORD (
    if exist "suzucaru.pfx" (
        "%SIGNTOOL%" sign /fd SHA256 /f suzucaru.pfx /p !DW_PFX_PASSWORD! /tr http://timestamp.digicert.com /td SHA256 "%~1"
        goto :sign_check
    )
)
"%SIGNTOOL%" sign /fd SHA256 /n "SuzucaRU" /tr http://timestamp.digicert.com /td SHA256 "%~1"
:sign_check
if errorlevel 1 (
    echo [X] Подпись не выполнена: %~1
    exit /b 1
)
"%SIGNTOOL%" verify /pa /q "%~1"
if errorlevel 1 (
    echo [X] Проверка подписи не удалась: %~1
    exit /b 1
)
echo     подписан: %~1
exit /b 0
