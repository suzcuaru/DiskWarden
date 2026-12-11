; ─────────────────────────────────────────────────────────────────────────────
; Пользовательские хуки NSIS-установщика DiskWarden
; (tauri.conf.json → bundle.windows.nsis.installerHooks).
;
; Файл хранится в UTF-8 С BOM: так makensis определяет кодировку на любой
; версии NSIS 3 (без BOM чтение UTF-8 зависит от версии makensis — 3.13,
; которой собирает Tauri, читает правильно; проверено).
; LangString в хуках недоступен (языки шаблона объявляются позже хуков),
; поэтому тексты сообщений — сразу на двух языках.
;
; Поддерживаемые ОС (подробности — docs/WINDOWS-COMPAT.md):
;   Windows 10/11, Windows Server 2016+         — обычная установка, с окном;
;   Windows 8/8.1, Windows Server 2012/2012 R2  — установка БЕЗ ОКНА ($LegacyOS):
;       программа работает через веб-интерфейс в браузере. Окно невозможно:
;       WebView2 там не новее 109 (Chromium 109), а интерфейс собран на
;       Tailwind v4 (oklch/color-mix — Chromium 111+);
;   Windows 7 / Server 2008 R2 и старше         — отказ: exe не загрузится
;       (нужны системные функции Windows 8: WaitOnAddress, ProcessPrng, WinRT).
;
; Сам exe на Legacy грузится: в его таблице импорта нет ни одной функции
; новее Windows 8. Но там нет Visual C++ Runtime — ставим его при необходимости.
;
; Режим обновления: приложение само скачивает Setup из последнего GitHub-релиза
; в %ProgramData%\DiskWarden\update\, кладёт там маркер update.flag и запускает
; установщик тихо (/UPDATE /S). По маркеру:
;   PREINSTALL  — закрывается работающий экземпляр (разблокировать файлы);
;   POSTINSTALL — удаляется мусор от обновления (папка update вместе со
;                 скачанным Setup и маркером) и запускается новая версия.
;
; Вариант «без интерфейса» (headless): установщик запущен с ключом /HEADLESS —
; пишется маркер headless.flag (программа по нему всегда стартует без окна,
; только веб-интерфейс) и сразу запускается свежая версия с --open, которая
; открывает браузер с веб-интерфейсом. Пример тихой установки без GUI:
;   DiskWarden-Setup-2.6.0.exe /S /HEADLESS
;
; Миграция базы выполняется штатно при старте программы, журнал чистится
; по своему сроку хранения — установщик данные не трогает.
; Обычная установка (без ключей) не запускает приложение и ничего не удаляет.
; ─────────────────────────────────────────────────────────────────────────────

; ${GetOptions} — разбор ключей командной строки (в шаблоне Tauri уже используется)
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
; Языки установщика подключаются через tauri.conf.json → nsis.languages и
; customLanguageFiles (файлы генерируются build.rs из languages.json).
; WinVer.nsh мог уже подключить шаблон Tauri — не включаем повторно
!ifmacrodef _WinVerAtLeast
!else
  !include "WinVer.nsh"
!endif

!define DW_OS_UNSUPPORTED "DiskWarden требует Windows 8 / Windows Server 2012 или новее (окно программы — Windows 10 / Windows Server 2016 или новее).$\r$\n$\r$\nЭта версия Windows (7, Server 2008 R2) не поддерживается.$\r$\n$\r$\nDiskWarden requires Windows 8 / Windows Server 2012 or later (the application window requires Windows 10 / Windows Server 2016 or later)."

!define DW_LEGACY_INFO "DiskWarden установлен.$\r$\n$\r$\nНа этой версии Windows (8/8.1, Windows Server 2012/2012 R2) программа работает без окна: веб-интерфейс открывается в браузере, его адрес программа покажет при запуске.$\r$\n$\r$\nБраузеры этой системы (Internet Explorer, Edge 109) отображают интерфейс неправильно. Чтобы работать с другого компьютера, запустите от имени администратора:$\r$\n    DiskWarden.exe --lan on$\r$\nи откройте в современном браузере адрес, который выведет команда.$\r$\n$\r$\nDiskWarden is installed. On this Windows version it runs without a window: the web interface opens in a browser."

; 1 = Windows 8/8.1 или Windows Server 2012/2012 R2: ставим без окна
Var LegacyOS

; ───────────────────────── Legacy: без окна ─────────────────────────

; Снять выделение с секции WebView2 (webview2.nsh): на Legacy окно не
; используется, а бутстраппер Evergreen там может оборвать установку
; (выход с ошибкой → Abort).
!macro DW_SKIP_WEBVIEW2
  StrCpy $0 0
  dw_skip_webview:
    ClearErrors
    SectionGetFlags $0 $1
    IfErrors dw_skip_webview_done
    SectionGetText $0 $2
    StrCmp $2 "WebView2" 0 dw_skip_webview_next
    IntOp $1 $1 & 0xFFFFFFFE
    SectionSetFlags $0 $1
    Goto dw_skip_webview_done
  dw_skip_webview_next:
    IntOp $0 $0 + 1
    Goto dw_skip_webview
  dw_skip_webview_done:
!macroend

; Visual C++ Runtime (ucrtbase.dll): в Windows 10+ есть в системе, в 8/8.1 и
; Server 2012/2012 R2 — нет; без него exe не запускается («ucrtbase.dll не
; найден»). Проверяем наличие для разрядности самого exe и при отсутствии
; ставим официальный распространяемый пакет (нужен интернет).
; Вызывать после копирования файлов: разрядность берётся из DiskWarden.exe.
; Ссылка — на пакет Visual Studio 2022 (vs/17): последний пакет от Visual Studio
; 2026 (aka.ms/vc14/...) поддерживает только Windows 10+ и на Legacy не встанет.
!macro DW_ENSURE_VC_RUNTIME
  System::Call 'kernel32::GetBinaryTypeW(w "$INSTDIR\DiskWarden.exe", *i .R1) i .R2'
  StrCpy $R3 ""
  ${If} $R1 == 6
    ; SCS_64BIT_BINARY. Установщик 32-битный: System32 для него — это SysWOW64,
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

; ───────────────────────── проверка ОС ─────────────────────────

; Минимальная ОС — Windows 8 / Server 2012. Проверка — отдельная скрытая
; секция, а не хук PREINSTALL: хуки вызываются внутри Section Install, а
; Section WebView2 (webview2.nsh) объявлена раньше. Этот файл включается до
; неё, поэтому секция выполняется первой.
Section "-DiskWardenOSCheck"
  ${IfNot} ${AtLeastWin8}
    ; в тихом режиме окно не показываем — только код возврата
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP|MB_OK "${DW_OS_UNSUPPORTED}"
    ${EndIf}
    SetErrorLevel 2
    Quit
  ${ElseIfNot} ${AtLeastWin10}
    StrCpy $LegacyOS 1
    !insertmacro DW_SKIP_WEBVIEW2
  ${EndIf}
SectionEnd

!macro NSIS_HOOK_PREINSTALL
  ; закрывает только экземпляры по имени образа; если программа не запущена —
  ; код ошибки просто игнорируется (снимаем со стека, чтобы не портить стек NSIS).
  ; Sleep даёт Windows время отпустить файлы.
  nsExec::Exec 'taskkill /F /IM DiskWarden.exe /T'
  Pop $0
  Sleep 1500
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; служба удаляется вместе с приложением, пока exe ещё на месте
  ExecWait '"$INSTDIR\DiskWarden.exe" --uninstall-service' $R7
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; $PROGRAMDATA в NSIS нет как константы — читаем переменную окружения
  ReadEnvStr $0 "PROGRAMDATA"

  ; Legacy: Visual C++ Runtime (файлы уже скопированы — разрядность exe известна)
  ${If} $LegacyOS == 1
    !insertmacro DW_ENSURE_VC_RUNTIME
  ${EndIf}

  ; что делать после установки: "" (ничего) | "update" | "headless"
  StrCpy $1 ""
  ${If} ${FileExists} "$0\DiskWarden\update\update.flag"
    StrCpy $1 "update"
  ${EndIf}
  ClearErrors
  ; ключ /UPDATE — CLI-команда обновления: тот же режим, что маркер update.flag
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

  ; GUI-клиент получает данные от службы по пайпу — без неё он показывает
  ; «Не удалось подключиться к движку». Ставим службу для обычного оконного
  ; режима на Modern; в Legacy и при /HEADLESS работает один процесс без службы.
  ; Установщик perMachine — права администратора уже есть.
  ${If} $LegacyOS != 1
    ${If} $1 != "headless"
      ExecWait '"$INSTDIR\DiskWarden.exe" --install-service' $R6
      ${If} $R6 != 0
        DetailPrint "DiskWardenService: не удалось установить (код $R6)"
        ${IfNot} ${Silent}
          MessageBox MB_ICONEXCLAMATION|MB_OK "Не удалось установить службу DiskWardenService (код $R6). Без неё приложение не сможет показывать данные."
        ${EndIf}
      ${Else}
        DetailPrint "DiskWardenService: установлена и запущена"
      ${EndIf}
    ${EndIf}
  ${EndIf}

  ${If} $1 == "update"
    ; мусор от установки: скачанный установщик + маркер (вся папка update)
    RMDir /r "$0\DiskWarden\update"
    ; запускаем обновлённую программу
    Exec '"$INSTDIR\DiskWarden.exe"'
  ${ElseIf} $1 == "headless"
    ${If} $LegacyOS == 1
      ; на Legacy браузер системы интерфейс не отображает — не открываем его
      Exec '"$INSTDIR\DiskWarden.exe" --headless'
    ${Else}
      ; запускаем без окна; программа сама откроет браузер с веб-интерфейсом
      Exec '"$INSTDIR\DiskWarden.exe" --headless --open'
    ${EndIf}
  ${EndIf}

  ; Legacy, обычная установка: объяснить, что окна не будет
  ${If} $LegacyOS == 1
    ${IfNot} ${Silent}
      MessageBox MB_ICONINFORMATION|MB_OK "${DW_LEGACY_INFO}"
    ${EndIf}
  ${EndIf}
!macroend
