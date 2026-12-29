@echo off
break off
rem ===========================================================================
rem  DiskWarden - сборка релиза с живым выводом в консоль.
rem  Делегирует в build-release.bat (единый установщик + портативная версия),
rem  по окончании окно не закрывается (pause в конце).
rem ===========================================================================
setlocal EnableExtensions
cd /d "%~dp0"
title DiskWarden - сборка релиза
echo [!] Если DiskWarden сейчас запущен - закройте его, иначе линковка упадёт.
call "%~dp0build-release.bat" %*
set "RC=%ERRORLEVEL%"
echo.
if not "%RC%"=="0" echo [X] Сборка завершилась с ошибкой (код %RC%).
if "%RC%"=="0" echo === ГОТОВО. Артефакты в dst\ ===
pause
exit /b %RC%
