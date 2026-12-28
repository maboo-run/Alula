#!/bin/bash
set -euo pipefail
RUST_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BUILD_ROOT="${ALULA_RUST_BUILD_ROOT:-$RUST_ROOT/build/rust-macos}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$RUST_ROOT/build/rust-target}"
CONFIGURATION="${1:-release}"
if [[ "$(uname -s)" != Darwin ]]; then
  echo "This script builds the macOS package. Run it on macOS." >&2
  exit 1
fi
case "$CONFIGURATION" in
  release) PROFILE_FLAGS=(--release);;
  debug)
    PROFILE_FLAGS=()
    # Keep the last optimized App and ZIP even with a custom output root.
    BUILD_ROOT="$BUILD_ROOT/debug"
    ;;
  *) echo "Usage: $0 [release|debug]" >&2; exit 2;;
esac
export MACOSX_DEPLOYMENT_TARGET=13.0
bash "$RUST_ROOT/scripts/cargo.sh" build --locked -p alula-app --bin alula-app ${PROFILE_FLAGS[@]+"${PROFILE_FLAGS[@]}"}
# Replacing files inside an existing bundle leaves its directory timestamp
# unchanged and can carry obsolete resources into the signed app and ZIP.
mkdir -p "$BUILD_ROOT"
STAGE="$(mktemp -d "$BUILD_ROOT/.alula.XXXXXXXX")"
APP="$STAGE/Alula.app"
DEST="$BUILD_ROOT/Alula.app"
ZIP="Alula-macOS-$(uname -m).zip"
cleanup() {
  if [[ -d "$STAGE/previous.app" && ! -e "$DEST" ]]; then
    mv "$STAGE/previous.app" "$DEST" || return 1
  fi
  rm -rf "$STAGE"
}
trap cleanup EXIT
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$CARGO_TARGET_DIR/$CONFIGURATION/alula-app" "$APP/Contents/MacOS/Alula"
if [[ "$CONFIGURATION" == release ]]; then
  # Keep the Cargo artifact intact for profiling. Strip only the packaged copy.
  /usr/bin/codesign --remove-signature "$APP/Contents/MacOS/Alula"
  /usr/bin/strip -x "$APP/Contents/MacOS/Alula"
fi
# A relative link survives copying and extraction. Sign only the shared executable.
ln -s Alula "$APP/Contents/MacOS/alula-index"
cp "$RUST_ROOT/resources/Info.plist" "$APP/Contents/Info.plist"
cp "$RUST_ROOT/resources/AppIcon.icns" "$APP/Contents/Resources/AppIcon.icns"
python3 "$RUST_ROOT/scripts/collect-licenses.py" --target "$(uname -m | sed 's/arm64/aarch64/')-apple-darwin" --output "$APP/Contents/Resources/Licenses"
cp "$RUST_ROOT/Cargo.lock" "$APP/Contents/Resources/Cargo.lock"
/usr/bin/plutil -lint "$APP/Contents/Info.plist"
/usr/bin/codesign --force --sign - "$APP"
/usr/bin/codesign --verify --deep --strict "$APP"
if [[ "$CONFIGURATION" == release ]]; then
  # Measure the signed bundle before replacing either working artifact.
  ALULA_TEST_APP="$APP" python3 "$RUST_ROOT/tests/macos_bundle.py" -q Bundle.test_installed_size
fi
/usr/bin/ditto -c -k --sequesterRsrc --keepParent "$APP" "$STAGE/$ZIP"
/usr/bin/unzip -tq "$STAGE/$ZIP" >/dev/null
if [[ -e "$DEST" || -L "$DEST" ]]; then
  mv "$DEST" "$STAGE/previous.app"
fi
mv "$APP" "$BUILD_ROOT/"
if ! mv "$STAGE/$ZIP" "$BUILD_ROOT/"; then
  # Put the new app back in staging so the exit trap can restore its predecessor.
  mv "$DEST" "$APP"
  exit 1
fi
if [[ "$CONFIGURATION" == release ]]; then
  python3 "$RUST_ROOT/scripts/build_cleanup.py" test "$BUILD_ROOT" "$(uname -m)"
fi
echo "$DEST"
