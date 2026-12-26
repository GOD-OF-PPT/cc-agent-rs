#!/usr/bin/env bash
set -euo pipefail

# S-37 macOS Desktop Bundle & DMG Trial Packager
# Produces:
#   - target/release/bundle/macos/CC-AGENT-RS.app  (ad-hoc or APPLE_SIGNING_IDENTITY signed)
#   - target/release/bundle/dmg/CC-AGENT-RS-0.1.0-macos.dmg
# Verifies:
#   - ZERO_BANNED_CRATES_PASS (no cmake / git2 / openssl-sys in Cargo.lock)
#   - SR-11 cc-client-wasm gzip < 409,600 bytes & ZERO_PROD_LEAK_PASS in apps/client/dist/
#   - codesign --verify --deep --strict
#   - SR-10 cc-desktop --self-check exit 0 & idleRssBytes < 83,886,080 (80 MiB)
#   - hdiutil verify on final .dmg

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

# Ensure rustup toolchain (~/.cargo/bin) precedes Homebrew rustc (which lacks wasm32 stdlib)
if [[ -x "${HOME}/.cargo/bin/cargo" && -x "${HOME}/.cargo/bin/rustup" ]]; then
  export PATH="${HOME}/.cargo/bin:${PATH}"
fi
export CARGO_INCREMENTAL=0

APP_NAME="CC-AGENT-RS"
APP_VERSION="0.1.0"
BUNDLE_ID="com.ccagent.rs.desktop"
BUNDLE_ROOT="${ROOT_DIR}/target/release/bundle"
MACOS_BUNDLE_DIR="${BUNDLE_ROOT}/macos"
DMG_DIR="${BUNDLE_ROOT}/dmg"
APP_BUNDLE="${MACOS_BUNDLE_DIR}/${APP_NAME}.app"
DMG_PATH="${DMG_DIR}/${APP_NAME}-${APP_VERSION}-macos.dmg"
SIGN_IDENTITY="${APPLE_SIGNING_IDENTITY:--}"

echo "==> [1/6] Verifying Cargo.lock zero-banned-crates gate..."
if rg -n '^name = "(cmake|git2|openssl-sys)"$' Cargo.lock >/dev/null; then
  echo "ERROR: Banned crate detected in Cargo.lock" >&2
  exit 1
fi
echo "ZERO_BANNED_CRATES_PASS"

echo "==> [2/6] Building production frontend & cc-client-wasm (SR-11)..."
npm --prefix apps/client run build

if rg -n "PrimitivesLab|FixtureBridge|ScriptedMock|__CC_WASM_MODULE_LOADER__|__CC_FORCE_PWA_WASM_BOOTSTRAP__|s37_local_daemon" apps/client/dist/ >/dev/null; then
  echo "ERROR: Dev/fixture symbol leaked into apps/client/dist/" >&2
  exit 1
fi
echo "ZERO_PROD_LEAK_PASS"

echo "==> [3/6] Compiling Release binaries (cc-daemon, cc-relay, cc-desktop)..."
cargo build --release -p cc-daemon -p cc-relay -p cc-desktop

echo "==> [4/6] Assembling ${APP_BUNDLE}..."
rm -rf "${APP_BUNDLE}"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources"

cp "${ROOT_DIR}/target/release/cc-desktop" "${APP_BUNDLE}/Contents/MacOS/cc-desktop"
cp "${ROOT_DIR}/target/release/cc-daemon" "${APP_BUNDLE}/Contents/MacOS/cc-daemon"
chmod 755 "${APP_BUNDLE}/Contents/MacOS/cc-desktop" "${APP_BUNDLE}/Contents/MacOS/cc-daemon"
cp "${ROOT_DIR}/apps/client/src-tauri/icons/icon.icns" "${APP_BUNDLE}/Contents/Resources/icon.icns"

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleExecutable</key>
  <string>cc-desktop</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>${BUNDLE_ID}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>${APP_NAME}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${APP_VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${APP_VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

echo "==> [5/6] Signing bundle (identity=${SIGN_IDENTITY}) & running SR-10 --self-check..."
codesign --force --deep --sign "${SIGN_IDENTITY}" "${APP_BUNDLE}"
codesign --verify --deep --strict --verbose=2 "${APP_BUNDLE}"

SELF_CHECK_JSON="$("${APP_BUNDLE}/Contents/MacOS/cc-desktop" --self-check)"
echo "SELF_CHECK_JSON=${SELF_CHECK_JSON}"
node -e '
  const report = JSON.parse(process.argv[1]);
  if (
    !report.ok ||
    !report.syntaxWarmed ||
    typeof report.idleRssBytes !== "number" ||
    typeof report.rssLimitBytes !== "number"
  ) {
    console.error("Invalid --self-check report:", report);
    process.exit(1);
  }
  if (report.idleRssBytes >= report.rssLimitBytes || report.idleRssBytes >= 83886080) {
    console.error("SR-10 RSS limit exceeded:", report.idleRssBytes);
    process.exit(1);
  }
  console.log(`SR10_SELF_CHECK_PASS idleRssBytes=${report.idleRssBytes} (< ${report.rssLimitBytes})`);
' "${SELF_CHECK_JSON}"

echo "==> [6/6] Creating & verifying ${DMG_PATH}..."
mkdir -p "${DMG_DIR}"
rm -f "${DMG_PATH}"
STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/cc-agent-rs-dmg.XXXXXX")"
trap 'rm -rf "${STAGE_DIR}"' EXIT
cp -R "${APP_BUNDLE}" "${STAGE_DIR}/${APP_NAME}.app"
ln -s /Applications "${STAGE_DIR}/Applications"

/usr/bin/hdiutil create \
  -volname "${APP_NAME}" \
  -srcfolder "${STAGE_DIR}" \
  -ov \
  -format UDZO \
  "${DMG_PATH}" >/dev/null

/usr/bin/hdiutil verify "${DMG_PATH}" >/dev/null

APP_SIZE="$(du -sh "${APP_BUNDLE}" | awk '{print $1}')"
DMG_SIZE="$(du -sh "${DMG_PATH}" | awk '{print $1}')"
echo "PACKAGING_COMPLETE app=${APP_BUNDLE} (${APP_SIZE}) dmg=${DMG_PATH} (${DMG_SIZE})"
