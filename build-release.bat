@echo off
break off
rem ===========================================================================
rem  DiskWarden - сборка релиза в dst\
rem
rem  1) типы + i18n + Next.js static export (out\)
rem  2) Rust-ядро (Tauri, release) + установщик NSIS
rem  3) установка + портативная версия (exe + ui\) в dst\
rem  4) подпись Authenticode сертификатом CN=SuzucaRU из хранилища пользователя
rem
rem  Версия берётся из файла VERSION в корне репозитория - в одном месте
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

rem ---- чистка dst: в релизе только артефакты текущей версии ---------------
rem удаляем ВСЁ старое до шага службы: service-setup копируется в dst на 3/5
if exist dst rmdir /s /q dst
if exist dst rmdir /s /q dst
if not exist dst mkdir dst

rem ---- [3/5] Rust-ядро -----------------------------------------------------
echo [3/5] Ядро: Rust release + установщик NSIS
if %CLEAN%==1 (
    echo     чистая пересборка: удаляю src-tauri\target\release
    if exist "src-tauri\target\release" rmdir /s /q "src-tauri\target\release"
)
rem запущенный экземпляр блокирует exe - сообщаем, но не убиваем чужой процесс
tasklist /fi "imagename eq DiskWarden.exe" >"%TEMP%\dw-tasklist.txt" 2>nul
%SystemRoot%\System32\find.exe /i "DiskWarden.exe" "%TEMP%\dw-tasklist.txt" >nul 2>&1
if not errorlevel 1 echo [!] DiskWarden.exe запущен - закройте его, иначе линковка упадёт
del /q "%TEMP%\dw-tasklist.txt" 2>nul
pushd src-tauri
call npx @tauri-apps/cli@2 build || (popd & echo [X] Ошибка сборки Tauri & exit /b 1)
popd

set SETUP=src-tauri\target\release\bundle\nsis\DiskWarden_%VERSION%_x64-setup.exe
set EXE=src-tauri\target\release\diskwarden.exe
if not exist "%SETUP%" (echo [X] Не найден установщик %SETUP% & exit /b 1)
if not exist "%EXE%"    (echo [X] Не найден src-tauri\target\release\diskwarden.exe & exit /b 1)
rem ---- [3/5] служба: отдельный установщик (без GUI) ---------------------
rem Без powershell: cargo + копирование + makensis + signtool из чистого cmd.
echo [3/5] Служба: cargo --no-default-features + NSIS
if exist "dst\DiskWarden-Service-Setup-%VERSION%.exe" del /q "dst\DiskWarden-Service-Setup-%VERSION%.exe" 2>nul
set "NSISEXE=%LOCALAPPDATA%\tauri\NSIS\makensis.exe"
if not exist "%NSISEXE%" (echo [X] makensis не найден: %LOCALAPPDATA%\tauri\NSIS\makensis.exe & exit /b 1)
if not exist "%CD%\installer\DiskWardenService.nsi" (echo [X] Не найден installer\DiskWardenService.nsi & exit /b 1)
rem GUI и служба собираются в один exe: сохраняем GUI-версию, вернём её в конце шага
set "GUIBAK=%TEMP%\dw-gui-exe-backup.exe"
set HADGUI=0
if exist "%EXE%" set HADGUI=1
if "%HADGUI%"=="1" copy /y "%EXE%" "%GUIBAK%" >nul
if "%HADGUI%"=="1" if not exist "%GUIBAK%" (echo [X] Не удалось сохранить GUI exe перед сборкой службы & exit /b 1)
set "STAGE=%TEMP%\dw-service-stage"
pushd src-tauri
cargo build --release --no-default-features --bin diskwarden
if errorlevel 1 (
    popd
    goto svc_restore_fail
)
popd
if not exist "%EXE%" goto svc_restore_fail
if exist "%STAGE%" rmdir /s /q "%STAGE%"
mkdir "%STAGE%"
if errorlevel 1 goto svc_restore_fail
copy /y "%EXE%" "%STAGE%\diskwarden.exe" >nul
if errorlevel 1 goto svc_restore_fail
xcopy /e /i /y out "%STAGE%\ui-src" >nul
if not exist "%STAGE%\ui-src\index.html" goto svc_restore_fail
if %SIGN%==1 call :sign_file "%STAGE%\diskwarden.exe"
if %SIGN%==1 if errorlevel 1 goto svc_restore_fail
"%NSISEXE%" /V2 "/DDWVER=%VERSION%" "/DDW_OUT=%STAGE%\service-setup.exe" "/DDW_EXE=%STAGE%\diskwarden.exe" "/DDW_UI=%STAGE%\ui-src" "/DDW_ASSETS=%CD%\installer\assets" "%CD%\installer\DiskWardenService.nsi"
if errorlevel 1 goto svc_restore_fail
if not exist "%STAGE%\service-setup.exe" goto svc_restore_fail
if %SIGN%==1 call :sign_file "%STAGE%\service-setup.exe"
if %SIGN%==1 if errorlevel 1 goto svc_restore_fail
copy /y "%STAGE%\service-setup.exe" "dst\DiskWarden-Service-Setup-%VERSION%.exe" >nul
if errorlevel 1 goto svc_restore_fail
rem возвращаем GUI exe: портативная версия собирается из него на шаге 4/5
if "%HADGUI%"=="1" copy /y "%GUIBAK%" "%EXE%" >nul
if "%HADGUI%"=="0" if exist "%EXE%" del /q "%EXE%" >nul 2>&1
if exist "%GUIBAK%" del /q "%GUIBAK%" >nul 2>&1
if exist "%STAGE%" rmdir /s /q "%STAGE%"
set SVC_SETUP=dst\DiskWarden-Service-Setup-%VERSION%.exe
if not exist "%SVC_SETUP%" (echo [X] Не найден установщик службы %SVC_SETUP% & exit /b 1)
goto svc_done
:svc_restore_fail
echo [X] Не собрался установщик службы
if "%HADGUI%"=="1" copy /y "%GUIBAK%" "%EXE%" >nul
if "%HADGUI%"=="0" if exist "%EXE%" del /q "%EXE%" >nul 2>&1
if exist "%GUIBAK%" del /q "%GUIBAK%" >nul 2>&1
if exist "%STAGE%" rmdir /s /q "%STAGE%"
exit /b 1
:svc_done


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
rem портативную версию оставляем папкой (zip не нужен по требованию)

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
rem портативную версию оставляем папкой (zip не нужен по требованию)
if errorlevel 1 goto fail
goto signed
:nosign
echo [5/5] Подпись пропущена - /nosign
:signed
rem папку портативной версии оставляем в dst: 3 exe (Setup, Service, Portable)

rem ---- пак компонентов (OCR-модель + rustyrar.exe) -> dst ------------------
rem Если в build\pack\ лежат файлы пака (модель, llama-server, PACK.json,
rem rustyrar.exe), сборщик упаковывает их в DiskWarden-Pack-<версия>.zip.
rem Сами файлы пака в git не хранятся - только README с инструкцией.
del /q "dst\DiskWarden-Pack-%VERSION%.zip" 2>nul
if exist "build\pack\PACK.json" %SystemRoot%\System32\tar.exe -a -c -f "dst\DiskWarden-Pack-%VERSION%.zip" -C "build\pack" .
if errorlevel 1 (echo [X] Не удалось упаковать пак компонентов & exit /b 1)
if exist "dst\DiskWarden-Pack-%VERSION%.zip" echo Пак компонентов: dst\DiskWarden-Pack-%VERSION%.zip

rem ---- итог ----------------------------------------------------------------
echo.
echo === Готово ===
dir /b dst
echo.
echo Версия: %VERSION%   Подпись: %SIGN%
echo Установщик:  dst\DiskWarden-Setup-%VERSION%.exe
echo Портативная: dst\DiskWarden-Portable-%VERSION%\ (папка)
echo Служба:     dst\DiskWarden-Service-Setup-%VERSION%.exe
exit /b 0
:fail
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
