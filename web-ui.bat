@echo off
rem DiskWarden: quick start of the dev web UI (debug build, no admin, port 5177)
cd /d "%~dp0src-tauri"
set DW_NO_ADMIN=1
set DW_PORT=5177
set DW_HEADLESS=1
target\debug\diskwarden.exe --headless
