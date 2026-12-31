; DiskWarden — единый установщик (Windows Desktop и Windows Server).
; Сам определяет редакцию и профиль ОС:
;   DesktopFull   — Windows 10/11, Server 2016+ с рабочим столом:
;                   служба + веб-служба + приложение с окном (WebView2, трей);
;   ServerCore    — Windows Server без оболочки (Server Core):
;                   служба + веб-служба, без окна/трея/WebView2;
;   LegacyWebOnly — Windows 8/8.1, Server 2012/2012 R2:
;                   служба + веб-служба и веб-интерфейс в браузере (без окна);
;   Windows 7 / Server 2008 R2 и старше — установка запрещена.
;
; Ставит два exe: DiskWardenService.exe (ядро + веб-служба, без GUI) и на
; профиле DesktopFull — DiskWarden.exe (тонкий клиент с окном). Обе службы
; (DiskWardenService и DiskWardenWebService) ставит сам сервисный exe по
; ключу --install-service. Заменяет старые установщики Desktop/Server/Service
; и переносит данные (%ProgramData%\DiskWarden) без потерь.
;
; Сборка: makensis /DDWVER=... /DDW_OUT=... /DDW_EXE=... /DDW_SVC_EXE=...
;          /DDW_ASSETS=... /DDW_LICENSE=... /DDW_README=...

Unicode true

!ifndef DWVER
  !define DWVER "2.8.4"
!endif
!ifndef DW_OUT
  !error "Не задан DW_OUT — путь результата (dst\DiskWarden-Setup-<ver>.exe)"
!endif
!ifndef DW_EXE
  !error "Не задан DW_EXE — путь к клиентскому exe (GUI-сборка)"
!endif
!ifndef DW_SVC_EXE
  !error "Не задан DW_SVC_EXE — путь к сервисному exe (сборка --no-default-features)"
!endif
!ifndef DW_WV2DLL
  !error "Не задан DW_WV2DLL — путь к x64 WebView2Loader.dll для GUI-клиента"
!endif
!ifndef DW_README
  !error "Не задан DW_README — путь к installer\README.txt"
!endif
!ifndef DW_ASSETS
  !define DW_ASSETS "assets"
!endif
!ifndef DW_LICENSE
  !define DW_LICENSE "..\LICENSE"
!endif

Name "DiskWarden ${DWVER}"
OutFile "${DW_OUT}"
InstallDir "$PROGRAMFILES64\DiskWarden"
InstallDirRegKey HKLM "Software\DiskWarden" "InstallDir"
RequestExecutionLevel admin
ShowInstDetails show
ShowUninstDetails show

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"
!include "WordFunc.nsh"
!include "common.nsh"

!define MUI_ICON "${DW_ASSETS}\icon.ico"
!define MUI_UNICON "${DW_ASSETS}\icon.ico"
!define MUI_BGCOLOR "08080A"
!define MUI_TEXTCOLOR "EDEDF0"
!define MUI_HEADERTEXTCOLOR "EDEDF0"
!define MUI_ABORTWARNING
!define MUI_LICENSEPAGE_CHECKBOX

; страницы: лицензия → настройки (при свежей установке) → установка/обновление → файлы → финиш
!insertmacro MUI_PAGE_LICENSE "$(DWLicense)"
Page custom ServerSettingsPage ServerSettingsLeave
Page custom SetupModePage SetupModeLeave
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"

; ───────────────────────── строки интерфейса ─────────────────────────
LangString PModeTitle ${LANG_RUSSIAN} "Установка / Обновление"
LangString PModeTitle ${LANG_ENGLISH} "Install / Update"
LangString PModeSub ${LANG_RUSSIAN} "Программа сама определила версию Windows и режим установки"
LangString PModeSub ${LANG_ENGLISH} "The setup detected the Windows edition and installation mode automatically"
LangString ModeInstall ${LANG_RUSSIAN} "Новая установка DiskWarden ${DWVER}."
LangString ModeInstall ${LANG_ENGLISH} "New installation of DiskWarden ${DWVER}."
LangString ModeUpdate ${LANG_RUSSIAN} "Обновление DiskWarden до версии ${DWVER}."
LangString ModeUpdate ${LANG_ENGLISH} "Updating DiskWarden to version ${DWVER}."
LangString ModeDowngrade ${LANG_RUSSIAN} "Внимание: установлена более новая версия ($InstalledVer). Продолжение понизит версию до ${DWVER}."
LangString ModeDowngrade ${LANG_ENGLISH} "Warning: a newer version ($InstalledVer) is installed. Continuing will downgrade to ${DWVER}."
LangString ProfDesktop ${LANG_RUSSIAN} "Режим: полная установка — служба, веб-служба и приложение с окном (трей)."
LangString ProfDesktop ${LANG_ENGLISH} "Mode: full installation - service, web service and desktop app (tray)."
LangString ProfServerCore ${LANG_RUSSIAN} "Режим: серверная ОС — служба и веб-служба, без окна, трея и WebView2."
LangString ProfServerCore ${LANG_ENGLISH} "Mode: server OS - service and web service, no window, tray or WebView2."
LangString ProfLegacy ${LANG_RUSSIAN} "Режим: Windows 8/8.1 или Server 2012 — только веб-интерфейс в браузере (без окна)."
LangString ProfLegacy ${LANG_ENGLISH} "Mode: Windows 8/8.1 or Server 2012 - web interface in browser only (no window)."
LangString OptShortcutDesktop ${LANG_RUSSIAN} "Создать ярлык DiskWarden на рабочем столе"
LangString OptShortcutDesktop ${LANG_ENGLISH} "Create a desktop shortcut for DiskWarden"
LangString OptShortcutWeb ${LANG_RUSSIAN} "Создать ярлык веб-панели на рабочем столе"
LangString OptShortcutWeb ${LANG_ENGLISH} "Create a desktop shortcut for the web panel"
LangString OptRun ${LANG_RUSSIAN} "Запустить DiskWarden после установки"
LangString OptRun ${LANG_ENGLISH} "Run DiskWarden after installation"
LangString OptOpen ${LANG_RUSSIAN} "Открыть веб-панель после установки"
LangString OptOpen ${LANG_ENGLISH} "Open the web panel after installation"
LangString DowngradeAsk ${LANG_RUSSIAN} "Установлена более новая версия DiskWarden ($InstalledVer), чем в установщике (${DWVER}).$\n$\nПонизить версию?"
LangString DowngradeAsk ${LANG_ENGLISH} "A newer DiskWarden ($InstalledVer) is installed, this setup contains ${DWVER}.$\n$\nDowngrade anyway?"
LangString SettingsTitle ${LANG_RUSSIAN} "Настройки сервера"
LangString SettingsTitle ${LANG_ENGLISH} "Server settings"
LangString SettingsSub ${LANG_RUSSIAN} "Применяются при первой установке; потом их можно изменить в приложении или веб-панели"
LangString SettingsSub ${LANG_ENGLISH} "Applied on fresh install; can be changed later in the app or web panel"
LangString LanLabel ${LANG_RUSSIAN} "Веб-интерфейс в локальной сети (без этого — только этот компьютер)"
LangString LanLabel ${LANG_ENGLISH} "Web panel on the local network (otherwise this PC only)"
LangString PortLabel ${LANG_RUSSIAN} "Порт веб-панели (1024–65535):"
LangString PortLabel ${LANG_ENGLISH} "Web panel port (1024-65535):"
LangString PwdLabel ${LANG_RUSSIAN} "Пароль веб-панели (обязателен при доступе из сети):"
LangString PwdLabel ${LANG_ENGLISH} "Web panel password (required for network access):"
LangString McpLabel ${LANG_RUSSIAN} "Включить MCP-сервер"
LangString McpLabel ${LANG_ENGLISH} "Enable the MCP server"
LangString DwmLabel ${LANG_RUSSIAN} "Подключиться к DWM (host:port, пусто — не подключаться):"
LangString DwmLabel ${LANG_ENGLISH} "Connect to DWM (host:port, empty = do not connect):"
LangString WlLabel ${LANG_RUSSIAN} "Белый список адресов (через запятую, IP или IP/префикс; пусто — с любого):"
LangString WlLabel ${LANG_ENGLISH} "Address whitelist (comma-separated IP or IP/prefix; empty = any):"
LangString PwdNeed ${LANG_RUSSIAN} "Для веб-интерфейса в локальной сети нужен пароль. Задайте пароль или отключите доступ из сети."
LangString PwdNeed ${LANG_ENGLISH} "The web panel on the local network requires a password. Set one or disable network access."
LangString SvcFail ${LANG_RUSSIAN} "Не удалось установить службы DiskWarden (код $R6). Установка завершена, но служба не работает — запустите DiskWardenService.exe --install-service от имени администратора."
LangString SvcFail ${LANG_ENGLISH} "Failed to install the DiskWarden services (code $R6). Installation finished, but the service is not running - run DiskWardenService.exe --install-service as administrator."
LangString WvFail ${LANG_RUSSIAN} "Не удалось установить WebView2 (Runtime для интерфейса). Установите его вручную: https://go.microsoft.com/fwlink/?linkid=2124701$\r$\nПрограмма может не запуститься без него."
LangString WvFail ${LANG_ENGLISH} "Failed to install WebView2 (UI runtime). Install it manually: https://go.microsoft.com/fwlink/?linkid=2124701$\r$\nThe app may not start without it."
LangString Win7Need ${LANG_RUSSIAN} "DiskWarden работает на Windows 8/8.1, Windows Server 2012/2012 R2 и новее (64-бит).$\r$\nWindows 7 / Server 2008 R2 не поддерживаются."
LangString Win7Need ${LANG_ENGLISH} "DiskWarden requires Windows 8/8.1, Windows Server 2012/2012 R2 or newer (64-bit).$\r$\nWindows 7 / Server 2008 R2 are not supported."
LicenseLangString DWLicense ${LANG_RUSSIAN} "${DW_LICENSE}"
LicenseLangString DWLicense ${LANG_ENGLISH} "${DW_LICENSE}"

; ───────────────────────── переменные ─────────────────────────
Var Mode            ; install | update | downgrade
Var InstalledVer
Var OsProfile         ; desktop | servercore | legacy
Var HasShell        ; "1"/"0" — есть рабочий стол (ярлыки, трей, открыть веб)
Var LanAccess       ; "1"/"0"
Var WebPort
Var WebPassword
Var McpEnabled      ; "1"/"0"
Var DwmServer
Var Whitelist
Var DesktopShortcut ; "1"/"0"
Var RunAfter        ; "1"/"0" (desktop)
Var OpenWeb         ; "1"/"0" (web-режим)
Var hLan
Var hPort
Var hPwd
Var hMcp
Var hDwm
Var hWl
Var hModeText
Var hShortcut
Var hRun

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "DiskWarden требует 64-битную Windows."
    Quit
  ${EndIf}
  ; Windows 7 / Server 2008 R2 и старше — запрет
  ${IfNot} ${AtLeastWin8}
    MessageBox MB_ICONSTOP "$(Win7Need)"
    Quit
  ${EndIf}
  SetShellVarContext all
  SetRegView 64
  ; язык интерфейса — язык системы (1049 = русский), без диалога выбора
  System::Call "kernel32::GetUserDefaultUILanguage() i.r0"
  ${If} $0 == 1049
    StrCpy $LANGUAGE 1049
  ${Else}
    StrCpy $LANGUAGE 1033
  ${EndIf}

  ; профиль ОС
  ReadRegStr $R0 HKLM "SOFTWARE\Microsoft\Windows NT\CurrentVersion" "InstallationType"
  StrCpy $HasShell "1"
  ${If} $R0 == "Server Core"
    StrCpy $OsProfile "servercore"
    StrCpy $HasShell "0"
  ${ElseIfNot} ${AtLeastWin10}
    StrCpy $OsProfile "legacy"
  ${Else}
    StrCpy $OsProfile "desktop"
  ${EndIf}
  DetailPrint "Профиль установки: $OsProfile (рабочий стол: $HasShell)"

  ; найденная версия: новая схема или старые установщики (Desktop / Server / Service)
  ReadRegStr $InstalledVer HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "DisplayVersion"
  ${If} $InstalledVer == ""
    ReadRegStr $InstalledVer HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenServer" "DisplayVersion"
  ${EndIf}
  ${If} $InstalledVer == ""
    ReadRegStr $InstalledVer HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService" "DisplayVersion"
  ${EndIf}
  ${If} $InstalledVer == ""
    ReadRegStr $InstalledVer HKLM "Software\DiskWardenService" "Version"
  ${EndIf}
  ${If} $InstalledVer == ""
    StrCpy $Mode "install"
  ${Else}
    ${VersionCompare} "$InstalledVer" "${DWVER}" $R0
    ${If} $R0 == 1
      StrCpy $Mode "downgrade"
    ${Else}
      StrCpy $Mode "update"
    ${EndIf}
  ${EndIf}

  ; настройки сервера по умолчанию (тихая установка получает их без страницы)
  StrCpy $LanAccess "0"
  StrCpy $WebPort "8477"
  StrCpy $WebPassword ""
  StrCpy $McpEnabled "0"
  StrCpy $DwmServer ""
  StrCpy $Whitelist ""

  ; ярлык: галочка выключена, если ярлык уже есть; в Server Core оболочки нет
  StrCpy $DesktopShortcut "1"
  ${If} $OsProfile == "desktop"
    ${If} ${FileExists} "$DESKTOP\DiskWarden.lnk"
      StrCpy $DesktopShortcut "0"
    ${EndIf}
  ${Else}
    ${If} ${FileExists} "$DESKTOP\DiskWarden Web.url"
      StrCpy $DesktopShortcut "0"
    ${EndIf}
  ${EndIf}
  ${If} $HasShell == "0"
    StrCpy $DesktopShortcut "0"
  ${EndIf}
  StrCpy $RunAfter "1"
  ${If} $HasShell == "0"
    StrCpy $RunAfter "0"
  ${EndIf}
  ${If} $Mode == "install"
  ${AndIf} $HasShell == "1"
    StrCpy $OpenWeb "1"
  ${Else}
    StrCpy $OpenWeb "0"
  ${EndIf}
FunctionEnd

; ───────────────────────── страница настроек сервера ─────────────────────────
; Показывается только при свежей установке: при обновлении настройки
; пользователя не трогаем (и файл install-settings.ini не пишем).
Function ServerSettingsPage
  ${If} $Mode != "install"
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "$(SettingsTitle)" "$(SettingsSub)"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateCheckbox} 0 0u 100% 10u "$(LanLabel)"
  Pop $hLan
  ${NSD_CreateLabel} 0 16u 100% 8u "$(PortLabel)"
  Pop $0
  ${NSD_CreateText} 0 26u 120u 10u "$WebPort"
  Pop $hPort
  ${NSD_CreateLabel} 0 40u 100% 8u "$(PwdLabel)"
  Pop $0
  ${NSD_CreateText} 0 50u 100% 10u ""
  Pop $hPwd
  ${NSD_CreateCheckbox} 0 64u 100% 10u "$(McpLabel)"
  Pop $hMcp
  ${NSD_CreateLabel} 0 78u 100% 8u "$(DwmLabel)"
  Pop $0
  ${NSD_CreateText} 0 88u 100% 10u ""
  Pop $hDwm
  ${NSD_CreateLabel} 0 102u 100% 8u "$(WlLabel)"
  Pop $0
  ${NSD_CreateText} 0 112u 100% 10u ""
  Pop $hWl
  nsDialogs::Show
FunctionEnd

Function ServerSettingsLeave
  ${NSD_GetState} $hLan $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $LanAccess "1"
  ${Else}
    StrCpy $LanAccess "0"
  ${EndIf}
  ${NSD_GetText} $hPort $WebPort
  ${NSD_GetText} $hPwd $WebPassword
  ${NSD_GetState} $hMcp $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $McpEnabled "1"
  ${Else}
    StrCpy $McpEnabled "0"
  ${EndIf}
  ${NSD_GetText} $hDwm $DwmServer
  ${NSD_GetText} $hWl $Whitelist
  ; порт — число 1024..65535
  ${If} $WebPort < 1024
    StrCpy $WebPort "8477"
  ${ElseIf} $WebPort > 65535
    StrCpy $WebPort "8477"
  ${EndIf}
  ; веб в локальной сети без пароля запрещён
  ${If} $LanAccess == "1"
  ${AndIf} $WebPassword == ""
    MessageBox MB_ICONEXCLAMATION "$(PwdNeed)"
    Abort
  ${EndIf}
FunctionEnd

; ───────────────────────── страница «Установка / Обновление» ─────────────────────────
Function SetupModePage
  !insertmacro MUI_HEADER_TEXT "$(PModeTitle)" "$(PModeSub)"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${If} $Mode == "install"
    StrCpy $1 "$(ModeInstall)"
  ${ElseIf} $Mode == "downgrade"
    StrCpy $1 "$(ModeDowngrade)"
  ${Else}
    StrCpy $1 "$(ModeUpdate)"
  ${EndIf}
  ${If} $Mode != "install"
    StrCpy $1 "$1$\r$\n$InstalledVer → ${DWVER}"
  ${EndIf}
  ${If} $OsProfile == "desktop"
    StrCpy $2 "$(ProfDesktop)"
  ${ElseIf} $OsProfile == "servercore"
    StrCpy $2 "$(ProfServerCore)"
  ${Else}
    StrCpy $2 "$(ProfLegacy)"
  ${EndIf}
  StrCpy $1 "$1$\r$\n$2"
  ${NSD_CreateLabel} 0 0u 100% 38u "$1"
  Pop $hModeText
  ${If} $HasShell == "1"
    ${If} $OsProfile == "desktop"
      ${NSD_CreateCheckbox} 0 44u 100% 10u "$(OptShortcutDesktop)"
    ${Else}
      ${NSD_CreateCheckbox} 0 44u 100% 10u "$(OptShortcutWeb)"
    ${EndIf}
    Pop $hShortcut
    ${If} $DesktopShortcut == "1"
      ${NSD_Check} $hShortcut
    ${EndIf}
    ${If} $OsProfile == "desktop"
      ${NSD_CreateCheckbox} 0 58u 100% 10u "$(OptRun)"
    ${Else}
      ${NSD_CreateCheckbox} 0 58u 100% 10u "$(OptOpen)"
    ${EndIf}
    Pop $hRun
    ${If} $OsProfile == "desktop"
      ${If} $RunAfter == "1"
        ${NSD_Check} $hRun
      ${EndIf}
    ${Else}
      ${If} $OpenWeb == "1"
        ${NSD_Check} $hRun
      ${EndIf}
    ${EndIf}
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function SetupModeLeave
  ${If} $HasShell == "1"
    ${NSD_GetState} $hShortcut $0
    ${If} $0 == ${BST_CHECKED}
      StrCpy $DesktopShortcut "1"
    ${Else}
      StrCpy $DesktopShortcut "0"
    ${EndIf}
    ${NSD_GetState} $hRun $0
    ${If} $OsProfile == "desktop"
      ${If} $0 == ${BST_CHECKED}
        StrCpy $RunAfter "1"
      ${Else}
        StrCpy $RunAfter "0"
      ${EndIf}
    ${Else}
      ${If} $0 == ${BST_CHECKED}
        StrCpy $OpenWeb "1"
      ${Else}
        StrCpy $OpenWeb "0"
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ${If} $Mode == "downgrade"
    ${If} ${Silent}
      DetailPrint "Понижение версии до ${DWVER} (была $InstalledVer)."
    ${Else}
      MessageBox MB_YESNO|MB_ICONQUESTION "$(DowngradeAsk)" IDYES +2
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd

; ───────────────────────── установка ─────────────────────────
Section "Install"
  SectionIn RO
  SetShellVarContext all
  SetRegView 64

  ; остановить запущенные экземпляры прежних редакций и упрощённый трей
  nsExec::Exec 'taskkill /F /IM DiskWarden.exe /T'
  Pop $0
  nsExec::Exec 'taskkill /F /IM DiskWardenService.exe /T'
  Pop $0
  nsExec::Exec 'taskkill /F /IM DiskWardenServer.exe /T'
  Pop $0
  nsExec::Exec 'schtasks /Delete /TN "DiskWardenTray" /F'
  Pop $0
  Sleep 1500
  ; снять старые службы (их ставили прежние редакции)
  !insertmacro DW_STOP_OLD_SERVICE
  ; старые редакции ставились в отдельные папки — убираем после остановки служб
  RMDir /r "$PROGRAMFILES64\DiskWardenServer"
  RMDir /r "$PROGRAMFILES64\DiskWardenService"

  SetOutPath "$INSTDIR"
  ; сервисный exe (ядро + веб-служба, без GUI) — ставится всегда
  File "/oname=DiskWardenService.exe" "${DW_SVC_EXE}"
  File "/oname=README.txt" "${DW_README}"
  ; клиент с окном — только на Desktop-профиле (Win10/11, Server 2016+ с оболочкой)
  Delete "$INSTDIR\DiskWarden.exe"
  ${If} $OsProfile == "desktop"
    File "/oname=DiskWarden.exe" "${DW_EXE}"
    ; WebView2Loader.dll клиент импортирует статически; без нашей x64-копии поиск
    ; по PATH может поднять 32-битную DLL сторонних программ — 0xc000007b при запуске
    File "/oname=WebView2Loader.dll" "${DW_WV2DLL}"
  ${EndIf}
  ; интерфейс вшит в exe — папка ui с диска не нужна и мешает (устаревшие файлы)
  RMDir /r "$INSTDIR\ui"

  !insertmacro DW_ENSURE_VC_RUNTIME "DiskWardenService.exe"
  ${If} $OsProfile == "desktop"
    !insertmacro DW_ENSURE_WEBVIEW2
  ${EndIf}

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; настройки из установщика применяются службой один раз при первом старте
  ; (install-settings.ini), только при свежей установке — при обновлении
  ; настройки пользователя не трогаем. Пишем ДО первого запуска службы.
  ${If} $Mode == "install"
    CreateDirectory "$APPDATA\DiskWarden"
    FileOpen $R9 "$APPDATA\DiskWarden\install-settings.ini" w
    ${If} $R9 != ""
      FileWrite $R9 "webEnabled=1$\r$\n"
      FileWrite $R9 "webPort=$WebPort$\r$\n"
      FileWrite $R9 "localApiEnabled=1$\r$\n"
      FileWrite $R9 "apiEnabled=1$\r$\n"
      FileWrite $R9 "mcpEnabled=$McpEnabled$\r$\n"
      FileWrite $R9 "lanAccess=$LanAccess$\r$\n"
      ${If} $DwmServer != ""
        FileWrite $R9 "dwmServer=$DwmServer$\r$\n"
      ${EndIf}
      ${If} $WebPassword != ""
        FileWrite $R9 "webPassword=$WebPassword$\r$\n"
      ${EndIf}
      ${If} $Whitelist != ""
        FileWrite $R9 "webWhitelist=$Whitelist$\r$\n"
      ${EndIf}
      FileClose $R9
    ${EndIf}
  ${EndIf}

  ; реестр: путь установки (для тихого обновления) + «Установка и удаление программ»
  WriteRegStr HKLM "Software\DiskWarden" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\DiskWarden" "Version" "${DWVER}"
  WriteRegStr HKLM "Software\DiskWarden" "Profile" "$OsProfile"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "DisplayName" "DiskWarden"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "DisplayVersion" "${DWVER}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "Publisher" "SuzucaRU"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "NoRepair" 1

  ; чистка реестра прежних редакций и старого установщика службы
  DeleteRegKey HKLM "Software\DiskWardenServer"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenServer"
  DeleteRegKey HKLM "Software\DiskWardenService"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService"

  ; службы: одна команда ставит/обновляет и запускает DiskWardenService и DiskWardenWebService
  ExecWait '"$INSTDIR\DiskWardenService.exe" --install-service' $R6
  ${If} $R6 != 0
    DetailPrint "install-service: код $R6"
    ${IfNot} ${Silent}
      MessageBox MB_ICONEXCLAMATION "$(SvcFail)"
    ${EndIf}
  ${EndIf}

  ; ярлыки (только если есть рабочий стол)
  ${If} $HasShell == "1"
  ${AndIf} $DesktopShortcut == "1"
    ${If} $OsProfile == "desktop"
      CreateShortCut "$DESKTOP\DiskWarden.lnk" "$INSTDIR\DiskWarden.exe"
    ${Else}
      FileOpen $R9 "$DESKTOP\DiskWarden Web.url" w
      ${If} $R9 != ""
        FileWrite $R9 "[InternetShortcut]$\r$\nURL=https://127.0.0.1:$WebPort/$\r$\n"
        FileClose $R9
      ${EndIf}
    ${EndIf}
  ${EndIf}

  ; упрощённая иконка трея для веб-режима (Win8/8.1/Server 2012 с оболочкой):
  ; задача при входе любого пользователя с обычными правами. В полной установке
  ; трей даёт клиент (Tauri) и ведёт свою задачу автозапуска; на Server Core
  ; оболочки нет — трей не нужен.
  ${If} $OsProfile != "desktop"
  ${AndIf} $HasShell == "1"
    FileOpen $R9 "$TEMP\dw-tray-task.xml" w
    ${If} $R9 != ""
      FileWrite $R9 '<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">$\r$\n'
      FileWrite $R9 '  <Triggers><LogonTrigger/></Triggers>$\r$\n'
      FileWrite $R9 '  <Principals><Principal id="Author"><GroupId>S-1-5-32-545</GroupId><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>$\r$\n'
      FileWrite $R9 '  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>$\r$\n'
      FileWrite $R9 '  <Actions Context="Author"><Exec><Command>$INSTDIR\DiskWardenService.exe</Command><Arguments>--tray</Arguments></Exec></Actions>$\r$\n'
      FileWrite $R9 '</Task>$\r$\n'
      FileClose $R9
      nsExec::Exec 'schtasks /Create /TN "DiskWardenTray" /XML "$TEMP\dw-tray-task.xml" /F'
      Pop $0
      Delete "$TEMP\dw-tray-task.xml"
    ${EndIf}
  ${EndIf}

  ; завершение тихого обновления из приложения: саморазрешающийся маркер
  ; приложения / флаг /UPDATE. Клиент перезапускаем только на Desktop-профиле.
  ReadEnvStr $R8 "PROGRAMDATA"
  ${If} ${FileExists} "$R8\DiskWarden\update\update.flag"
    RMDir /r "$R8\DiskWarden\update"
    ${If} $OsProfile == "desktop"
      Exec '"$INSTDIR\DiskWarden.exe"'
    ${EndIf}
  ${Else}
    ClearErrors
    ${GetOptions} "$CMDLINE" "/UPDATE" $R0
    ${IfNot} ${Errors}
      RMDir /r "$R8\DiskWarden\update"
      ${If} $OsProfile == "desktop"
        Exec '"$INSTDIR\DiskWarden.exe"'
      ${EndIf}
    ${EndIf}
  ${EndIf}

  ; трей веб-режима сразу, без прав администратора (LeastPrivilege)
  ${If} $OsProfile != "desktop"
  ${AndIf} $HasShell == "1"
    nsExec::Exec 'schtasks /Run /TN "DiskWardenTray"'
    Pop $0
  ${EndIf}

  ; обычный интерактивный запуск — по галочке
  ${IfNot} ${Silent}
    ${If} $HasShell == "1"
      ${If} $OsProfile == "desktop"
        ${If} $RunAfter == "1"
          Exec '"$INSTDIR\DiskWarden.exe"'
        ${EndIf}
      ${Else}
        ${If} $OpenWeb == "1"
          Sleep 3000
          ExecShell "open" "https://127.0.0.1:$WebPort/"
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
SectionEnd

; ───────────────────────── удаление ─────────────────────────
Section "Uninstall"
  SetShellVarContext all
  SetRegView 64
  ; обе службы снимает сервисный exe; если его уже нет — запасной sc delete
  ${If} ${FileExists} "$INSTDIR\DiskWardenService.exe"
    ExecWait '"$INSTDIR\DiskWardenService.exe" --uninstall-service'
  ${Else}
    nsExec::Exec 'sc.exe stop DiskWardenWebService'
    Pop $0
    nsExec::Exec 'sc.exe delete DiskWardenWebService'
    Pop $0
    nsExec::Exec 'sc.exe stop DiskWardenService'
    Pop $0
    nsExec::Exec 'sc.exe delete DiskWardenService'
    Pop $0
  ${EndIf}
  nsExec::Exec 'taskkill /F /IM DiskWarden.exe /T'
  Pop $0
  nsExec::Exec 'taskkill /F /IM DiskWardenService.exe /T'
  Pop $0
  nsExec::Exec 'taskkill /F /IM DiskWardenServer.exe /T'
  Pop $0
  nsExec::Exec 'schtasks /Delete /TN "DiskWarden Autostart" /F'
  Pop $0
  nsExec::Exec 'schtasks /Delete /TN "DiskWardenTray" /F'
  Pop $0
  Sleep 1000
  Delete "$DESKTOP\DiskWarden.lnk"
  Delete "$DESKTOP\DiskWarden Web.url"
  Delete "$INSTDIR\DiskWarden.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\DiskWardenService.exe"
  Delete "$INSTDIR\DiskWardenServer.exe"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR\ui"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "Software\DiskWarden"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden"
  DeleteRegKey HKLM "Software\DiskWardenServer"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenServer"
  DeleteRegKey HKLM "Software\DiskWardenService"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWardenService"
SectionEnd
