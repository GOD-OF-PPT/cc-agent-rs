#!/usr/bin/env bash
set -euo pipefail

# CC-AGENT-RS Windows x64 (`x86_64-pc-windows-msvc`) Cross-Packager (runs on macOS)
# Produces:
#   - target/release/bundle/windows/CC-AGENT-RS-0.1.0-windows-x64/
#   - target/release/bundle/windows/CC-AGENT-RS-0.1.0-windows-x64-portable.zip
# Verifies:
#   - ZERO_BANNED_CRATES_PASS (no cmake / git2 / openssl-sys in Cargo.lock)
#   - SR-11 cc-client-wasm gzip < 409,600 bytes & ZERO_PROD_LEAK_PASS in apps/client/dist/
#   - Valid PE32+ x86-64 MS Windows headers for cc-desktop.exe, cc-daemon.exe, cc-relay.exe
#   - Clean Windows .zip archive with CRLF .bat launchers and zero __MACOSX metadata

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

# 1. Ensure rustup toolchain (~/.cargo/bin) precedes Homebrew rustc
if [[ -x "${HOME}/.cargo/bin/cargo" && -x "${HOME}/.cargo/bin/rustup" ]]; then
  export PATH="${HOME}/.cargo/bin:${PATH}"
fi

# 2. Prepend local cargo-xwin tool directory (untracked under target/)
XWIN_TOOLS_DIR="${ROOT_DIR}/target/tools/cargo-xwin"
export PATH="${XWIN_TOOLS_DIR}:${PATH}"

# 3. Prepend Homebrew LLVM (clang-cl, llvm-lib, llvm-rc, llvm-mt)
for llvm_candidate in \
  "/usr/local/opt/llvm@21/bin" \
  "/opt/homebrew/opt/llvm@21/bin" \
  "/opt/homebrew/opt/llvm/bin" \
  "/usr/local/opt/llvm/bin"; do
  if [[ -d "${llvm_candidate}" ]]; then
    export PATH="${llvm_candidate}:${PATH}"
    break
  fi
done

# 4. Provide an `lld-link` wrapper backed by rustup's bundled `rust-lld`
# Note: rustup's `bin/gcc-ld/lld-link` wrapper prepends `-flavor link` unconditionally,
# which breaks when rustc itself passes `-flavor link`. Wrapping `rust-lld` directly
# handles both `-flavor link ...` and bare `lld-link ...` invocations cleanly.
RUSTC_SYSROOT="$(rustc --print sysroot)"
RUSTC_HOST="$(rustc -vV | awk '/^host:/ {print $2}')"
RUST_LLD_BIN="${RUSTC_SYSROOT}/lib/rustlib/${RUSTC_HOST}/bin/rust-lld"
if [[ -x "${RUST_LLD_BIN}" ]]; then
  mkdir -p "${XWIN_TOOLS_DIR}"
  cat > "${XWIN_TOOLS_DIR}/lld-link" <<EOF
#!/usr/bin/env bash
if [[ "\${1:-}" == "-flavor" ]]; then
  exec "${RUST_LLD_BIN}" "\$@"
else
  exec "${RUST_LLD_BIN}" -flavor link "\$@"
fi
EOF
  chmod 755 "${XWIN_TOOLS_DIR}/lld-link"
fi

export CARGO_INCREMENTAL=0
export XWIN_CACHE_DIR="${ROOT_DIR}/target/xwin-cache"

APP_NAME="CC-AGENT-RS"
APP_VERSION="0.1.0"
TARGET_TRIPLE="x86_64-pc-windows-msvc"
CARGO_XWIN_VERSION="0.25.0"
BUNDLE_ROOT="${ROOT_DIR}/target/release/bundle"
WINDOWS_BUNDLE_DIR="${BUNDLE_ROOT}/windows"
PACKAGE_DIR_NAME="${APP_NAME}-${APP_VERSION}-windows-x64"
PACKAGE_DIR="${WINDOWS_BUNDLE_DIR}/${PACKAGE_DIR_NAME}"
ZIP_PATH="${WINDOWS_BUNDLE_DIR}/${PACKAGE_DIR_NAME}-portable.zip"

write_crlf() {
  local dest="$1"
  awk '{ sub(/\r$/, ""); printf "%s\r\n", $0 }' > "${dest}"
}

echo "==> [1/6] Verifying Cargo.lock zero-banned-crates gate..."
if rg -n '^name = "(cmake|git2|openssl-sys)"$' Cargo.lock >/dev/null; then
  echo "ERROR: Banned crate detected in Cargo.lock" >&2
  exit 1
fi
echo "ZERO_BANNED_CRATES_PASS"

echo "==> [2/6] Verifying Windows cross-compilation toolchain (${TARGET_TRIPLE})..."
if ! rustup target list --installed | grep -qx "${TARGET_TRIPLE}"; then
  echo "Installing rustup target ${TARGET_TRIPLE}..."
  rustup target add "${TARGET_TRIPLE}"
fi

if ! command -v cargo-xwin >/dev/null 2>&1; then
  echo "Downloading prebuilt cargo-xwin v${CARGO_XWIN_VERSION} into ${XWIN_TOOLS_DIR}..."
  mkdir -p "${XWIN_TOOLS_DIR}"
  XWIN_TARBALL="${XWIN_TOOLS_DIR}/cargo-xwin-v${CARGO_XWIN_VERSION}.tar.gz"
  curl -fSL \
    "https://github.com/rust-cross/cargo-xwin/releases/download/v${CARGO_XWIN_VERSION}/cargo-xwin-v${CARGO_XWIN_VERSION}.universal2-apple-darwin.tar.gz" \
    -o "${XWIN_TARBALL}"
  tar -xzf "${XWIN_TARBALL}" -C "${XWIN_TOOLS_DIR}"
  rm -f "${XWIN_TARBALL}"
  chmod 755 "${XWIN_TOOLS_DIR}/cargo-xwin"
fi

for required_tool in cargo-xwin clang-cl llvm-lib llvm-rc lld-link; do
  if ! command -v "${required_tool}" >/dev/null 2>&1; then
    echo "ERROR: Missing required cross-build tool '${required_tool}' on PATH" >&2
    exit 1
  fi
done
echo "WINDOWS_TOOLCHAIN_READY cargo-xwin=$(cargo-xwin --version) llvm-rc=$(command -v llvm-rc) lld-link=$(command -v lld-link)"

echo "==> [3/6] Building production frontend & cc-client-wasm (SR-11)..."
npm --prefix apps/client run build

if rg -n "PrimitivesLab|FixtureBridge|ScriptedMock|__CC_WASM_MODULE_LOADER__|__CC_FORCE_PWA_WASM_BOOTSTRAP__|s37_local_daemon" apps/client/dist/ >/dev/null; then
  echo "ERROR: Dev/fixture symbol leaked into apps/client/dist/" >&2
  exit 1
fi
echo "ZERO_PROD_LEAK_PASS"

echo "==> [4/6] Cross-compiling Release Windows x64 binaries (cc-daemon, cc-relay, cc-desktop)..."
cargo xwin build --release --target "${TARGET_TRIPLE}" -p cc-daemon -p cc-relay -p cc-desktop

echo "==> [5/6] Assembling ${PACKAGE_DIR}..."
rm -rf "${PACKAGE_DIR}"
mkdir -p "${PACKAGE_DIR}/icons" "${PACKAGE_DIR}/pwa"

BIN_SRC_DIR="${ROOT_DIR}/target/${TARGET_TRIPLE}/release"
cp "${BIN_SRC_DIR}/cc-desktop.exe" "${PACKAGE_DIR}/cc-desktop.exe"
cp "${BIN_SRC_DIR}/cc-daemon.exe" "${PACKAGE_DIR}/cc-daemon.exe"
cp "${BIN_SRC_DIR}/cc-relay.exe" "${PACKAGE_DIR}/cc-relay.exe"
cp "${ROOT_DIR}/apps/client/src-tauri/icons/icon.ico" "${PACKAGE_DIR}/icons/icon.ico"
cp -R "${ROOT_DIR}/apps/client/dist/." "${PACKAGE_DIR}/pwa/"

write_crlf "${PACKAGE_DIR}/start-cc-agent.bat" <<'EOF'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
set "APP_DIR=%~dp0"
set "DATA_DIR=%USERPROFILE%\.cc-agent-rs"
set "LOG_DIR=%DATA_DIR%\logs"

set "WV2_FOUND=0"
reg query "HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" /v pv >nul 2>&1 && set "WV2_FOUND=1"
reg query "HKLM\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" /v pv >nul 2>&1 && set "WV2_FOUND=1"
reg query "HKCU\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" /v pv >nul 2>&1 && set "WV2_FOUND=1"

if "%WV2_FOUND%"=="0" (
  echo [WARN] Microsoft Edge WebView2 Runtime was not detected in the registry.
  echo [WARN] Windows 11 includes WebView2 by default; on Windows 10 please install:
  echo        https://go.microsoft.com/fwlink/p/?LinkId=2124703
  echo.
)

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
EOF

write_crlf "${PACKAGE_DIR}/pair-remote-device.bat" <<'EOF'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
set "APP_DIR=%~dp0"
echo === CC-AGENT-RS Remote Device Pairing (Windows Host) ===
echo.
"%APP_DIR%cc-daemon.exe" pair
echo.
pause
endlocal
EOF

write_crlf "${PACKAGE_DIR}/start-lan-pwa-relay.bat" <<'EOF'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
set "APP_DIR=%~dp0"
echo === CC-AGENT-RS LAN PWA & Zero-Knowledge Relay (0.0.0.0:9787) ===
echo Open http://^<LAN-IPv4^>:9787 on your iPhone/iPad Safari (same Wi-Fi):
echo.
ipconfig | findstr /I "IPv4"
echo.
echo Press Ctrl+C to stop cc-relay.exe.
echo.
"%APP_DIR%cc-relay.exe" --listen 0.0.0.0:9787 --pwa-dir "%APP_DIR%pwa"
echo.
pause
endlocal
EOF

write_crlf "${PACKAGE_DIR}/self-check-windows.bat" <<'EOF'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
set "APP_DIR=%~dp0"
echo === [1/2] cc-desktop.exe --self-check (SR-10 Idle RSS ^< 80 MiB) ===
"%APP_DIR%cc-desktop.exe" --self-check | more
echo.
echo === [2/2] cc-daemon.exe doctor ===
"%APP_DIR%cc-daemon.exe" doctor
echo.
pause
endlocal
EOF

write_crlf "${PACKAGE_DIR}/stop-cc-agent.bat" <<'EOF'
@echo off
setlocal EnableExtensions
chcp 65001 >nul
echo Stopping CC-AGENT-RS processes...
taskkill /IM cc-desktop.exe /F >nul 2>&1
taskkill /IM cc-daemon.exe /F >nul 2>&1
taskkill /IM cc-relay.exe /F >nul 2>&1
echo Done.
endlocal
EOF

write_crlf "${PACKAGE_DIR}/install-windows.ps1" <<'EOF'
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\CC-AGENT-RS"),
    [switch]$InstallDaemonService
)

$ErrorActionPreference = "Stop"
$SourceDir = Split-Path -Parent $MyInvocation.MyCommand.Path

Write-Host "==> Installing CC-AGENT-RS to $InstallDir ..."
New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null

Get-ChildItem -Path $SourceDir -Force | ForEach-Object {
    $dest = Join-Path $InstallDir $_.Name
    Copy-Item -Path $_.FullName -Destination $dest -Recurse -Force
}

Write-Host "==> Clearing SmartScreen Zone.Identifier flags (Unblock-File)..."
Get-ChildItem -Path $InstallDir -Recurse -File | ForEach-Object {
    try { Unblock-File -Path $_.FullName -ErrorAction SilentlyContinue } catch {}
}

$WshShell = New-Object -ComObject WScript.Shell
$TargetBat = Join-Path $InstallDir "start-cc-agent.bat"
$IconPath = Join-Path $InstallDir "icons\icon.ico"

$DesktopLink = Join-Path ([Environment]::GetFolderPath("Desktop")) "CC-AGENT-RS.lnk"
$ShortcutDesktop = $WshShell.CreateShortcut($DesktopLink)
$ShortcutDesktop.TargetPath = $TargetBat
$ShortcutDesktop.WorkingDirectory = $InstallDir
$ShortcutDesktop.IconLocation = $IconPath
$ShortcutDesktop.WindowStyle = 7
$ShortcutDesktop.Description = "CC-AGENT-RS Native Desktop + Local Host Daemon"
$ShortcutDesktop.Save()

$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\CC-AGENT-RS"
New-Item -ItemType Directory -Path $StartMenuDir -Force | Out-Null
$StartMenuLink = Join-Path $StartMenuDir "CC-AGENT-RS.lnk"
$ShortcutMenu = $WshShell.CreateShortcut($StartMenuLink)
$ShortcutMenu.TargetPath = $TargetBat
$ShortcutMenu.WorkingDirectory = $InstallDir
$ShortcutMenu.IconLocation = $IconPath
$ShortcutMenu.WindowStyle = 7
$ShortcutMenu.Description = "CC-AGENT-RS Native Desktop + Local Host Daemon"
$ShortcutMenu.Save()

if ($InstallDaemonService) {
    Write-Host "==> Registering Windows logon daemon task (CCAgentRsDaemon)..."
    & (Join-Path $InstallDir "cc-daemon.exe") service install
}

Write-Host ""
Write-Host "Installation complete!"
Write-Host "  Directory : $InstallDir"
Write-Host "  Shortcut  : $DesktopLink"
Write-Host "  Data Dir  : $(Join-Path $env:USERPROFILE '.cc-agent-rs') (D2-01 isolated)"
EOF

write_crlf "${PACKAGE_DIR}/README-WINDOWS.txt" <<'EOF'
CC-AGENT-RS 0.1.0 — Windows 10/11 x64 测试包使用指南
==================================================

一、文件清单
------------
- cc-desktop.exe          : 原生 Tauri v2 / WebView2 桌面端（内嵌前端与 WASM，支持系统托盘与独立审批悬浮窗）
- cc-daemon.exe           : Windows 宿主机守护进程（Named Pipe \\.\pipe\cc-agent-rs、ConPTY、Win32 Job Object）
- cc-relay.exe            : 零知识 E2EE 中继 + 局域网 PWA 静态服务
- pwa\                    : 生产构建的移动端 / 浏览器端 PWA 静态资源包
- start-cc-agent.bat      : 一键后台启动 cc-daemon.exe 并打开 cc-desktop.exe（推荐入口）
- self-check-windows.bat  : 执行桌面端 SR-10 内存自检（< 80 MiB）+ 宿主机 CLI 体检（doctor）
- pair-remote-device.bat  : 生成远程设备配对码（供 iPhone / Mac 远程配对本 Windows 宿主机）
- start-lan-pwa-relay.bat : 在局域网 9787 端口启动 PWA + Relay，方便手机同 Wi-Fi 实机联调
- stop-cc-agent.bat       : 一键安全停止所有 CC-AGENT-RS 进程
- install-windows.ps1     : 可选免管理员安装脚本（安装到 %LOCALAPPDATA%\Programs\CC-AGENT-RS 并创建桌面与开始菜单图标）

二、快速开始（绿色免安装 & 自动联通旧版数据）
------------------------------------------
1. 如之前已运行过旧版本压缩包，请先双击 `stop-cc-agent.bat` 退出后台旧进程，再解压覆盖到目录（例如 D:\CC-AGENT-RS\）。
2. 如 Windows 弹出 SmartScreen 提示，可右键「install-windows.ps1」使用 PowerShell 运行（自动解除拦截并建快捷方式），
   或在 PowerShell 中对解压目录执行：
     Get-ChildItem -Recurse | Unblock-File
3. **直接双击 `cc-desktop.exe`**（或 `start-cc-agent.bat`）：
   - 桌面端会自动在后台静默拉起同目录的 `cc-daemon.exe`（日志位于 `%USERPROFILE%\.cc-agent-rs\logs\daemon.log`）；
   - 自动通过 Named Pipe（`\\.\pipe\cc-agent-rs`）免配对直连本机宿主机，直接进入工作台（不再弹出手动配对弹窗）；
   - 启动时自动以 **100% 严格只读模式** 扫描 `%USERPROFILE%\.cc-agent`（JSON 配置、SQLite 数据快照、Git Worktree）以及本机 Claude Code / Codex / Factory Droid / AGY 历史会话日志，将已有项目与近期未锁定的 CLI 历史对话自动同步到工作台，绝不修改旧版 `.cc-agent` 目录。

三、推荐测试项
--------------
1. 环境与内存自检：双击 `self-check-windows.bat`，确认：
   - `cc-desktop.exe --self-check` 输出 `"ok":true` 且 `idleRssBytes < 83886080`（80 MiB）；
   - `cc-daemon.exe doctor` 正确识别本机已安装的 `git`、`gh`、`claude`、`codex`、`agy`、`droid`（自动匹配 `.exe`/`.cmd`）。
2. 项目注册与任务执行：点击「添加项目」可使用 Windows 原生目录选择器（浏览本地 Git 仓库），创建任务并验证流式输出、审批、Diff、PTY 终端与自优化控制台。
3. 局域网 iPhone PWA 联调：
   - 双击 `start-lan-pwa-relay.bat`（首次启动若 Windows 防火墙弹窗，请勾选「专用网络」放行）；
   - 在 iPhone Safari 打开 `http://<Windows局域网IP>:9787`；
   - 运行 `pair-remote-device.bat` 获取配对链接/短码，在手机端输入配对即可端到端加密控制本 Windows 宿主机。

四、数据目录与清理卸载（D2-01 物理隔离）
--------------------------------------
- 所有 v2 运行数据严格隔离在 `%USERPROFILE%\.cc-agent-rs\`，绝不触碰旧版 `%USERPROFILE%\.cc-agent\`。
- 停止运行：双击 `stop-cc-agent.bat`。
- 如曾安装自启服务，可运行 `cc-daemon.exe service uninstall` 卸载 `CCAgentRsDaemon` 计划任务。
EOF

echo "==> [6/6] Verifying PE32+ x86-64 binaries and creating ${ZIP_PATH}..."
for exe_name in cc-desktop.exe cc-daemon.exe cc-relay.exe; do
  EXE_PATH="${PACKAGE_DIR}/${exe_name}"
  FILE_INFO="$(file -b "${EXE_PATH}")"
  echo "  ${exe_name}: ${FILE_INFO}"
  if [[ "${FILE_INFO}" != *"PE32+ executable"* || "${FILE_INFO}" != *"x86-64"* || "${FILE_INFO}" != *"MS Windows"* ]]; then
    echo "ERROR: ${exe_name} is not a valid PE32+ x86-64 Windows executable: ${FILE_INFO}" >&2
    exit 1
  fi
done

rm -f "${ZIP_PATH}"
(
  cd "${WINDOWS_BUNDLE_DIR}"
  /usr/bin/zip -qry -X "${ZIP_PATH}" "${PACKAGE_DIR_NAME}"
)

if /usr/bin/unzip -l "${ZIP_PATH}" | grep -q "__MACOSX"; then
  echo "ERROR: Unexpected __MACOSX metadata found in ${ZIP_PATH}" >&2
  exit 1
fi

DIR_SIZE="$(du -sh "${PACKAGE_DIR}" | awk '{print $1}')"
ZIP_SIZE="$(du -sh "${ZIP_PATH}" | awk '{print $1}')"
echo "WINDOWS_PACKAGING_COMPLETE dir=${PACKAGE_DIR} (${DIR_SIZE}) zip=${ZIP_PATH} (${ZIP_SIZE})"
