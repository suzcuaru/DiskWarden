# ─────────────────────────────────────────────────────────────────────────────
# build-ocr-pack.ps1 — сборка установщика OCR-пака DiskWarden с выбором модели.
#
# Источник моделей: scripts/ocr-pack-models.json (packVersion, models[]).
# Файлы моделей берутся из:
#   -ModelDir <папка>  — готовые файлы (gguf/mmproj + llama-server.exe), либо
#   -PackZip  <путь>   — существующий пак-архив (по умолчанию dst\ocr-pack.zip),
#                        из него достаются нужные файлы по именам из JSON.
# Генерирует installer\ocr-pack-models.nsh (список моделей, SHA-256, PACK.json)
# и компилирует installer\DiskWardenOcrPack.nsi в
# dst\DiskWarden-OCR-Pack-Setup-<packVersion>.exe.
#
# Запуск: powershell -ExecutionPolicy Bypass -File scripts\build-ocr-pack.ps1
# Скрипт ASCII-only: все кириллические тексты живут в JSON (строго UTF-8);
# PACK.json эскейпится в \uXXXX — файл получается чисто ASCII, что гарантирует
# корректное чтение манифеста ядром (Rust читает PACK.json как UTF-8, а NSIS
# FileWrite пишет ANSI/системную кодировку).
# ─────────────────────────────────────────────────────────────────────────────
param(
  [string]$ModelsJson = "$PSScriptRoot\ocr-pack-models.json",
  [string]$PackZip = "",
  [string]$ModelDir = "",
  [string]$ServerExe = "$PSScriptRoot\..\dst\ocr-pack\llama-server.exe",
  [string]$OutDir = "$PSScriptRoot\..\dst",
  [string]$Nsi = "$PSScriptRoot\..\installer\DiskWardenOcrPack.nsi",
  [string]$Makensis = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version 2

$global:DWOcrKeepStage = $false

if (-not $PackZip) { $PackZip = "$PSScriptRoot\..\dst\ocr-pack.zip" }

# ── 1. прочитать список моделей ──
$cfg = Get-Content -Raw -Encoding UTF8 $ModelsJson | ConvertFrom-Json
$packVersion = [string]$cfg.packVersion
$models = @($cfg.models)
if ($models.Count -eq 0) { throw "ocr-pack-models.json: models list is empty" }
$pageTitle = [string]$cfg.ui.pageTitle
$pageSub = [string]$cfg.ui.pageSub
$pageIntro = [string]$cfg.ui.pageIntro
$reqLabel = [string]$cfg.ui.reqLabel
$recLabel = [string]$cfg.ui.recLabel

function HasProp($Obj, [string]$Name) { $null -ne $Obj.PSObject.Properties[$Name] }
function PropS($Obj, [string]$Name) { if (HasProp $Obj $Name) { [string]$Obj.$Name } else { "" } }
function PropArr($Obj, [string]$Name) { if (HasProp $Obj $Name) { @($Obj.$Name | ForEach-Object { [string]$_ }) } else { @() } }

# ── 2. staging: собрать все файлы в одну папку ──
$stage = Join-Path ([IO.Path]::GetTempPath()) ("dw-ocr-pack-stage-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Path $stage | Out-Null

$zip = $null
if (Test-Path $PackZip) {
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path $PackZip).Path)
  Write-Host ("Source pack zip: " + (Resolve-Path $PackZip).Path)
} elseif (-not $ModelDir) {
  throw "Neither dst\ocr-pack.zip nor -ModelDir found: model files have nowhere to come from"
}

function Resolve-ModelFile([string]$Name, [string]$Dest) {
  if ($zip) {
    # записи пака могут лежать с префиксом "ocr-pack/" — пробуем оба варианта
    $e = $zip.GetEntry($Name)
    if (-not $e) { $e = $zip.GetEntry("ocr-pack/" + $Name) }
    if (-not $e) { throw ("File '" + $Name + "' not found in pack zip") }
    [IO.Compression.ZipFileExtensions]::ExtractToFile($e, $Dest, $true)
    return
  }
  $p = Join-Path $ModelDir $Name
  if (-not (Test-Path $p)) { throw ("File '" + $Name + "' not found in -ModelDir") }
  Copy-Item $p $Dest -Force
}

try {
  $serverName = "llama-server.exe"
  # sidecar берём из -ServerExe (кэш dst\ocr-pack\llama-server.exe), иначе из zip/ModelDir
  if (Test-Path $ServerExe) {
    $serverDir = Split-Path (Resolve-Path $ServerExe).Path
    Copy-Item (Resolve-Path $ServerExe).Path (Join-Path $stage $serverName) -Force
    Write-Host ("Sidecar llama-server: " + (Resolve-Path $ServerExe).Path)
    # новые llama.cpp: llama-server.exe — стаб, кода в DLL рядом; без них sidecar не стартует
    $serverDlls = @("llama-server-impl.dll", "llama.dll", "llama-common.dll", "mtmd.dll", "ggml.dll", "ggml-base.dll", "ggml-cpu-x64.dll", "libomp.dll")
    foreach ($d in $serverDlls) {
      $dllSrc = Join-Path $serverDir $d
      if (Test-Path $dllSrc) { Copy-Item $dllSrc (Join-Path $stage $d) -Force }
      else { Write-Warning "Нет DLL sidecar: $dllSrc" }
    }
    # фирменные ресурсы установщика (тёмный стиль приложения): иконка + битмапы MUI
    $assets = Join-Path $PSScriptRoot "..\installer\assets"
    foreach ($a in @("icon.ico", "welcome.bmp", "header.bmp")) {
        $src = Join-Path $assets $a
        if ($a -eq "icon.ico") {
            # иконку берём из Tauri-иконок приложения
            $src = Join-Path $PSScriptRoot "..\src-tauri\icons\icon.ico"
        }
        if (Test-Path $src) {
            Copy-Item $src (Join-Path $stage $a) -Force
        } else {
            Write-Warning "Нет фирменного ресурса: $src"
        }
    }
  } else {
    Resolve-ModelFile $serverName (Join-Path $stage $serverName)
  }
  foreach ($m in $models) {
    Resolve-ModelFile (PropS $m "gguf") (Join-Path $stage (PropS $m "gguf"))
    $mp = PropS $m "mmproj"
    if ($mp) { Resolve-ModelFile $mp (Join-Path $stage $mp) }
  }

  # ── 3. SHA-256 всех файлов пака ──
  function Sha256([string]$Path) { (Get-FileHash -Algorithm SHA256 -Path $Path).Hash.ToLowerInvariant() }
  $serverSha = Sha256 (Join-Path $stage $serverName)
  # DLL sidecar входят в манифест (files[]/sha256[]) и ставятся до выбора модели
  $serverDlls = @("llama-server-impl.dll", "llama.dll", "llama-common.dll", "mtmd.dll", "ggml.dll", "ggml-base.dll", "ggml-cpu-x64.dll", "libomp.dll")
  $dllShas = @{}
  foreach ($d in $serverDlls) {
    $p = Join-Path $stage $d
    if (Test-Path $p) { $dllShas[$d] = Sha256 $p }
  }

  # ── 4. JSON-помощники: PACK.json — чисто ASCII (\uXXXX), чтобы NSIS FileWrite
  #      (ANSI-вывод) не исказил кириллицу; Rust serde_json читает \u штатно. ──
  function JsonStr([string]$s) {
    $b = New-Object System.Text.StringBuilder
    [void]$b.Append('"')
    foreach ($ch in $s.ToCharArray()) {
      $c = [int]$ch
      if ($ch -eq '"') { [void]$b.Append('\"') }
      elseif ($ch -eq '\') { [void]$b.Append('\\') }
      elseif ($c -lt 32) { [void]$b.Append(("\u{0:x4}" -f $c)) }
      elseif ($c -gt 126) { [void]$b.Append(("\u{0:x4}" -f $c)) }
      else { [void]$b.Append($ch) }
    }
    [void]$b.Append('"')
    $b.ToString()
  }
  function JsonArr([string[]]$Items) {
    if (-not $Items -or $Items.Count -eq 0) { return "[]" }
    ("[" + (($Items | ForEach-Object { JsonStr $_ }) -join ",") + "]")
  }

  # Экранирование NSIS-строк: $ → $$, " → $\"
  function NsEsc([string]$s) { $s.Replace('$', '$$').Replace('"', '$\"') }
  # Список пунктов «- …» с переносами NSIS ($\r$\n) — только для отображения на странице
  function Bullets([string[]]$Items) {
    if (-not $Items -or $Items.Count -eq 0) { return "-" }
    ("$\r$\n- " + (($Items | ForEach-Object { NsEsc $_ }) -join "$\r$\n- "))
  }

  # ── 5. сгенерировать installer\ocr-pack-models.nsh ──
  $sb = New-Object System.Text.StringBuilder
  [void]$sb.AppendLine("; GENERATED by scripts/build-ocr-pack.ps1 (packVersion $packVersion) - DO NOT EDIT.")
  [void]$sb.AppendLine("!define DWOCR_MCOUNT $($models.Count)")
  [void]$sb.AppendLine("!ifndef WS_GROUP")
  [void]$sb.AppendLine("!define WS_GROUP 0x00020000")
  [void]$sb.AppendLine("!endif")
  [void]$sb.AppendLine("Var hDwReq")
  [void]$sb.AppendLine("Var DwSel") # объявлять до функций ниже
  [void]$sb.AppendLine("Var hDwRec")

  for ($i = 0; $i -lt $models.Count; $i++) {
    $m = $models[$i]
    $id = PropS $m "id"
    $gguf = PropS $m "gguf"
    $mmproj = PropS $m "mmproj"
    $ram = ""
    if ((HasProp $m "ramGb") -and $null -ne $m.ramGb) { $ram = ([string]$m.ramGb).Replace(",", ".") }
    $name = PropS $m "name"
    $reqs = PropArr $m "requirements"
    $recs = PropArr $m "recommendations"
    if (-not $id -or -not $gguf) { throw ("model #${i}: id and gguf are required") }

    # файлы и суммы выбранной модели
    $files = New-Object System.Collections.Generic.List[string]
    $shas = New-Object System.Collections.Generic.List[string]
    $files.Add($serverName); $shas.Add($serverSha)
    foreach ($d in $serverDlls) {
      if ($dllShas[$d]) { $files.Add($d); $shas.Add($dllShas[$d]) }
    }
    $files.Add($gguf); $shas.Add((Sha256 (Join-Path $stage $gguf)))
    if ($mmproj) { $files.Add($mmproj); $shas.Add((Sha256 (Join-Path $stage $mmproj))) }

    # PACK.json v2 собирается вручную (ровно те поля, что читает parse_manifest):
    # packVersion, activeModel, models[{id,name,gguf,mmproj,ramGb,requirements,recommendations}], files[], sha256[]
    $entry = '{"id":' + (JsonStr $id) + ',"name":' + (JsonStr $name) + ',"gguf":' + (JsonStr $gguf)
    if ($mmproj) { $entry += ',"mmproj":' + (JsonStr $mmproj) }
    if ($ram) { $entry += ',"ramGb":' + $ram }
    $entry += ',"requirements":' + (JsonArr $reqs) + ',"recommendations":' + (JsonArr $recs) + '}'
    $packJson = '{"packVersion":' + (JsonStr $packVersion) + ',"activeModel":' + (JsonStr $id) + `
      ',"models":[' + $entry + ']' + `
      ',"files":' + (JsonArr $files.ToArray()) + ',"sha256":' + (JsonArr $shas.ToArray()) + '}'

    [void]$sb.AppendLine("Var hDwM$i")
    [void]$sb.AppendLine('!define DWOCR_M' + $i + '_ID "' + (NsEsc $id) + '"')
    [void]$sb.AppendLine('!define DWOCR_M' + $i + '_NAME "' + (NsEsc $name) + '"')
    [void]$sb.AppendLine('!define DWOCR_M' + $i + '_GGUF "' + (NsEsc $gguf) + '"')
    if ($mmproj) { [void]$sb.AppendLine('!define DWOCR_M' + $i + '_MMPROJ "' + (NsEsc $mmproj) + '"') }
    if ($ram) { [void]$sb.AppendLine('!define DWOCR_M' + $i + '_RAM "' + $ram + '"') }
    [void]$sb.AppendLine('!define DWOCR_M' + $i + '_REQ_DISP "' + (Bullets $reqs) + '"')
    [void]$sb.AppendLine('!define DWOCR_M' + $i + '_REC_DISP "' + (Bullets $recs) + '"')
    [void]$sb.AppendLine('!define DWOCR_M' + $i + '_PACK_JSON "' + (NsEsc $packJson) + '"')

    [void]$sb.AppendLine("Function DwOcrPick$i")
    [void]$sb.AppendLine('  StrCpy $DwSel "' + $i + '"')
    [void]$sb.AppendLine('  ${NSD_SetText} $hDwReq "${DWOCR_M' + $i + '_REQ_DISP}"')
    [void]$sb.AppendLine('  ${NSD_SetText} $hDwRec "${DWOCR_M' + $i + '_REC_DISP}"')
    [void]$sb.AppendLine("FunctionEnd")
  }

  # страница выбора модели
  [void]$sb.AppendLine("!macro DWOCR_MODEL_PAGE")
  [void]$sb.AppendLine('  !insertmacro MUI_HEADER_TEXT "' + (NsEsc $pageTitle) + '" "' + (NsEsc $pageSub) + '"')
  [void]$sb.AppendLine("  nsDialogs::Create 1018")
  [void]$sb.AppendLine("  Pop `$0")
  [void]$sb.AppendLine("  `${If} `$0 == error")
  [void]$sb.AppendLine("    Abort")
  [void]$sb.AppendLine("  `${EndIf}")
  [void]$sb.AppendLine('  ${NSD_CreateLabel} 0 0 100% 14u "' + (NsEsc $pageIntro) + '"')
  [void]$sb.AppendLine("  Pop `$0")
  $y = 18
  for ($i = 0; $i -lt $models.Count; $i++) {
    [void]$sb.AppendLine('  ${NSD_CreateRadioButton} 0 ' + $y + 'u 100% 12u "${DWOCR_M' + $i + '_NAME}"')
    [void]$sb.AppendLine("  Pop `$hDwM$i")
    if ($i -eq 0) { [void]$sb.AppendLine("  `${NSD_AddStyle} `$hDwM0 `${WS_GROUP}") }
    [void]$sb.AppendLine("  `${NSD_OnClick} `$hDwM$i DwOcrPick$i")
    $y += 14
  }
  $reqLabelY = $y + 2
  $reqTextY = $reqLabelY + 10
  $recLabelY = $reqTextY + 38
  $recTextY = $recLabelY + 10
  [void]$sb.AppendLine('  ${NSD_CreateLabel} 0 ' + $reqLabelY + 'u 100% 8u "' + (NsEsc $reqLabel) + '"')
  [void]$sb.AppendLine("  Pop `$0")
  [void]$sb.AppendLine('  ${NSD_CreateLabel} 0 ' + $reqTextY + 'u 100% 34u "${DWOCR_M0_REQ_DISP}"')
  [void]$sb.AppendLine("  Pop `$hDwReq")
  [void]$sb.AppendLine('  ${NSD_CreateLabel} 0 ' + $recLabelY + 'u 100% 8u "' + (NsEsc $recLabel) + '"')
  [void]$sb.AppendLine("  Pop `$0")
  [void]$sb.AppendLine('  ${NSD_CreateLabel} 0 ' + $recTextY + 'u 100% 34u "${DWOCR_M0_REC_DISP}"')
  [void]$sb.AppendLine("  Pop `$hDwRec")
  for ($i = 0; $i -lt $models.Count; $i++) {
    [void]$sb.AppendLine('  ${If} $DwSel == "' + $i + '"')
    [void]$sb.AppendLine("    `${NSD_Check} `$hDwM$i")
    [void]$sb.AppendLine("  `${EndIf}")
  }
  for ($i = 0; $i -lt $models.Count; $i++) {
    [void]$sb.AppendLine('  ${If} $DwSel == "' + $i + '"')
    [void]$sb.AppendLine('    ${NSD_SetText} $hDwReq "${DWOCR_M' + $i + '_REQ_DISP}"')
    [void]$sb.AppendLine('    ${NSD_SetText} $hDwRec "${DWOCR_M' + $i + '_REC_DISP}"')
    [void]$sb.AppendLine("  `${EndIf}")
  }
  [void]$sb.AppendLine("  nsDialogs::Show")
  [void]$sb.AppendLine("!macroend")

  # установка выбранной модели (File — команды компиляции: в инсталлятор пакуются
  # ВСЕ модели; извлекается по выбору). DLL sidecar ставятся безусловно ДО выбора.
  [void]$sb.AppendLine("!macro DWOCR_INSTALL_MODELS")
  foreach ($d in $serverDlls) {
    if ($dllShas[$d]) {
      [void]$sb.AppendLine('  File "/oname=' + $d + '" "${DWOCR_STAGE}\' + $d + '"')
    }
  }
  for ($i = 0; $i -lt $models.Count; $i++) {
    $gguf = (PropS $models[$i] "gguf").Replace("/", "\")
    $mmproj = (PropS $models[$i] "mmproj").Replace("/", "\")
    [void]$sb.AppendLine('  ${If} $DwSel == "' + $i + '"')
    [void]$sb.AppendLine('    File "/oname=' + $gguf + '" "${DWOCR_STAGE}\' + $gguf + '"')
    if ($mmproj) {
      [void]$sb.AppendLine('    File "/oname=' + $mmproj + '" "${DWOCR_STAGE}\' + $mmproj + '"')
    }
    [void]$sb.AppendLine('    FileOpen $1 "$DwPackDir\PACK.json" w')
    [void]$sb.AppendLine('    ${If} $1 != ""')
    [void]$sb.AppendLine('      FileWrite $1 "${DWOCR_M' + $i + '_PACK_JSON}"')
    [void]$sb.AppendLine("      FileClose `$1")
    [void]$sb.AppendLine("    `${EndIf}")
    [void]$sb.AppendLine("  `${EndIf}")
  }
  [void]$sb.AppendLine("!macroend")

  $installerDir = (Resolve-Path (Join-Path $PSScriptRoot "..\installer")).Path
  $nshPath = Join-Path $installerDir "ocr-pack-models.nsh"
  [IO.File]::WriteAllText($nshPath, $sb.ToString(), (New-Object System.Text.UTF8Encoding($true)))
  Write-Host ("Generated: " + $nshPath)

  # ── 6. скомпилировать установщик, если найден makensis ──
  if (-not $Makensis) {
    foreach ($c in @((Get-Command makensis -ErrorAction SilentlyContinue), "C:\Program Files (x86)\NSIS\makensis.exe", "C:\Program Files\NSIS\makensis.exe")) {
      if (-not $c) { continue }
      if ($c -is [string]) { if (Test-Path $c) { $Makensis = $c; break } }
      else { $Makensis = $c.Source; break }
    }
  }
  if (-not $Makensis) {
    Write-Warning ("makensis not found: nsh generated, files staged in " + $stage + ". Install NSIS 3 and rerun with -Makensis <path>.")
    $global:DWOcrKeepStage = $true
    exit 2
  }

  if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }
  $outExe = Join-Path (Resolve-Path $OutDir).Path ("DiskWarden-OCR-Pack-Setup-" + $packVersion + ".exe")
  $nsiFull = (Resolve-Path $Nsi).Path
  Write-Host ("Compiling: " + $Makensis)
  # ВАЖНО: пути без пробелов (dst и %TEMP% пользователя — ок); makensis /D значение
  # забирает до конца аргумента, кавычки в /D включать нельзя.
  & $Makensis /V2 ("/DDWOCR_OUT=" + $outExe) ("/DDWOCR_STAGE=" + $stage) $nsiFull
  if ($LASTEXITCODE -ne 0) { throw ("makensis failed with code " + $LASTEXITCODE) }
  Write-Host ("OK: " + $outExe)
  Get-Item $outExe | Format-List Name, Length
} finally {
  if ($zip) { $zip.Dispose() }
  if (-not $global:DWOcrKeepStage) {
    Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
  }
}
