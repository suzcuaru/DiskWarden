; ─────────────────────────────────────────────────────────────────────────────
; Пользовательские хуки NSIS-установщика DiskWarden (GUI-приложение).
; (tauri.conf.json → bundle.windows.nsis.installerHooks).
;
; Файл хранится в UTF-8 С БОМ: так makensis определяет кодировку на любой
; версии NSIS 3. LangString в хуках недоступен (языки шаблона объявляются
; позже хуков), поэтому сообщения — сразу на двух языках.
;
; Поддерживаемые ОС:
;   Windows 10/11, Windows Server 2016+ — установка с окном и службой;
;   Windows 8/8.1, Server 2012/2012 R2   — окно невозможно (WebView2 109 /
;       Chromium 109 не тянет Tailwind v4); установщик предлагает запустить
;       лежащий рядом DiskWarden-Service-Setup-*.exe (служба + веб + настройки);
;   Windows 7 / Server 2008 R2 и старше — не поддерживаются: exe не грузится
;       (Rust std требует Windows 8+), служба туда тоже не ставится.
;
; Режим обновления: приложение скачивает Setup в %ProgramData%\DiskWarden\update\,
; кладёт маркер update.flag и запускает установщик тихо (/UPDATE /S).
; PREINSTALL закрывает работающий экземпляр; POSTINSTALL удаляет папку update и
; запускает новую версию. Ключ /HEADLESS ставит маркер headless.flag и запускает
; программу без окна (--headless --open).
;
; Обычная установка на Win10+ ставит службу DiskWardenService (--install-service):
; клиент работает тонким окном, движок и DWM-агент живут в службе.
; ─────────────────────────────────────────────────────────────────────────────

!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"

; Показывать диалог выбора языка при КАЖДОЙ установке. Без этого MUI2 молча
; восстанавливает язык из HKCU\...\Installer Language (English от прошлой
; установки), и на другом ПК установщик не переключался на русский.
; Хуки включаются шаблоном раньше MUI-define-ов, поэтому define виден им всем.
!define MUI_LANGDLL_ALWAYSSHOW

; Visual C++ Runtime (ucrtbase.dll): проверяем для разрядности установленного
; exe и при отсутствии ставим официальный пакет VS 2022 (vs/17 — последний для Win8/2012).
!macro DW_ENSURE_VC_RUNTIME
  System::Call 'kernel32::GetBinaryTypeW(w "$INSTDIR\DiskWarden.exe", *i .R1) i .R2'
  StrCpy $R3 ""
  ${If} $R1 == 6
    ; SCS_64BIT_BINARY. Установщик 32-битный: System32 для него — SysWOW64,
    ; настоящий System32 виден как Sysnative.
    ${If} ${RunningX64}
      ${IfNot} ${FileExists} "$WINDIR\Sysnative\ucrtbase.dll"
        StrCpy $R3 "x64"
      ${EndIf}
    ${Else}
      StrCpy $R3 "x64"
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

; ───────────────────────── проверка ОС и компонентов ─────────────────────────
; Отдельная скрытая секция, а не хук PREINSTALL: хуки вызываются внутри
; Section Install, а Section WebView2 (webview2.nsh) объявлена раньше. Этот файл
; включается до неё, поэтому проверка выполняется первой — до копирования файлов.
Section "-DiskWardenOSCheck"
  ; разрядность: собираем только x64
  ${IfNot} ${RunningX64}
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP|MB_OK "DiskWarden требует 64-разрядную Windows (x64).$\r$\n$\r$\nDiskWarden requires 64-bit Windows (x64)."
    ${EndIf}
    SetErrorLevel 2
    Quit
  ${EndIf}

  ; ОС ниже Windows 10: окно не работает. Предлагаем установить как службу.
  ${IfNot} ${AtLeastWin10}
    ; ищем соседний установщик службы (DiskWarden-Service-Setup-<версия>.exe)
    StrCpy $R7 ""
    FindFirst $R8 $R9 "$EXEDIR\DiskWarden-Service-Setup-*.exe"
    ${If} $R8 != ""
      FindClose $R8
      StrCpy $R7 "$EXEDIR\$R9"
    ${Else}
      FindClose $R8
    ${EndIf}

    ${If} $R7 == ""
      ${IfNot} ${Silent}
        MessageBox MB_ICONSTOP|MB_OK "DiskWarden (окно и служба) требует Windows 10/11 или Windows Server 2016+ (x64).$\r$\n$\r$\nНа Windows 8/8.1 и Windows Server 2012/2012 R2 окно невозможно. Установите DiskWarden как службу: положите рядом с этим установщиком DiskWarden-Service-Setup-<версия>.exe и запустите его — он сразу предложит настроить веб-доступ, пароль, API для DWM и сервер DWM.$\r$\n$\r$\nDiskWarden window requires Windows 10/11 (x64). On Windows 8/Server 2012 use DiskWarden-Service-Setup-<version>.exe (service + web/DWM settings)."
      ${EndIf}
      SetErrorLevel 2
      Quit
    ${EndIf}

    ${If} ${Silent}
      ExecWait '"$R7" /S' $R0
      ${If} $R0 != 0
        SetErrorLevel 1
      ${Else}
        SetErrorLevel 0
      ${EndIf}
      Quit
    ${EndIf}

    MessageBox MB_YESNO|MB_ICONQUESTION "На этой версии Windows окно DiskWarden недоступно (нужна Windows 10/11).$\r$\n$\r$\nУстановить DiskWarden как службу? Запустится $R9: там можно сразу задать доступ к веб-интерфейсу из сети, пароль, API для DWM и сервер DWM, после чего всё заработает без окна.$\r$\n$\r$\nThe window is unavailable on this Windows version. Install DiskWarden as a service? $R9 will start and let you configure web access, password, DWM API and DWM server." IDYES dw_run_service
    SetErrorLevel 1
    Quit

  dw_run_service:
    ExecWait '"$R7"' $R0
    ${If} $R0 != 0
      SetErrorLevel 1
    ${Else}
      SetErrorLevel 0
    ${EndIf}
    Quit
  ${EndIf}
SectionEnd

!macro NSIS_HOOK_PREINSTALL
  ; Установленная версия: читаем из ключа, куда пишет установщик Tauri
  ; (SHCTX, 64-битное представление реестра). Если пользователь запустил
  ; установщик вручную, страница переустановки Tauri уже показала версию и
  ; предложила обновить; этот вопрос — запасной вариант.
  SetRegView 64
  ReadRegStr $R8 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskWarden" "DisplayVersion"
  ${If} $R8 != ""
  ${AndIf} $ExistingVersion == ""
    ${IfNot} ${Silent}
      MessageBox MB_YESNO|MB_ICONQUESTION "Обнаружена установленная версия DiskWarden: $R8.$\r$\nОбновить до версии ${VERSION}?" IDYES +2
      Quit
    ${EndIf}
  ${EndIf}
  ; закрывает только экземпляры по имени образа; если программа не запущена —
  ; код ошибки просто игнорируется (снимаем со стека, чтобы не портить стек NSIS).
  nsExec::Exec 'taskkill /F /IM DiskWarden.exe /T'
  Pop $0
  Sleep 1500
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; служба удаляется вместе с приложением, пока exe ещё на месте
  ExecWait '"$INSTDIR\DiskWarden.exe" --uninstall-service' $R7
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; С версии 2.8.4 интерфейс вшит в exe; старая папка ui/ от прежних версий
  ; перекрывала новый интерфейс — удаляем её при обновлении.
  RMDir /r "$INSTDIR\ui"
  ; $PROGRAMDATA в NSIS нет как константы — читаем переменную окружения
  ReadEnvStr $0 "PROGRAMDATA"

  ; Visual C++ Runtime (обычно уже есть на Win10+, но проверяем всегда)
  !insertmacro DW_ENSURE_VC_RUNTIME

  ; что делать после установки: "" (ничего) | "update" | "headless"
  StrCpy $1 ""
  ${If} ${FileExists} "$0\DiskWarden\update\update.flag"
    StrCpy $1 "update"
  ${EndIf}
  ClearErrors
  ${GetOptions} $CMDLINE "/UPDATE" $R0
  ${IfNot} ${Errors}
    StrCpy $1 "update"
  ${EndIf}
  ClearErrors
  ${GetOptions} $CMDLINE "/HEADLESS" $R0
  ${IfNot} ${Errors}
    ; маркер headless-варианта: программа всегда стартует без окна
    ClearErrors
    FileOpen $2 "$0\DiskWarden\headless.flag" w
    ${If} ${Errors}
      CreateDirectory "$0\DiskWarden"
      ClearErrors
      FileOpen $2 "$0\DiskWarden\headless.flag" w
    ${EndIf}
    ${IfNot} ${Errors}
      FileWrite $2 "1"
      FileClose $2
    ${EndIf}
    StrCpy $1 "headless"
  ${EndIf}

  ; Клиент получает данные от службы по пайпу. Без службы он не работает.
  ${If} $1 != "headless"
    ExecWait '"$INSTDIR\DiskWarden.exe" --install-service' $R6
    ${If} $R6 != 0
      DetailPrint "DiskWardenService: не удалось установить (код $R6)"
      ${IfNot} ${Silent}
        MessageBox MB_ICONEXCLAMATION|MB_OK "Не удалось установить службу DiskWardenService (код $R6). Без неё приложение не сможет показывать данные.$\r$\n$\r$\nCould not install DiskWardenService (code $R6)."
      ${EndIf}
    ${Else}
      DetailPrint "DiskWardenService: установлена и запущена"
    ${EndIf}
  ${EndIf}

  ${If} $1 == "update"
    ; мусор от установки: скачанный установщик + маркер (вся папка update)
    RMDir /r "$0\DiskWarden\update"
    ; запускаем обновлённую программу
    Exec '"$INSTDIR\DiskWarden.exe"'
  ${ElseIf} $1 == "headless"
    ; запускаем без окна; программа сама откроет браузер с веб-интерфейсом
    Exec '"$INSTDIR\DiskWarden.exe" --headless --open'
  ${EndIf}
!macroend
