#Requires -Version 5.1
<#
.SYNOPSIS
    Native Windows x64 Release Packager for CC-AGENT-RS.
.DESCRIPTION
    Builds production frontend + cc-client-wasm, compiles native Windows Release binaries
    (cc-desktop.exe, cc-daemon.exe, cc-relay.exe), runs SR-10 --self-check (< 80 MiB RSS),
    and packages target\release\bundle\windows\CC-AGENT-RS-0.1.0-windows-x64-portable.zip.
#>

$ErrorActionPreference = "Stop"
$RootDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $RootDir

$env:CARGO_INCREMENTAL = "0"
$AppName = "CC-AGENT-RS"
$AppVersion = "0.1.0"
$BundleDir = Join-Path $RootDir "target\release\bundle\windows"
$PackageName = "$AppName-$AppVersion-windows-x64"
$PackageDir = Join-Path $BundleDir $PackageName
$ZipPath = Join-Path $BundleDir "$PackageName-portable.zip"

Write-Host "==> [1/6] Verifying Cargo.lock zero-banned-crates gate..."
$Banned = Select-String -Path (Join-Path $RootDir "Cargo.lock") -Pattern '^name = "(cmake|git2|openssl-sys)"$'
if ($Banned) {
    throw "ERROR: Banned crate detected in Cargo.lock"
}
Write-Host "ZERO_BANNED_CRATES_PASS"

Write-Host "==> [2/6] Building production frontend & cc-client-wasm (SR-11)..."
& npm --prefix apps/client run build
if ($LASTEXITCODE -ne 0) { throw "npm build failed with exit code $LASTEXITCODE" }

$LeakMatches = Get-ChildItem -Path (Join-Path $RootDir "apps\client\dist") -Recurse -File |
    Select-String -Pattern "PrimitivesLab|FixtureBridge|ScriptedMock|__CC_WASM_MODULE_LOADER__|__CC_FORCE_PWA_WASM_BOOTSTRAP__|s37_local_daemon"
if ($LeakMatches) {
    throw "ERROR: Dev/fixture symbol leaked into apps/client/dist/"
}
Write-Host "ZERO_PROD_LEAK_PASS"

Write-Host "==> [3/6] Compiling Release Windows binaries (cc-daemon, cc-relay, cc-desktop)..."
& cargo build --release -p cc-daemon -p cc-relay -p cc-desktop
if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }

Write-Host "==> [4/6] Running native SR-10 cc-desktop.exe --self-check..."
$DesktopExe = Join-Path $RootDir "target\release\cc-desktop.exe"
$SelfCheckRaw = (& $DesktopExe --self-check | Out-String).Trim()
if ($LASTEXITCODE -ne 0) { throw "cc-desktop.exe --self-check exited with $LASTEXITCODE ($SelfCheckRaw)" }
Write-Host "SELF_CHECK_JSON=$SelfCheckRaw"
$Report = $SelfCheckRaw | ConvertFrom-Json
if (-not $Report.ok -or -not $Report.syntaxWarmed -or $Report.idleRssBytes -le 0 -or $Report.idleRssBytes -ge 83886080) {
    throw "SR-10 --self-check failed: $SelfCheckRaw"
}
Write-Host "SR10_SELF_CHECK_PASS idleRssBytes=$($Report.idleRssBytes) (< $($Report.rssLimitBytes))"

Write-Host "==> [5/6] Assembling $PackageDir ..."
if (Test-Path $PackageDir) { Remove-Item -Path $PackageDir -Recurse -Force }
New-Item -ItemType Directory -Path (Join-Path $PackageDir "icons") -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $PackageDir "pwa") -Force | Out-Null

Copy-Item (Join-Path $RootDir "target\release\cc-desktop.exe") (Join-Path $PackageDir "cc-desktop.exe") -Force
Copy-Item (Join-Path $RootDir "target\release\cc-daemon.exe") (Join-Path $PackageDir "cc-daemon.exe") -Force
Copy-Item (Join-Path $RootDir "target\release\cc-relay.exe") (Join-Path $PackageDir "cc-relay.exe") -Force
Copy-Item (Join-Path $RootDir "apps\client\src-tauri\icons\icon.ico") (Join-Path $PackageDir "icons\icon.ico") -Force
Copy-Item (Join-Path $RootDir "apps\client\dist\*") (Join-Path $PackageDir "pwa") -Recurse -Force

$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
function Write-CrLfFile([string]$Path, [string]$Text) {
    $Normalized = ($Text -replace "`r`n", "`n" -replace "`r", "`n") -replace "`n", "`r`n"
    [System.IO.File]::WriteAllText($Path, $Normalized, $Utf8NoBom)
}

Write-CrLfFile (Join-Path $PackageDir "start-cc-agent.bat") @'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
set "APP_DIR=%~dp0"
set "DATA_DIR=%USERPROFILE%\.cc-agent-rs"
set "LOG_DIR=%DATA_DIR%\logs"

if not exist "%LOG_DIR%" mkdir "%LOG_DIR%" >nul 2>&1

set "DAEMON_RUNNING=0"
for /f "tokens=1 delims=," %%A in ('tasklist /FI "IMAGENAME eq cc-daemon.exe" /FO CSV /NH 2^>nul') do (
  if /I "%%~A"=="cc-daemon.exe" set "DAEMON_RUNNING=1"
)

if "%DAEMON_RUNNING%"=="0" (
  echo Starting cc-daemon.exe in background...
  powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command ^
    "$exe = Join-Path $env:APP_DIR 'cc-daemon.exe'; $out = Join-Path $env:LOG_DIR 'daemon.log'; $err = Join-Path $env:LOG_DIR 'daemon.err.log'; Start-Process -FilePath $exe -ArgumentList @('run', '--auto-sync-local') -WorkingDirectory $env:APP_DIR -WindowStyle Hidden -RedirectStandardOutput $out -RedirectStandardError $err"
  timeout /t 1 /nobreak >nul
)

start "" "%APP_DIR%cc-desktop.exe"
endlocal
'@

Write-CrLfFile (Join-Path $PackageDir "pair-remote-device.bat") @'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
set "APP_DIR=%~dp0"
"%APP_DIR%cc-daemon.exe" pair
echo.
pause
endlocal
'@

Write-CrLfFile (Join-Path $PackageDir "start-lan-pwa-relay.bat") @'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
set "APP_DIR=%~dp0"
ipconfig | findstr /I "IPv4"
echo.
"%APP_DIR%cc-relay.exe" --listen 0.0.0.0:9787 --pwa-dir "%APP_DIR%pwa"
echo.
pause
endlocal
'@

Write-CrLfFile (Join-Path $PackageDir "self-check-windows.bat") @'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
set "APP_DIR=%~dp0"
echo === [1/2] cc-desktop.exe --self-check ===
"%APP_DIR%cc-desktop.exe" --self-check | more
echo.
echo === [2/2] cc-daemon.exe doctor ===
"%APP_DIR%cc-daemon.exe" doctor
echo.
pause
endlocal
'@

Write-CrLfFile (Join-Path $PackageDir "stop-cc-agent.bat") @'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
taskkill /IM cc-desktop.exe /F >nul 2>&1
taskkill /IM cc-daemon.exe /F >nul 2>&1
taskkill /IM cc-relay.exe /F >nul 2>&1
echo Done.
endlocal
'@

Write-Host "==> [6/6] Creating $ZipPath ..."
if (Test-Path $ZipPath) { Remove-Item -Path $ZipPath -Force }
Compress-Archive -Path $PackageDir -DestinationPath $ZipPath -CompressionLevel Optimal
$ZipMb = [Math]::Round((Get-Item $ZipPath).Length / 1MB, 2)
Write-Host "WINDOWS_PACKAGING_COMPLETE dir=$PackageDir zip=$ZipPath (${ZipMb} MiB)"
