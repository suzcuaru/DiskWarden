; DiskWarden Service — отдельный установщик сборки службы (без GUI/Tauri).
; Собирается из корня репозитория: scripts\build-service-installer.ps1
; Требования: Windows 8 / Windows Server 2012 (x64) или новее.
; Ставит diskwarden.exe (сборка --no-default-features) + ui\, службу
; DiskWardenService, применяет настройки службы и запускает её.

Unicode true
Name "DiskWarden Service ${DWVER}"
OutFile "${DW_OUT}"
InstallDir "$PROGRAMFILES64\DiskWardenService"
InstallDirRegKey HKLM "Software\DiskWardenService" "InstallDir"
RequestExecutionLevel admin
ShowInstDetails show
ShowUninstDetails show

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"

!define MUI_ABORTWARNING
; ── Брендинг под приложение: тёмный фон, изумрудный акцент, свои шапки ──
; ресурсы лежат в installer\assets; при сборке из другого CWD задаётся /DDW_ASSETS
!ifndef DW_ASSETS
  !define DW_ASSETS "assets"
!endif
!define MUI_ICON "${DW_ASSETS}\icon.ico"
!define MUI_UNICON "${DW_ASSETS}\icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${DW_ASSETS}\welcome.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "${DW_ASSETS}\header.bmp"
!define MUI_HEADERIMAGE_RIGHT
!define MUI_BGCOLOR "08080A"
!define MUI_TEXTCOLOR "EDEDF0"
!define MUI_HEADERTEXTCOLOR "EDEDF0"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
Page custom ServiceSettingsPage ServiceSettingsLeave
Page custom ServiceApiPage ServiceApiLeave
Page custom ServiceJsonPage ServiceJsonLeave
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"

; Visual C++ Runtime (ucrtbase.dll): нужен exe на Windows 8/8.1 и Server 2012/2012 R2.
; Проверяем для разрядности установленного exe и при отсутствии ставим официальный
; пакет VS 2022 (vs/17 — последний, поддерживающий Windows 8/2012).
!macro DW_ENSURE_VC_RUNTIME
  System::Call 'kernel32::GetBinaryTypeW(w "$INSTDIR\diskwarden.exe", *i .R1) i .R2'
  StrCpy $R3 ""
  ${If} $R1 == 6
    ; SCS_64BIT_BINARY; установщик 32-битный, настоящий System32 виден как Sysnative.
    ${IfNot} ${FileExists} "$WINDIR\Sysnative\ucrtbase.dll"
      StrCpy $R3 "x64"
    ${EndIf}
  ${Else}
    ${IfNot} ${FileExists} "$WINDIR\System32\ucrtbase.dll"
      StrCpy $R3 "x86"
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
        MessageBox MB_ICONEXCLAMATION|MB_OK "Не удалось автоматически установить Visual C++ Runtime — без него служба не запустится.$\r$\n$\r$\nСкачайте и установите вручную:$\r$\nhttps://aka.ms/vs/17/release/vc_redist.$R3.exe$\r$\n$\r$\nCould not install the Visual C++ Runtime automatically. Download and install it manually:$\r$\nhttps://aka.ms/vs/17/release/vc_redist.$R3.exe"
      ${EndIf}
    ${Else}
      DetailPrint "Visual C++ Runtime: готово"
    ${EndIf}
  ${EndIf}
!macroend

Var DwmServer
Var WebPassword
Var LanAccess
Var ApiEnabled
Var WebEnabled
Var WebPort
Var LocalApiEnabled
Var McpEnabled
Var Whitelist
Var JsonConfig
Var hLan
Var hApi
Var hPwd
Var hDwm
Var hWeb
Var hPort
Var hLocalApi
Var hMcp
Var hWl
Var hJson

Function .onInit
  ; ── разрядность: служба собирается только x64 ──
  ${IfNot} ${RunningX64}
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP|MB_OK "DiskWarden Service требует 64-разрядную Windows (x64).$\r$\nDiskWarden Service requires 64-bit Windows (x64)."
    ${EndIf}
    SetErrorLevel 2
    Quit
  ${EndIf}
  ; ── проверка ОС: Windows 8 / Windows Server 2012 и новее ──
  ; Rust std (WaitOnAddress, ProcessPrng) не грузится на Windows 7 / Server 2008 R2.
  ${IfNot} ${AtLeastWin8}
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP|MB_OK "DiskWarden Service требует Windows 8 / Windows Server 2012 или новее.$\r$\nWindows 7 / Server 2008 R2 не поддерживаются: исполняемый файл не запустится на этой системе.$\r$\n$\r$\nDiskWarden Service requires Windows 8 / Windows Server 2012 or later. Windows 7 / Server 2008 R2 are not supported."
    ${EndIf}
    SetErrorLevel 2
    Quit
  ${EndIf}
  ; ── установленная версия: предложить обновить (тихая установка идёт без вопроса) ──
  ReadRegStr $2 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "DisplayVersion"
  ${If} $2 != ""
    ${IfNot} ${Silent}
      MessageBox MB_YESNO|MB_ICONQUESTION "Обнаружена установленная версия службы DiskWarden: $2.$\r$\nОбновить до версии ${DWVER}?" IDYES +2
      SetErrorLevel 1
      Quit
    ${EndIf}
  ${EndIf}
  StrCpy $LanAccess "0"
  StrCpy $ApiEnabled "0"
  StrCpy $DwmServer ""
  StrCpy $WebPassword ""
  StrCpy $WebEnabled "1"
  StrCpy $WebPort "8477"
  StrCpy $LocalApiEnabled "1"
  StrCpy $McpEnabled "0"
  StrCpy $Whitelist ""
  StrCpy $JsonConfig ""
FunctionEnd

; ── Страница 1: веб-интерфейс (вкл/выкл = режим «только DWM», порт, LAN, локальный API, пароль) ──
Function ServiceSettingsPage
  !insertmacro MUI_HEADER_TEXT "Веб-интерфейс" "Порт, доступ и пароль (или задайте всё JSON-файлом на третьей странице)"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 18u "Веб-интерфейс открывается в браузере. Снимите галочку для режима «только DWM» — служба будет отвечать исключительно приватному API DWM."
  Pop $0
  ${NSD_CreateCheckbox} 0 24u 100% 12u "Включить веб-интерфейс"
  Pop $hWeb
  ${If} $WebEnabled == "1"
    ${NSD_Check} $hWeb
  ${EndIf}
  ${NSD_CreateLabel} 0 42u 100% 10u "Порт веб-сервера (по умолчанию 8477)"
  Pop $0
  ${NSD_CreateText} 0 54u 120u 14u "$WebPort"
  Pop $hPort
  ${NSD_CreateCheckbox} 0 76u 100% 12u "Доступ к веб-интерфейсу из локальной сети"
  Pop $hLan
  ${If} $LanAccess == "1"
    ${NSD_Check} $hLan
  ${EndIf}
  ${NSD_CreateCheckbox} 0 94u 100% 12u "Локальный API — доступ с этого компьютера (localhost) без пароля"
  Pop $hLocalApi
  ${If} $LocalApiEnabled == "1"
    ${NSD_Check} $hLocalApi
  ${EndIf}
  ${NSD_CreateLabel} 0 112u 100% 10u "Пароль веб-интерфейса (пусто — без пароля)"
  Pop $0
  ${NSD_CreateText} 0 124u 100% 14u "$WebPassword"
  Pop $hPwd
  nsDialogs::Show
FunctionEnd

Function ServiceSettingsLeave
  ${NSD_GetState} $hWeb $0
  StrCpy $WebEnabled $0
  ${NSD_GetText} $hPort $WebPort
  ${NSD_GetState} $hLan $0
  StrCpy $LanAccess $0
  ${NSD_GetState} $hLocalApi $0
  StrCpy $LocalApiEnabled $0
  ${NSD_GetText} $hPwd $WebPassword
FunctionEnd

; ── Страница 2: приватный API для DWM, MCP и белый список адресов ──
Function ServiceApiPage
  !insertmacro MUI_HEADER_TEXT "API и интеграции" "Приватный API для DWM, MCP-сервер и белый список адресов"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 16u "Приватный API принимает только подписанные мониторы DWM. MCP-сервер — локальный JSON-RPC на 127.0.0.1."
  Pop $0
  ${NSD_CreateCheckbox} 0 22u 100% 12u "Включить API для DWM"
  Pop $hApi
  ${If} $ApiEnabled == "1"
    ${NSD_Check} $hApi
  ${EndIf}
  ${NSD_CreateLabel} 0 40u 100% 10u "Сервер DWM (IP или host:port; пусто — не подключаться)"
  Pop $0
  ${NSD_CreateText} 0 52u 100% 14u "$DwmServer"
  Pop $hDwm
  ${NSD_CreateCheckbox} 0 74u 100% 12u "Включить MCP-сервер"
  Pop $hMcp
  ${If} $McpEnabled == "1"
    ${NSD_Check} $hMcp
  ${EndIf}
  ${NSD_CreateLabel} 0 92u 100% 18u "Белый список IP веб-доступа (через запятую: IP или IP/префикс; пусто — доступ с любого адреса)"
  Pop $0
  ${NSD_CreateText} 0 112u 100% 14u "$Whitelist"
  Pop $hWl
  nsDialogs::Show
FunctionEnd

Function ServiceApiLeave
  ${NSD_GetState} $hApi $0
  StrCpy $ApiEnabled $0
  ${NSD_GetText} $hDwm $DwmServer
  ${NSD_GetState} $hMcp $0
  StrCpy $McpEnabled $0
  ${NSD_GetText} $hWl $Whitelist
FunctionEnd

; ── Страница 3: установка из готового JSON-файла (перекрывает значения страниц выше) ──
Function ServiceJsonPage
  !insertmacro MUI_HEADER_TEXT "Готовая конфигурация" "Установка из JSON-файла (необязательно)"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 36u "Можно указать JSON-файл со всеми настройками — установщик передаст его службе, и она применит значения автоматически: порт и пароль веб-интерфейса, белый список IP, адрес DWM, локальный API, MCP и т.д. Схема файла описана в docs/SERVER-INSTALL.md в составе программы. Пусто — используются значения с предыдущих страниц."
  Pop $0
  ${NSD_CreateFileRequest} 0 44u 100% 14u "$JsonConfig"
  Pop $hJson
  nsDialogs::Show
FunctionEnd

Function ServiceJsonLeave
  ${NSD_GetText} $hJson $JsonConfig
FunctionEnd

Section "DiskWarden Service" SecMain
  SectionIn RO
  SetShellVarContext all
  SetOutPath "$INSTDIR"
  File "${DW_EXE}"
  SetOutPath "$INSTDIR\ui"
  File /r "${DW_UI}\*.*"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Visual C++ Runtime: если в системе нет ucrtbase.dll — поставить до запуска службы
  !insertmacro DW_ENSURE_VC_RUNTIME

  WriteRegStr HKLM "Software\DiskWardenService" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\DiskWardenService" "Version" "${DWVER}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "DisplayName" "DiskWarden Service"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "DisplayVersion" "${DWVER}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "Publisher" "SuzucaRU"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "NoRepair" 1

  ; Настройки службы: Rust (dwm::apply_install_settings / apply_install_config)
  ; применит их при первом старте службы и удалит файл. JSON-конфиг имеет приоритет:
  ; при заданном файле install-config.json INI не пишется вовсе.
  ; Пароль хэшируется при применении, в открытом виде не хранится.
  CreateDirectory "$APPDATA\DiskWarden"
  ${If} $JsonConfig != ""
    ClearErrors
    CopyFiles /SILENT "$JsonConfig" "$APPDATA\DiskWarden\install-config.json"
    ${If} ${Errors}
      MessageBox MB_ICONEXCLAMATION|MB_OK "Не удалось скопировать файл конфигурации: $JsonConfig$\r$\nCould not copy the configuration file: $JsonConfig"
      SetErrorLevel 1
    ${EndIf}
  ${Else}
    ClearErrors
    FileOpen $2 "$APPDATA\DiskWarden\install-settings.ini" w
    ${If} $2 != ""
      FileWrite $2 "webEnabled=$WebEnabled$\r$\n"
      FileWrite $2 "webPort=$WebPort$\r$\n"
      FileWrite $2 "localApiEnabled=$LocalApiEnabled$\r$\n"
      FileWrite $2 "mcpEnabled=$McpEnabled$\r$\n"
      FileWrite $2 "lanAccess=$LanAccess$\r$\n"
      FileWrite $2 "apiEnabled=$ApiEnabled$\r$\n"
      FileWrite $2 "dwmServer=$DwmServer$\r$\n"
      ${If} $WebPassword != ""
        FileWrite $2 "webPassword=$WebPassword$\r$\n"
      ${EndIf}
      ${If} $Whitelist != ""
        FileWrite $2 "webWhitelist=$Whitelist$\r$\n"
      ${EndIf}
      FileClose $2
    ${EndIf}
  ${EndIf}

  ; остановить старую службу перед переустановкой, затем установить и запустить новую
  nsExec::Exec '"$INSTDIR\diskwarden.exe" --uninstall-service'
  Pop $0
  ExecWait '"$INSTDIR\diskwarden.exe" --install-service' $R6
  ${If} $R6 != 0
    MessageBox MB_ICONEXCLAMATION|MB_OK "Не удалось установить службу DiskWardenService (код $R6).$\r$\nCould not install DiskWardenService (code $R6)."
    SetErrorLevel 1
  ${EndIf}
SectionEnd

Section "Uninstall"
  ExecWait '"$INSTDIR\diskwarden.exe" --uninstall-service' $0
  Delete "$INSTDIR\diskwarden.exe"
  RMDir /r "$INSTDIR\ui"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR"
  DeleteRegKey HKLM "Software\DiskWardenService"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService"
SectionEnd
