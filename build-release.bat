@echo off
break off
rem ===========================================================================
rem  DiskWarden - сборка релиза в dst\
rem
rem  1) типы + i18n + Next.js static export (out\)
rem  2) Rust-ядро: GUI-клиент (DiskWarden.exe) и серверная сборка без GUI
rem     (DiskWardenService.exe - ядро + веб-служба)
rem  3) единый установщик NSIS: dst\DiskWarden-Setup-<версия>.exe
rem     (сам определяет редакцию ОС: полный Desktop / Server Core / только веб)
rem  4) портативная версия (2 exe + README) в dst\
rem  5) подпись Authenticode сертификатом CN=SuzucaRU из хранилища пользователя
rem
rem  Версия берётся из файла VERSION в корне репозитория - в одном месте.
rem  Ключевые аргументы:
rem     build-release.bat          - полная сборка
rem     build-release.bat /nosign  - без подписи
rem     build-release.bat /clean   - чистая пересборка Rust (rm target\release)
rem  Пароль сертификата в файле НЕ хранится: подпись идёт по сертификату
rem  из хранилища CurrentUser\My (см. backup-source.bat для pfx).
rem ===========================================================================
setlocal EnableExtensions EnableDelayedExpansion
cd /d "%~dp0"

set SIGN=1
set CLEAN=0
:args
if "%~1"=="" goto args_done
if /i "%~1"=="/nosign" (set SIGN=0 & shift & goto args)
if /i "%~1"=="/clean" (set CLEAN=1 & shift & goto args)
echo Неизвестный аргумент: %~1
goto usage
:usage
echo Использование: build-release.bat [/nosign] [/clean]
exit /b 1
:args_done

rem ---- версия из файла VERSION ---------------------------------------------
set VERSION=
set /p "VERSION=" < "VERSION" 2>nul
if not defined VERSION (echo [X] Не удалось прочитать версию из файла VERSION & exit /b 1)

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

rem ---- чистка dst: в релизе только артефакты текущей версии ----------------
if exist dst rmdir /s /q dst
if exist dst rmdir /s /q dst
if not exist dst mkdir dst

rem ---- [3/5] Rust-ядро: GUI-клиент и сервисная сборка ----------------------
echo [3/5] Ядро: GUI-клиент и сервисная сборка
if %CLEAN%==1 (
    echo     чистая пересборка: удаляю src-tauri\target\release
    if exist "src-tauri\target\release" rmdir /s /q "src-tauri\target\release"
)
rem запущенный экземпляр блокирует exe - сообщаем, но не убиваем чужой процесс
tasklist /fi "imagename eq DiskWarden.exe" >"%TEMP%\dw-tasklist.txt" 2>nul
%SystemRoot%\System32\find.exe /i "DiskWarden.exe" "%TEMP%\dw-tasklist.txt" >nul 2>&1
if not errorlevel 1 echo [!] DiskWarden.exe запущен - закройте его, иначе линковка упадёт
del /q "%TEMP%\dw-tasklist.txt" 2>nul

set "NSISEXE=%LOCALAPPDATA%\tauri\NSIS\makensis.exe"
if not exist "%NSISEXE%" (echo [X] makensis не найден: %LOCALAPPDATA%\tauri\NSIS\makensis.exe & exit /b 1)
if not exist "%CD%\installer\DiskWarden.nsi" (echo [X] Не найден installer\DiskWarden.nsi & exit /b 1)

set "EXE=src-tauri\target\release\diskwarden.exe"
set "STAGE=%TEMP%\dw-release-stage"
set "WV2DLL=src-tauri\target\release\WebView2Loader.dll"
if exist "%STAGE%" rmdir /s /q "%STAGE%"
mkdir "%STAGE%"

rem SQLCipher, вшитый в rusqlite, и GUI-, и сервисная сборки собирают vendored
rem OpenSSL - нужен perl. Добавляем его в PATH на время обеих сборок.
set "SAVEDPATH=%PATH%"
set "PERLDIR="
if exist "C:\Users\Suzuc\tools\msys64\usr\bin\perl.exe" set "PERLDIR=C:\Users\Suzuc\tools\msys64\usr\bin"
if not defined PERLDIR if exist "C:\Users\Suzuc\tools\strawberry-perl\perl\bin\perl.exe" set "PERLDIR=C:\Users\Suzuc\tools\strawberry-perl\perl\bin"
if not defined PERLDIR if exist "C:\Program Files\Git\usr\bin\perl.exe" set "PERLDIR=C:\Program Files\Git\usr\bin"
if defined PERLDIR set "PATH=%PERLDIR%;%PATH%"

pushd src-tauri
rem интерфейс уже вшит в exe: rust-embed собирает out\ на этапе cargo build
call npx @tauri-apps/cli@2 build --no-bundle
if errorlevel 1 (
    popd
    set "PATH=%SAVEDPATH%"
    echo [X] Ошибка сборки Tauri
    goto fail
)
popd
if not exist "%EXE%" (set "PATH=%SAVEDPATH%" & echo [X] Не найден src-tauri\target\release\diskwarden.exe & exit /b 1)
copy /y "%EXE%" "%STAGE%\DiskWarden.exe" >nul
rem GUI-клиент statically imports WebView2Loader.dll - without bundling it, PATH search can find a 32-bit copy of third-party programs and the client fails to start with 0xc000007b
if not exist "%WV2DLL%" (set "PATH=%SAVEDPATH%" & echo [X] WebView2Loader.dll not found in src-tauri\target\release & exit /b 1)
copy /y "%WV2DLL%" "%STAGE%\WebView2Loader.dll" >nul
if errorlevel 1 (set "PATH=%SAVEDPATH%" & goto fail)

echo [3/5] Сервисная сборка без GUI
pushd src-tauri
cargo build --release --no-default-features --bin diskwarden
if errorlevel 1 (
    popd
    set "PATH=%SAVEDPATH%"
    echo [X] Ошибка сервисной сборки
    goto fail
)
popd
set "PATH=%SAVEDPATH%"
if not exist "%EXE%" goto fail
copy /y "%EXE%" "%STAGE%\DiskWardenService.exe" >nul
if errorlevel 1 goto fail

rem ---- [3/5] единый установщик NSIS ----------------------------------------
echo [3/5] Установщик NSIS
"%NSISEXE%" /V2 "/DDWVER=%VERSION%" "/DDW_OUT=%CD%\dst\DiskWarden-Setup-%VERSION%.exe" "/DDW_EXE=%STAGE%\DiskWarden.exe" "/DDW_SVC_EXE=%STAGE%\DiskWardenService.exe" "/DDW_ASSETS=%CD%\installer\assets" "/DDW_LICENSE=%CD%\LICENSE" "/DDW_README=%CD%\installer\README.txt" "/DDW_WV2DLL=%STAGE%\WebView2Loader.dll" "%CD%\installer\DiskWarden.nsi"
if errorlevel 1 goto fail
set "SETUP=dst\DiskWarden-Setup-%VERSION%.exe"
if not exist "%SETUP%" (echo [X] Не собрался установщик & goto fail)

rem ---- [4/5] портативная версия --------------------------------------------
echo [4/5] Портативная версия
set "PORTDIR=dst\DiskWarden-Portable-%VERSION%"
mkdir "%PORTDIR%"
copy /y "%STAGE%\DiskWarden.exe" "%PORTDIR%\DiskWarden.exe" >nul
if errorlevel 1 goto fail
copy /y "%STAGE%\DiskWardenService.exe" "%PORTDIR%\DiskWardenService.exe" >nul
if errorlevel 1 goto fail
copy /y "%CD%\installer\README.txt" "%PORTDIR%\README.txt" >nul
copy /y "%STAGE%\WebView2Loader.dll" "%PORTDIR%\WebView2Loader.dll" >nul
if errorlevel 1 goto fail
if exist "%STAGE%" rmdir /s /q "%STAGE%"

rem ---- [5/5] подпись -------------------------------------------------------
rem Линейная форма с goto: внутри скобочных блоков exit /b после call не выходил
rem из скрипта, и батник возвращал 0 при неудачной подписи.
if %SIGN%==0 goto nosign
echo [5/5] Подпись Authenticode
call :sign_file "%SETUP%"
if errorlevel 1 goto fail
call :sign_file "%PORTDIR%\DiskWarden.exe"
if errorlevel 1 goto fail
call :sign_file "%PORTDIR%\DiskWardenService.exe"
if errorlevel 1 goto fail
goto signed
:nosign
echo [5/5] Подпись пропущена - /nosign
:signed

rem ---- паки компонентов (по софту, build\packs\<id>) -> dst -----------------
rem Паки разделены: build\packs\ocr\ (OCR) и build\packs\rustyrar\ (RustyRAR),
rem каждый со своим PACK.json. Сборщик упаковывает их в отдельные zip.

del /q "dst\DiskWarden-Pack-*.zip" 2>nul
if exist "build\packs\ocr\PACK.json" %SystemRoot%\System32\tar.exe -a -c -f "dst\DiskWarden-Pack-OCR-%VERSION%.zip" -C "build\packs\ocr" .
if errorlevel 1 (echo [X] Не удалось упаковать пак OCR & exit /b 1)
if exist "build\packs\rustyrar\PACK.json" %SystemRoot%\System32\tar.exe -a -c -f "dst\DiskWarden-Pack-RustyRAR-%VERSION%.zip" -C "build\packs\rustyrar" .
if errorlevel 1 (echo [X] Не удалось упаковать пак RustyRAR & exit /b 1)

if exist "dst\DiskWarden-Pack-OCR-%VERSION%.zip" echo Пак OCR: dst\DiskWarden-Pack-OCR-%VERSION%.zip
if exist "dst\DiskWarden-Pack-RustyRAR-%VERSION%.zip" echo Пак RustyRAR: dst\DiskWarden-Pack-RustyRAR-%VERSION%.zip

echo.
echo === Готово: dst\ ===
dir /b dst
echo.
echo Версия: %VERSION%   Подпись: %SIGN%
echo Установщик:  %SETUP%
echo Портативная: %PORTDIR%\ (DiskWarden.exe + DiskWardenService.exe + WebView2Loader.dll + README.txt)
exit /b 0

:fail
echo.
echo [X] Сборка прервана.
call :cleanup_stage
exit /b 1

:cleanup_stage
if exist "%STAGE%" rmdir /s /q "%STAGE%"
exit /b 0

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
