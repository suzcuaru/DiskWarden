@echo off
rem ═════════════════════════════════════════════════════════════
rem  DiskWarden - сборка релиза в папку dst\
rem    1) фронтенд (Next.js static export)
rem    2) Rust-ядро (Tauri, ограничение 50%% ресурсов: jobs=8 из .cargo\config.toml)
rem    3) установщик NSIS + портативная версия (версия в имени файлов)
rem    4) подпись кода (сертификат издателя SuzucaRU, если установлен)
rem ═════════════════════════════════════════════════════════════
setlocal EnableDelayedExpansion
cd /d "%~dp0"
set VERSION=2.6.0
set PUBLISHER=SuzucaRU
set DST=dst
set EXE=src-tauri\target\release\diskwarden.exe
echo ═══ [1/5] Сборка фронтенда (Next.js export) ═══
call npx next build --webpack
if errorlevel 1 (echo ОШИБКА сборки фронтенда & exit /b 1)
echo ═══ [2/5] Сборка Rust-ядра и установщика (Tauri) ═══
pushd src-tauri
call npx @tauri-apps/cli@2 build
if errorlevel 1 (popd & echo ОШИБКА сборки Tauri & exit /b 1)
popd
echo ═══ [3/5] Подготовка папки dst ═══
if not exist %DST% mkdir %DST%
del /q "%DST%\*" 2>nul
rem установщик (имя уже содержит версию)
copy /y "src-tauri\target\release\bundle\nsis\DiskWarden_%VERSION%_x64-setup.exe" "%DST%\DiskWarden-Setup-%VERSION%.exe" >nul
echo ═══ [4/5] Подпись кода (SuzucaRU) ═══
call :sign

rem портативная версия: exe + ui\
set PORTDIR=%DST%\DiskWarden-Portable-%VERSION%
if exist "%PORTDIR%" rmdir /s /q "%PORTDIR%"
mkdir "%PORTDIR%"
copy /y %EXE% "%PORTDIR%\DiskWarden.exe" >nul
xcopy /e /i /y out "%PORTDIR%\ui" >nul
powershell -NoProfile -Command "Compress-Archive -Path '%PORTDIR%' -DestinationPath '%DST%\DiskWarden-Portable-%VERSION%.zip' -Force"
rmdir /s /q "%PORTDIR%"
echo ═══ [5/5] Готово ═══
dir /b %DST%
echo.
echo Издатель: %PUBLISHER%, версия: %VERSION%
echo Для полного доверия антивирусов рекомендуется сертификат подписи кода
echo (OV/EV в CA вроде Sectigo/DigiCert); self-signed сертификат снимает часть предупреждений.
endlocal
:sign
set SIGNTOOL=
for %%P in (
  "%ProgramFiles(x86)%\Windows Kits\10\bin\10.0.22621.0\x64\signtool.exe"
  "%ProgramFiles(x86)%\Windows Kits\10\bin\10.0.22000.0\x64\signtool.exe"
  "%ProgramFiles(x86)%\Windows Kits\10\bin\x64\signtool.exe"
  "%ProgramFiles(x86)%\Windows Kits\10\App Certification Kit\signtool.exe"
) do if exist %%P set SIGNTOOL=%%~P
if defined SIGNTOOL goto sign_have
echo [!] signtool не найден ^(Windows SDK^) - файлы не подписаны.
echo     Антивирусы могут недоверчиво отнестись к неподписанным exe.
goto :eof
:sign_have
if not exist suzucaru.pfx goto sign_byname
"%SIGNTOOL%" sign /fd SHA256 /f suzucaru.pfx /p DiskWarden2026 /tr http://timestamp.digicert.com /td SHA256 "%DST%\DiskWarden-Setup-%VERSION%.exe"
if errorlevel 1 echo [!] Подпись установщика не выполнена.
"%SIGNTOOL%" sign /fd SHA256 /f suzucaru.pfx /p DiskWarden2026 /tr http://timestamp.digicert.com /td SHA256 "%EXE%"
if errorlevel 1 echo [!] Подпись exe не выполнена.
echo [+] Файлы подписаны сертификатом SuzucaRU.
goto :eof
:sign_byname
"%SIGNTOOL%" sign /fd SHA256 /n "CN=SuzucaRU" /tr http://timestamp.digicert.com /td SHA256 "%DST%\DiskWarden-Setup-%VERSION%.exe"
if errorlevel 1 echo [!] Подпись не выполнена. Создайте suzucaru.pfx.
if errorlevel 1 goto :eof
echo [+] Файлы подписаны.
goto :eof
