@echo off
break off
rem ===========================================================================
rem  DiskWarden - сборка релиза с живым выводом в консоль.
rem  Без powershell, без конвейеров, без подтверждений.
rem  По окончании окно не закрывается (pause в конце).
rem ===========================================================================
setlocal EnableExtensions
cd /d "%~dp0"
title DiskWarden - сборка релиза

rem ---- версия из файла VERSION ---------------------------------------------
set "VERSION="
set /p "VERSION=" < "VERSION" 2>nul
if not defined VERSION echo [X] Не удалось прочитать VERSION
if not defined VERSION goto fail
echo.
echo ================================================================================
echo   DiskWarden %VERSION% - сборка релиза
echo   Этапы: 1-окружение  2-интерфейс  3-ядро  4-служба  5-dst  6-подпись
echo ================================================================================
echo [!] Если DiskWarden сейчас запущен - закройте его, иначе линковка упадёт.
echo.

echo [1/6] Проверка окружения...
where cargo >nul 2>&1 || (echo [X] cargo не найден - установите Rust & goto fail)
where node >nul 2>&1 || (echo [X] node не найден - установите Node.js & goto fail)
if not exist "node_modules" (
    echo     node_modules нет - выполняю npm install, это несколько минут...
    call npm install --no-audit --no-fund || (echo [X] npm install упал & goto fail)
)
echo     окружение ок.

echo.
echo [2/6] Интерфейс: tsc + i18n + Next.js export. Ждите - до трёх минут...
call npx tsc --noEmit
call node scripts\i18n-check.cjs
call npx next build --webpack || (echo [X] Ошибка сборки интерфейса & goto fail)
if not exist "out\index.html" (echo [X] out\index.html не создан & goto fail)
echo     интерфейс собран.

echo.
echo [3/6] Ядро Rust: cargo release + NSIS. Ждите - строки Compiling это прогресс,
echo       тишина перед Finished - это линковка, не закрывайте окно...
pushd src-tauri
call npx @tauri-apps/cli@2 build || (popd & echo [X] Ошибка сборки Tauri & goto fail)
popd
set "SETUP=src-tauri\target\release\bundle\nsis\DiskWarden_%VERSION%_x64-setup.exe"
set "EXE=src-tauri\target\release\diskwarden.exe"
if not exist "%SETUP%" (echo [X] Не найден установщик %SETUP% & goto fail)
if not exist "%EXE%" (echo [X] Не найден %EXE% & goto fail)
echo     ядро собрано.

echo.
echo [4/6] Служба: cargo без GUI + NSIS. Ждите - ещё одна пересборка cargo...
set "NSISEXE=%LOCALAPPDATA%\tauri\NSIS\makensis.exe"
if not exist "%NSISEXE%" (echo [X] makensis не найден: %NSISEXE% & goto fail)
if not exist "installer\DiskWardenService.nsi" (echo [X] Нет installer\DiskWardenService.nsi & goto fail)
rem GUI и служба собираются в один exe: сохраняем GUI-версию, вернём её в конце
set "GUIBAK=%TEMP%\dw-gui-exe-backup.exe"
set "HADGUI=0"
if exist "%EXE%" set "HADGUI=1"
if "%HADGUI%"=="1" copy /y "%EXE%" "%GUIBAK%" >nul
pushd src-tauri
cargo build --release --no-default-features --bin diskwarden
if errorlevel 1 (
    popd
    goto fail_svc
)
popd
if not exist "%EXE%" goto fail_svc
set "STAGE=%TEMP%\dw-service-stage"
if exist "%STAGE%" rmdir /s /q "%STAGE%"
mkdir "%STAGE%"
if errorlevel 1 goto fail_svc
copy /y "%EXE%" "%STAGE%\diskwarden.exe" >nul
if errorlevel 1 goto fail_svc
echo     упаковываю веб-интерфейс в установщик службы...
xcopy /e /i /y out "%STAGE%\ui-src" >nul
if not exist "%STAGE%\ui-src\index.html" goto fail_svc
call :sign_file "%STAGE%\diskwarden.exe"
if errorlevel 1 goto fail_svc
"%NSISEXE%" /V2 "/DDWVER=%VERSION%" "/DDW_OUT=%STAGE%\service-setup.exe" "/DDW_EXE=%STAGE%\diskwarden.exe" "/DDW_UI=%STAGE%\ui-src" "/DDW_ASSETS=%CD%\installer\assets" "%CD%\installer\DiskWardenService.nsi"
if errorlevel 1 goto fail_svc
if not exist "%STAGE%\service-setup.exe" goto fail_svc
call :sign_file "%STAGE%\service-setup.exe"
if errorlevel 1 goto fail_svc
set "SVCSETUP=dst\DiskWarden-Service-Setup-%VERSION%.exe"
copy /y "%STAGE%\service-setup.exe" "%SVCSETUP%" >nul
if errorlevel 1 goto fail_svc
rem возвращаем GUI exe на место
if "%HADGUI%"=="1" copy /y "%GUIBAK%" "%EXE%" >nul
if "%HADGUI%"=="0" if exist "%EXE%" del /q "%EXE%" >nul 2>&1
if exist "%GUIBAK%" del /q "%GUIBAK%" >nul 2>&1
if exist "%STAGE%" rmdir /s /q "%STAGE%"
echo     служба собрана.

echo.
echo [5/6] dst\: установщик + портативная. Копирование out\ и zip - ждите...
if not exist dst mkdir dst
del /q "dst\DiskWarden-Setup-%VERSION%.exe" 2>nul
del /q "dst\DiskWarden-Portable-%VERSION%.zip" 2>nul
if exist "dst\DiskWarden-Portable-%VERSION%" rmdir /s /q "dst\DiskWarden-Portable-%VERSION%"
copy /y "%SETUP%" "dst\DiskWarden-Setup-%VERSION%.exe" >nul
if errorlevel 1 goto fail
set "PORTDIR=dst\DiskWarden-Portable-%VERSION%"
mkdir "%PORTDIR%"
if errorlevel 1 goto fail
copy /y "%EXE%" "%PORTDIR%\DiskWarden.exe" >nul
if errorlevel 1 goto fail
xcopy /e /i /y out "%PORTDIR%\ui" >nul
if not exist "%PORTDIR%\ui\index.html" goto fail
%SystemRoot%\System32\tar.exe -a -c -f "dst\DiskWarden-Portable-%VERSION%.zip" -C dst "DiskWarden-Portable-%VERSION%"
if errorlevel 1 goto fail
echo     портативная готова.

echo.
echo [6/6] Подпись Authenticode - три файла, ждите...
call :sign_file "dst\DiskWarden-Setup-%VERSION%.exe"
if errorlevel 1 goto fail
call :sign_file "src-tauri\target\release\diskwarden.exe"
if errorlevel 1 goto fail
call :sign_file "%SVCSETUP%"
if errorlevel 1 goto fail
copy /y "%EXE%" "%PORTDIR%\DiskWarden.exe" >nul
%SystemRoot%\System32\tar.exe -a -c -f "dst\DiskWarden-Portable-%VERSION%.zip" -C dst "DiskWarden-Portable-%VERSION%"
if errorlevel 1 goto fail
rmdir /s /q "%PORTDIR%"

echo.
echo ================================================================================
echo   ГОТОВО. Артефакты в dst\:
echo ================================================================================
dir /b dst
echo.
pause
exit /b 0

:fail_svc
echo [X] Не собрался установщик службы
if "%HADGUI%"=="1" copy /y "%GUIBAK%" "%EXE%" >nul
if "%HADGUI%"=="0" if exist "%EXE%" del /q "%EXE%" >nul 2>&1
if exist "%GUIBAK%" del /q "%GUIBAK%" >nul 2>&1
if exist "%STAGE%" rmdir /s /q "%STAGE%"

:fail
echo.
echo [X] Сборка прервана с ошибкой.
pause
exit /b 1

rem ---------------------------------------------------------------------------
rem Подписать один файл. suzucaru.pfx + DW_PFX_PASSWORD, иначе хранилище CN=SuzucaRU.
rem ---------------------------------------------------------------------------
:sign_file
set "SIGNTOOL="
for /f "delims=" %%P in ('dir /b /ad "C:\Program Files (x86)\Windows Kits\10\bin\" 2^>nul') do (
    if not defined SIGNTOOL if exist "C:\Program Files (x86)\Windows Kits\10\bin\%%P\x64\signtool.exe" set "SIGNTOOL=C:\Program Files (x86)\Windows Kits\10\bin\%%P\x64\signtool.exe"
)
if not defined SIGNTOOL (
    echo [X] signtool не найден - установите Windows SDK: %~1
    exit /b 1
)
if defined DW_PFX_PASSWORD (
    if exist "suzucaru.pfx" (
        "%SIGNTOOL%" sign /fd SHA256 /f suzucaru.pfx /p !DW_PFX_PASSWORD! /tr http://timestamp.digicert.com /td SHA256 "%~1"
        goto sign_check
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
