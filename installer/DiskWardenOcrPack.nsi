; ─────────────────────────────────────────────────────────────────────────────
; DiskWarden OCR-пак — установщик с выбором модели.
; Собирается scripts/build-ocr-pack.ps1: он генерирует installer/ocr-pack-models.nsh
; (список моделей с требованиями/рекомендациями, SHA-256, пути к файлам; функции
; страницы выбора и установки) и вызывает makensis с /DDWOCR_OUT /DDWOCR_STAGE.
; Установщик кладёт llama-server.exe + файлы выбранной модели в
; %ProgramData%\DiskWarden\ocr-pack\ и пишет туда PACK.json (манифест v2:
; packVersion, activeModel, models[], files[], sha256[]) — приложение обнаруживает
; пак сразу (статус читается при каждом запросе /api/index/ocr-pack).
; ─────────────────────────────────────────────────────────────────────────────
Unicode true
ManifestDPIAware true
Name "DiskWarden OCR-пак"
OutFile "${DWOCR_OUT}"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"

; ─── фирменный стиль приложения: тёмный фон, изумрудный акцент, иконка ───
!define MUI_ICON "${DWOCR_STAGE}\icon.ico"
!define MUI_UNICON "${DWOCR_STAGE}\icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${DWOCR_STAGE}\welcome.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "${DWOCR_STAGE}\header.bmp"
!define MUI_HEADERIMAGE_RIGHT
!define MUI_BGCOLOR "08080A"
!define MUI_TEXTCOLOR "EDEDF0"
!define MUI_HEADERTEXTCOLOR "EDEDF0"

; Сгенерированные данные моделей и функции страницы/установки
!include "ocr-pack-models.nsh"

!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
Page custom DwOcrModelPage DwOcrModelLeave
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"

; Папка пака — та же, что в ядре: db::data_dir()/ocr-pack (ops/ocr_pack.rs::pack_dir)
; NSIS не знает $PROGRAMDATA — папку берём из окружения в рантайме (см. .onInit);
; тот же путь, что и у ядра: db::data_dir()/ocr-pack = %PROGRAMDATA%\DiskWarden\ocr-pack
Var DwPackDir

; $DwSel объявляется в сгенерированном ocr-pack-models.nsh (используется там же)

Function .onInit
  StrCpy $DwSel "0"
  ReadEnvStr $DwPackDir "PROGRAMDATA"
  StrCpy $DwPackDir "$DwPackDir\DiskWarden\ocr-pack"
FunctionEnd

; Страница выбора модели (радиокнопки + требования/рекомендации) — генерируется
Function DwOcrModelPage
  !insertmacro DWOCR_MODEL_PAGE
FunctionEnd

Function DwOcrModelLeave
  ; выбор уже в $DwSel (обновляется кликами)
FunctionEnd

Section "OCR-пак" SecPack
  SectionIn RO
  CreateDirectory "$DwPackDir"
  SetOutPath "$DwPackDir"
  File "/oname=llama-server.exe" "${DWOCR_STAGE}\llama-server.exe"
  ; файлы выбранной модели + PACK.json — раскатка по списку моделей
  !insertmacro DWOCR_INSTALL_MODELS
SectionEnd

Section "Uninstall"
  ; папка пака целиком принадлежит пакету — как и «Удалить» в приложении
  RMDir /r "$DwPackDir"
SectionEnd
