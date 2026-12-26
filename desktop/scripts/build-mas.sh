#!/usr/bin/env bash
# Builds, signs, and verifies a Universal2 (arm64 + x86_64) Mac App Store (.pkg)
# bundle for DeskBridge using macOS App Sandbox entitlements.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

SKIP_BUILD=false
UNSIGNED=false
MAS_FEATURE=false
MARKETING_VERSION=""
BUILD_NUMBER="${GITHUB_RUN_NUMBER:-$(date +%Y%m%d%H%M)}"
BUNDLE_ID="${MAS_BUNDLE_ID:-com.kabronkline.deskbridge}"
TEAM_ID="${APPLE_TEAM_ID:-7T43UAX458}"
APP_SIGN=""
INSTALLER_SIGN=""
KEYCHAIN=""
PROVISIONING_PROFILE=""
OUT_DIR="desktop/release"

usage() {
  cat <<'USAGE'
Usage: desktop/scripts/build-mas.sh [options]

Options:
  --skip-build                    Reuse prebuilt release binaries in desktop/target/
  --mas-feature                   Pass --features mac-app-store when building
  --version <X.Y.Z>               CFBundleShortVersionString (default: desktop/Cargo.toml)
  --build-number <N>              Numeric CFBundleVersion (default: GITHUB_RUN_NUMBER or UTC timestamp)
  --bundle-id <id>                CFBundleIdentifier (default: com.kabronkline.deskbridge)
  --team-id <id>                  Apple Team ID (default: 7T43UAX458)
  --app-sign <identity>           Override Mac App Distribution codesign identity
  --installer-sign <identity>     Override Mac Installer Distribution identity
  --keychain <path>               Keychain path containing signing identities
  --provisioning-profile <path>   Optional .provisionprofile to embed at Contents/embedded.provisionprofile
  --out-dir <dir>                 Output directory (default: desktop/release)
  --unsigned                      Build & verify an unsigned Universal2 .pkg (dry-run/CI)
  -h, --help                      Show this help message
USAGE
}

while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build) SKIP_BUILD=true; shift ;;
    --mas-feature) MAS_FEATURE=true; shift ;;
    --unsigned) UNSIGNED=true; shift ;;
    --version) MARKETING_VERSION="${2:?--version requires a value}"; shift 2 ;;
    --build-number) BUILD_NUMBER="${2:?--build-number requires a value}"; shift 2 ;;
    --bundle-id) BUNDLE_ID="${2:?--bundle-id requires a value}"; shift 2 ;;
    --team-id) TEAM_ID="${2:?--team-id requires a value}"; shift 2 ;;
    --app-sign) APP_SIGN="${2:?--app-sign requires a value}"; shift 2 ;;
    --installer-sign) INSTALLER_SIGN="${2:?--installer-sign requires a value}"; shift 2 ;;
    --keychain) KEYCHAIN="${2:?--keychain requires a value}"; shift 2 ;;
    --provisioning-profile) PROVISIONING_PROFILE="${2:?--provisioning-profile requires a value}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?--out-dir requires a value}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [ -z "$MARKETING_VERSION" ]; then
  MARKETING_VERSION="$(python3 - <<'PY'
import re
with open("desktop/Cargo.toml", "r", encoding="utf-8") as f:
    text = f.read()
m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', text)
if not m:
    raise SystemExit("Failed to read version from desktop/Cargo.toml")
print(m.group(1))
PY
)"
fi

# Strip pre-release suffix for App Store Connect CFBundleShortVersionString (e.g. 2.1.0-rc.1 -> 2.1.0)
MARKETING_VERSION="${MARKETING_VERSION%%-*}"
if ! [[ "$MARKETING_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "ERROR: Marketing version '$MARKETING_VERSION' must match X.Y.Z" >&2
  exit 1
fi
if ! [[ "$BUILD_NUMBER" =~ ^[0-9]+(\.[0-9]+)*$ ]]; then
  echo "ERROR: Build number '$BUILD_NUMBER' must be numeric (e.g. 42 or 2026122501)" >&2
  exit 1
fi

ARM64_BIN="desktop/target/aarch64-apple-darwin/release/DeskBridge"
X64_BIN="desktop/target/x86_64-apple-darwin/release/DeskBridge"

if [ "$SKIP_BUILD" = false ]; then
  echo "Building Universal2 release binaries (arm64 + x86_64)..."
  if [ "$MAS_FEATURE" = true ]; then
    cargo build --manifest-path desktop/Cargo.toml --release \
      --target aarch64-apple-darwin --target x86_64-apple-darwin \
      --features mac-app-store
  else
    cargo build --manifest-path desktop/Cargo.toml --release \
      --target aarch64-apple-darwin --target x86_64-apple-darwin
  fi
fi

if [ ! -f "$ARM64_BIN" ] || [ ! -f "$X64_BIN" ]; then
  echo "ERROR: Expected both release binaries to exist:" >&2
  echo "  - $ARM64_BIN" >&2
  echo "  - $X64_BIN" >&2
  exit 1
fi

STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/deskbridge-mas.XXXXXX")"
cleanup() {
  rm -rf "$STAGE_DIR"
}
trap cleanup EXIT

APP_DIR="$STAGE_DIR/DeskBridge.app"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources" "$OUT_DIR"

echo "Creating Universal2 binary via lipo..."
lipo -create "$ARM64_BIN" "$X64_BIN" -output "$APP_DIR/Contents/MacOS/DeskBridge"
chmod 0755 "$APP_DIR/Contents/MacOS/DeskBridge"

# Never bundle Resources/source/ inside Mac App Store builds.
cp desktop/icons/icon.icns "$APP_DIR/Contents/Resources/icon.icns"
cp desktop/Info.plist "$APP_DIR/Contents/Info.plist"

# Patch Info.plist for Mac App Store compliance
BUNDLE_ID="$BUNDLE_ID" MARKETING_VERSION="$MARKETING_VERSION" BUILD_NUMBER="$BUILD_NUMBER" \
APP_PLIST="$APP_DIR/Contents/Info.plist" python3 - <<'PY'
import os, plistlib
p = os.environ["APP_PLIST"]
with open(p, "rb") as f:
    data = plistlib.load(f)
data["CFBundleIdentifier"] = os.environ["BUNDLE_ID"]
data["CFBundleShortVersionString"] = os.environ["MARKETING_VERSION"]
data["CFBundleVersion"] = os.environ["BUILD_NUMBER"]
data["ITSAppUsesNonExemptEncryption"] = False
# Remove AppleEvents usage description for sandboxed Mac App Store builds
data.pop("NSAppleEventsUsageDescription", None)
with open(p, "wb") as f:
    plistlib.dump(data, f, fmt=plistlib.FMT_XML, sort_keys=False)
PY

ENTITLEMENTS_FILE="$STAGE_DIR/entitlements.mas.plist"
cp desktop/mac/entitlements.mas.plist "$ENTITLEMENTS_FILE"

if [ -n "$PROVISIONING_PROFILE" ]; then
  if [ ! -f "$PROVISIONING_PROFILE" ]; then
    echo "ERROR: Provisioning profile not found: $PROVISIONING_PROFILE" >&2
    exit 1
  fi
  cp "$PROVISIONING_PROFILE" "$APP_DIR/Contents/embedded.provisionprofile"
  # Only inject application-identifier and team-identifier when embedding a provisioning profile
  TEAM_ID="$TEAM_ID" BUNDLE_ID="$BUNDLE_ID" ENTITLEMENTS_FILE="$ENTITLEMENTS_FILE" python3 - <<'PY'
import os, plistlib
p = os.environ["ENTITLEMENTS_FILE"]
with open(p, "rb") as f:
    data = plistlib.load(f)
team = os.environ["TEAM_ID"]
bundle = os.environ["BUNDLE_ID"]
data["com.apple.application-identifier"] = f"{team}.{bundle}"
data["com.apple.developer.team-identifier"] = team
with open(p, "wb") as f:
    plistlib.dump(data, f, fmt=plistlib.FMT_XML, sort_keys=False)
PY
fi

# Remove extended attributes / Finder metadata before code signing
xattr -cr "$APP_DIR"

PKG_OUT="$OUT_DIR/DeskBridge-${MARKETING_VERSION}-mas-universal.pkg"
rm -f "$PKG_OUT"

if [ "$UNSIGNED" = true ]; then
  echo "Building unsigned Universal2 Mac App Store .pkg (dry-run mode)..."
  productbuild --component "$APP_DIR" /Applications "$PKG_OUT"
else
  KEYCHAIN_LIST_ARGS=()
  CODESIGN_KC_ARGS=()
  if [ -n "$KEYCHAIN" ]; then
    KEYCHAIN_LIST_ARGS=("$KEYCHAIN")
    CODESIGN_KC_ARGS=(--keychain "$KEYCHAIN")
  fi

  if [ -z "$APP_SIGN" ]; then
    APP_SIGN="$(security find-identity -v -p codesigning "${KEYCHAIN_LIST_ARGS[@]}" \
      | grep -E "3rd Party Mac Developer Application|Apple Distribution" \
      | head -n 1 | sed -E 's/.*"([^"]+)".*/\1/' || true)"
  fi
  if [ -z "$INSTALLER_SIGN" ]; then
    # NOTE: Do NOT pass -p codesigning — installer certificates are omitted under that policy.
    INSTALLER_SIGN="$(security find-identity -v "${KEYCHAIN_LIST_ARGS[@]}" \
      | grep -E "3rd Party Mac Developer Installer|Mac Installer Distribution" \
      | head -n 1 | sed -E 's/.*"([^"]+)".*/\1/' || true)"
  fi

  if [ -z "$APP_SIGN" ] || [ -z "$INSTALLER_SIGN" ]; then
    echo "ERROR: Missing Mac App Store signing identities." >&2
    echo "  Application identity (Apple Distribution / 3rd Party Mac Developer Application): '${APP_SIGN:-MISSING}'" >&2
    echo "  Installer identity   (Mac Installer Distribution / 3rd Party Mac Developer Installer): '${INSTALLER_SIGN:-MISSING}'" >&2
    exit 1
  fi

  echo "Signing DeskBridge.app with: $APP_SIGN"
  codesign --force --options runtime \
    --entitlements "$ENTITLEMENTS_FILE" \
    --sign "$APP_SIGN" \
    "${CODESIGN_KC_ARGS[@]}" \
    --timestamp "$APP_DIR"

  codesign --verify --deep --strict --verbose=2 "$APP_DIR"

  SIGNED_ENTS="$(codesign -d --entitlements :- "$APP_DIR" 2>&1 || true)"
  if ! printf '%s' "$SIGNED_ENTS" | grep -q "com.apple.security.app-sandbox"; then
    echo "ERROR: Signed app is missing com.apple.security.app-sandbox entitlement!" >&2
    exit 1
  fi

  echo "Building signed Mac App Store installer package with: $INSTALLER_SIGN"
  PRODUCTBUILD_KC_ARGS=()
  if [ -n "$KEYCHAIN" ]; then
    PRODUCTBUILD_KC_ARGS=(--keychain "$KEYCHAIN")
  fi
  productbuild --component "$APP_DIR" /Applications \
    --sign "$INSTALLER_SIGN" \
    "${PRODUCTBUILD_KC_ARGS[@]}" \
    "$PKG_OUT"

  pkgutil --check-signature "$PKG_OUT"
fi

# Always run structural validations
ARCHS="$(lipo -archs "$APP_DIR/Contents/MacOS/DeskBridge")"
echo "Universal binary architectures: $ARCHS"
if ! printf '%s' "$ARCHS" | grep -qw "arm64" || ! printf '%s' "$ARCHS" | grep -qw "x86_64"; then
  echo "ERROR: Binary is not universal2 (got: $ARCHS)" >&2
  exit 1
fi

plutil -lint "$APP_DIR/Contents/Info.plist"

if [ -e "$APP_DIR/Contents/Resources/source" ]; then
  echo "ERROR: Contents/Resources/source must not be present in Mac App Store bundle" >&2
  exit 1
fi

if /usr/libexec/PlistBuddy -c "Print :NSAppleEventsUsageDescription" "$APP_DIR/Contents/Info.plist" >/dev/null 2>&1; then
  echo "ERROR: NSAppleEventsUsageDescription must be stripped from Mac App Store Info.plist" >&2
  exit 1
fi

PKG_BYTES="$(stat -f%z "$PKG_OUT")"
echo "Built Mac App Store package: $PKG_OUT ($PKG_BYTES bytes)"
echo "  CFBundleIdentifier:         $BUNDLE_ID"
echo "  CFBundleShortVersionString: $MARKETING_VERSION"
echo "  CFBundleVersion:            $BUILD_NUMBER"
