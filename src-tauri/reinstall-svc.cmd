@echo off
sc stop DiskWardenService >nul 2>&1
sc delete DiskWardenService >nul 2>&1
timeout /t 2 /nobreak >nul
"C:\Users\Suzuc\Downloads\disk-manager (2)\src-tauri\target\debug\dw-service.exe" --install > "C:\Users\Suzuc\Downloads\disk-manager (2)\svc-install.log" 2>&1
