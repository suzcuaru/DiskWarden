@echo off
rem ===========================================================================
rem  DiskWarden - резервная копия ИСХОДНОГО КОДА в backup\
rem
rem  В архив попадает только исходный код и конфигурация:
rem    src\  src-tauri\ (без target\)  dw-monitor\  docs\  scripts\
rem    package.json  package-lock.json  tsconfig.json  next.config.ts
rem    eslint.config.mjs  postcss.config.mjs  components.json  .gitignore
rem    build-release.bat  backup-source.bat  AGENTS.md  README.md  LICENSE
rem    public\  *.svg  icon_*.png  src-tauri\icons\
rem
rem  НЕ попадают: node_modules, target, out, .next, dst, backup, логи,
rem  suzucaru.pfx и другие секреты, временные файлы.
rem
rem  Аргументы:
rem     backup-source.bat            - архив backup\DiskWarden-src-<версия>-<дата>-<время>.zip
rem     backup-source.bat /git       - дополнительно git-архив HEAD (без незакоммиченных правок)
rem     backup-source.bat /keep N    - хранить только N последних архивов (по умолчанию 30)
rem  Имя архиса содержит версию из src-tauri\tauri.conf.json и отметку времени,
rem  так что копии не затирают друг друга.
rem ===========================================================================
setlocal EnableExtensions EnableDelayedExpansion
cd /d "%~dp0"

set DOGIT=0
set KEEP=30
:args
if "%~1"=="" goto args_done
if /i "%~1"=="/git"  (set DOGIT=1 & shift & goto args)
if /i "%~1"=="/keep" (set KEEP=%~2 & shift & shift & goto args)
if /i "%~1"=="/?"    goto usage
echo [!] Неизвестный аргумент: %~1
:usage
echo Использование: backup-source.bat [/git] [/keep N]
exit /b 1
:args_done

rem ---- версия и отметка времени --------------------------------------------
set VERSION=unknown
for /f "usebackq tokens=* delims=" %%A in (`powershell -NoProfile -Command "try { (Get-Content -Raw 'src-tauri\tauri.conf.json' | ConvertFrom-Json).version } catch { 'unknown' }"`) do set VERSION=%%A
for /f "tokens=1-6 delims=.:, " %%A in ('powershell -NoProfile -Command "Get-Date -Format 'yyyy-MM-dd HH mm ss'"') do set STAMP=%%A-%%B%%C-%%D%%E%%F
set NAME=DiskWarden-src-%VERSION%-%STAMP%
if not exist backup mkdir backup
set OUT=%CD%\backup\%NAME%.zip

echo.
echo === Резервная копия исходного кода DiskWarden %VERSION% ===
echo.

rem ---- подготовка списка файлов --------------------------------------------
echo [1/3] Сбор списка файлов
set "STAGE=%TEMP%\dw-backup-%RANDOM%"
if exist "%STAGE%" rmdir /s /q "%STAGE%"
mkdir "%STAGE%\src" 2>nul

rem каталоги исходников - целиком, но с исключениями через robocopy /XD
for %%D in (src src-tauri dw-monitor docs scripts public) do (
    if exist "%%D" (
        robocopy "%%D" "%STAGE%\%%D" /E /XD node_modules target .next out dist build .git /XF *.log *.pfx *.p12 *.exe *.dll >nul
    )
)
rem отдельные файлы в корне
for %%F in (
    package.json package-lock.json tsconfig.json next.config.ts eslint.config.mjs postcss.config.mjs
    components.json .gitignore build-release.bat backup-source.bat AGENTS.md README.md LICENSE
    icon.svg lucide-hd.svg run-wmi-test.cmd smart-test-admin.cmd
) do (
    if exist "%%F" copy /y "%%F" "%STAGE%\" >nul
)
rem иконки приложения - отдельные файлы, не каталог
copy /y icon_*.png "%STAGE%\" >nul 2>&1

rem ---- что не должно попасть в архив ---------------------------------------
rem страховка: secrets вычищаем даже если robocopy их пропустил
del /q "%STAGE%\suzucaru.pfx" 2>nul
for /r "%STAGE%" %%F in (*.pfx *.p12) do del /q "%%F" 2>nul

rem ---- [2/3] архив ----------------------------------------------------------
echo [2/3] Упаковка %OUT%
powershell -NoProfile -Command "Compress-Archive -Path '%STAGE%\*' -DestinationPath '%OUT%' -CompressionLevel Optimal -Force" || (
    echo [X] Не удалось создать архив
    rmdir /s /q "%STAGE%"
    exit /b 1
)
rmdir /s /q "%STAGE%"

rem ---- [3/3] git-архив и ротация -------------------------------------------
echo [3/3] Ротация
if %DOGIT%==1 (
    if exist .git (
        git archive --format=zip -o "backup\%NAME%-git.zip" HEAD && echo     git HEAD: backup\%NAME%-git.zip
    ) else (
        echo [!] .git не найден - git-архив пропущен
    )
)
rem храним только KEEP последних zip с исходниками (git-архивы не трогаем)
set /a LEFT=%KEEP%
for /f "delims=" %%Z in ('dir /b /o-d /a-d backup\DiskWarden-src-*.zip 2^>nul') do (
    rem git-архивы не трогаем; findstr в теле цикла - cmd ломал ключи внутри for /f
    set "ISGIT="
    echo %%Z | findstr /i /c:"-git.zip" >nul && set "ISGIT=1"
    if not defined ISGIT (
        if !LEFT! LEQ 0 (
            del /q "backup\\%%Z"
            echo     удалён старый: backup\\%%Z
        )
        set /a LEFT-=1
    )
)
    set /a LEFT-=1
)

rem ---- итог ----------------------------------------------------------------
for %%A in ("%OUT%") do set SIZE=%%~zA
set /a SIZEKB=%SIZE%/1024
echo.
echo === Готово ===
echo Архив: backup\%NAME%.zip  %SIZEKB% КБ
dir /b backup
exit /b 0
