; ─────────────────────────────────────────────────────────────────────────────
; Общие макросы установщика DiskWarden (DiskWarden.nsi).
; Файл в UTF-8 С BOM: так makensis определяет кодировку на любой версии NSIS 3.
;
; Определяются при сборке (build-release.bat):
;   DWVER     — версия из файла VERSION (например 2.8.4)
;   DW_OUT    — путь результата (dst\DiskWarden-...-Setup-<v>.exe)
;   DW_EXE    — путь к собранному exe программы
;   DW_ASSETS — папка ресурсов установщика (installer\assets)
;   DW_LICENSE— путь к LICENSE из репозитория
;   DW_README — путь к README-<редакция>.txt (кладётся рядом с exe)
; ─────────────────────────────────────────────────────────────────────────────

!ifndef DW_ASSETS
  !define DW_ASSETS "assets"
!endif
!ifndef DW_LICENSE
  !define DW_LICENSE "..\LICENSE"
!endif

; ─────────────────────────── Visual C++ Runtime ───────────────────────────
; ucrtbase.dll нужен exe на Windows 8/8.1 и Server 2012/2012 R2 (и вообще всем:
; проверка дешёвая). При отсутствии ставим официальный пакет VS 2022
; (vs/17 — последний, поддерживающий Windows 8/2012).
; Параметр — имя exe в $INSTDIR, по разрядности которого выбираем пакет.
!macro DW_ENSURE_VC_RUNTIME EXENAME
  System::Call 'kernel32::GetBinaryTypeW(w "$INSTDIR\${EXENAME}", *i .R1) i .R2'
  StrCpy $R3 ""
  ${If} $R1 == 6
    ; SCS_64BIT_BINARY. Установщик 32-битный: настоящий System32 виден как Sysnative.
    ${If} ${RunningX64}
      ${IfNot} ${FileExists} "$WINDIR\Sysnative\ucrtbase.dll"
        StrCpy $R3 "x64"
      ${EndIf}
    ${Else}
      ${IfNot} ${FileExists} "$WINDIR\System32\ucrtbase.dll"
        StrCpy $R3 "x64"
      ${EndIf}
    ${EndIf}
  ${Else}
    ${If} ${RunningX64}
      ${IfNot} ${FileExists} "$WINDIR\SysWOW64\ucrtbase.dll"
        StrCpy $R3 "x86"
      ${EndIf}
    ${Else}
      ${IfNot} ${FileExists} "$WINDIR\System32\ucrtbase.dll"
        StrCpy $R3 "x86"
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ${If} $R3 != ""
    DetailPrint "Visual C++ Runtime ($R3): устанавливаем"
    Delete "$TEMP\dw-vc_redist.exe"
    NSISdl::download "https://aka.ms/vs/17/release/vc_redist.$R3.exe" "$TEMP\dw-vc_redist.exe"
    Pop $R4
    ${If} $R4 == "success"
      ExecWait '"$TEMP\dw-vc_redist.exe" /install /quiet /norestart' $R5
      ${If} $R5 == 0
      ${OrIf} $R5 == 1638
      ${OrIf} $R5 == 3010
        StrCpy $R4 "success"
      ${Else}
        StrCpy $R4 "код $R5"
      ${EndIf}
      Delete "$TEMP\dw-vc_redist.exe"
    ${EndIf}
    ${If} $R4 != "success"
      DetailPrint "Visual C++ Runtime: не установлен ($R4)"
      ${IfNot} ${Silent}
        MessageBox MB_ICONEXCLAMATION|MB_OK "Не удалось автоматически установить Visual C++ Runtime — без него DiskWarden не запустится.$\r$\n$\r$\nСкачайте и установите вручную:$\r$\nhttps://aka.ms/vs/17/release/vc_redist.$R3.exe$\r$\n$\r$\nCould not install the Visual C++ Runtime automatically. Download and install it manually:$\r$\nhttps://aka.ms/vs/17/release/vc_redist.$R3.exe"
      ${EndIf}
    ${Else}
      DetailPrint "Visual C++ Runtime: готово"
    ${EndIf}
  ${EndIf}
!macroend

; ─────────────────── остановка работающей программы и службы ───────────────────
; Служба всегда называется DiskWardenService (ставят оба установщика), но exe
; может лежать в чужой папке (другая редакция/старый установщик службы).
; Останавливаем по путям из реестра, затем запасной sc stop.
!macro DW_STOP_OLD_SERVICE
  ReadRegStr $R9 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "InstallLocation"
  ${If} $R9 != ""
  ${AndIf} ${FileExists} "$R9\DiskWarden.exe"
    ExecWait '"$R9\DiskWarden.exe" --uninstall-service' $R6
  ${EndIf}
  ReadRegStr $R9 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenServer" "InstallLocation"
  ${If} $R9 != ""
  ${AndIf} ${FileExists} "$R9\DiskWardenServer.exe"
    ExecWait '"$R9\DiskWardenServer.exe" --uninstall-service' $R6
  ${EndIf}
  ; старый установщик DiskWardenService (до 2.8.4) хранил путь здесь
  ReadRegStr $R9 HKLM "Software\DiskWardenService" "InstallDir"
  ${If} $R9 != ""
  ${AndIf} ${FileExists} "$R9\diskwarden.exe"
    ExecWait '"$R9\diskwarden.exe" --uninstall-service' $R6
  ${EndIf}
  ; служба могла быть поставлена с пути, которого в реестре уже нет
  nsExec::Exec 'sc.exe stop DiskWardenService'
  Pop $0
  Sleep 1500
!macroend

; ───────────────────────── WebView2 (только для окна) ─────────────────────────
; Свои проверки/установка: Tauri-бутстраппер больше не используется.
; Вызывать только для профиля с окном (DesktopFull): серверу и веб-режиму
; WebView2 не нужен. Строка $(WvFail) определяется в DiskWarden.nsi.
!macro DW_ENSURE_WEBVIEW2
  ReadRegStr $R1 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ReadRegStr $R2 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${If} $R1 == ""
  ${AndIf} $R2 == ""
    DetailPrint "WebView2 не найден — установка (Evergreen Bootstrapper)"
    NSISdl::download /TIMEOUT=60000 "https://go.microsoft.com/fwlink/?linkid=2124701" "$TEMP\dw-webview2.exe"
    Pop $R3
    ${If} $R3 == "success"
      ExecWait '"$TEMP\dw-webview2.exe" /silent /install' $R4
      ${If} $R4 != 0
      ${AndIf} $R4 != 3010
        DetailPrint "WebView2: код установки $R4"
        ${IfNot} ${Silent}
          MessageBox MB_ICONEXCLAMATION "$(WvFail)"
        ${EndIf}
      ${EndIf}
      Delete "$TEMP\dw-webview2.exe"
    ${Else}
      DetailPrint "WebView2: не скачать ($R3)"
      ${IfNot} ${Silent}
        MessageBox MB_ICONEXCLAMATION "$(WvFail)"
      ${EndIf}
    ${EndIf}
  ${Else}
    DetailPrint "WebView2 присутствует ($R1$R2)"
  ${EndIf}
!macroend
