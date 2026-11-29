; ─────────────────────────────────────────────────────────────────────────────
; Пользовательские хуки NSIS-установщика DiskWarden
; (tauri.conf.json → bundle.windows.nsis.installerHooks).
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

!macro NSIS_HOOK_PREINSTALL
  ; закрывает только экземпляры по имени образа; если программа не запущена —
  ; код ошибки просто игнорируется (снимаем со стека, чтобы не портить стек NSIS).
  ; Sleep даёт Windows время отпустить файлы.
  nsExec::Exec 'taskkill /F /IM DiskWarden.exe /T'
  Pop $0
  Sleep 1500
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; $PROGRAMDATA в NSIS нет как константы — читаем переменную окружения
  ReadEnvStr $0 "PROGRAMDATA"

  ; что делать после установки: "" (ничего) | "update" | "headless"
  StrCpy $1 ""
  ${If} ${FileExists} "$0\DiskWarden\update\update.flag"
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
