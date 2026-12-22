# Build the DiskWarden Service installer (headless/no-GUI build + web UI + NSIS).
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-service-installer.ps1 [-NoSign]
param([switch]$NoSign)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$conf = Get-Content (Join-Path $root 'src-tauri\tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$ver = [string]$conf.version

$outDir = Join-Path $root 'out'
if (-not (Test-Path (Join-Path $outDir 'index.html'))) {
    throw "out\index.html not found: build the frontend first (npx next build --webpack)."
}
$nsis = Join-Path $env:LOCALAPPDATA 'tauri\NSIS\makensis.exe'
if (-not (Test-Path $nsis)) {
    throw "makensis not found: $nsis"
}
$dst = Join-Path $root 'dst'
if (-not (Test-Path $dst)) { New-Item -ItemType Directory -Path $dst | Out-Null }
$outExe = Join-Path $dst "DiskWarden-Service-Setup-$ver.exe"

$relDir = Join-Path $root 'src-tauri\target\release'
$guiExe = Join-Path $relDir 'diskwarden.exe'
$backup = Join-Path $env:TEMP 'dw-gui-exe-backup.exe'
$hadGui = Test-Path $guiExe
if ($hadGui) { Copy-Item -Force $guiExe $backup }

# signtool: only x64 subdirectories of installed Windows SDK versions
function Find-SignTool {
    $base = 'C:\Program Files (x86)\Windows Kits\10\bin'
    if (-not (Test-Path $base)) { return $null }
    foreach ($d in Get-ChildItem -Directory $base -ErrorAction SilentlyContinue) {
        $p = Join-Path $d.FullName 'x64\signtool.exe'
        if (Test-Path $p) { return $p }
    }
    return $null
}
function Sign-File([string]$path) {
    if ($NoSign) { return }
    $st = Find-SignTool
    if (-not $st) { throw "signtool.exe not found (Windows SDK x64). Re-run with -NoSign to skip signing." }
    & $st sign /fd SHA256 /n 'SuzucaRU' /tr http://timestamp.digicert.com /td SHA256 $path
    if ($LASTEXITCODE -ne 0) { throw "signtool sign failed: $path" }
    & $st verify /pa /q $path
    if ($LASTEXITCODE -ne 0) { throw "signature verification failed: $path" }
}

$stage = Join-Path $env:TEMP 'dw-service-stage'
try {
    Push-Location (Join-Path $root 'src-tauri')
    try {
        & cargo build --release --no-default-features --bin diskwarden
        if ($LASTEXITCODE -ne 0) { throw 'cargo build --release --no-default-features failed' }
    } finally {
        Pop-Location
    }
    $svcExeBuilt = Join-Path $relDir 'diskwarden.exe'
    if (-not (Test-Path $svcExeBuilt)) { throw "service exe not found: $svcExeBuilt" }

    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    $stageExe = Join-Path $stage 'diskwarden.exe'
    $stageUi = Join-Path $stage 'ui-src'
    $stageOut = Join-Path $stage 'service-setup.exe'
    Copy-Item -Force $svcExeBuilt $stageExe
    Copy-Item -Recurse -Force $outDir $stageUi

    # sign the service exe before NSIS embeds it (unless -NoSign)
    Sign-File $stageExe

    $nsi = Join-Path $root 'installer\DiskWardenService.nsi'
    $assetsDir = Join-Path $root 'installer\assets'
    & $nsis /V2 "/DDWVER=$ver" "/DDW_OUT=$stageOut" "/DDW_EXE=$stageExe" "/DDW_UI=$stageUi" "/DDW_ASSETS=$assetsDir" $nsi
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $stageOut)) { throw 'makensis failed' }

    Sign-File $stageOut
    Copy-Item -Force $stageOut $outExe
    Write-Output "Service installer: $outExe"
} finally {
    if ($hadGui -and (Test-Path $backup)) {
        Copy-Item -Force $backup $guiExe
    } elseif (-not $hadGui -and (Test-Path $guiExe)) {
        Remove-Item -Force $guiExe -ErrorAction SilentlyContinue
    }
    if (Test-Path $backup) { Remove-Item -Force $backup -ErrorAction SilentlyContinue }
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue }
}
