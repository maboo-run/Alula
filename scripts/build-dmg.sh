#!/bin/bash
# Build a new, versioned installer. Daily builds use build-macos.sh directly.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$ROOT"
[[ "$(uname -s)" == Darwin ]] || { echo "Run on macOS." >&2; exit 1; }
version="$(plutil -extract CFBundleShortVersionString raw resources/Info.plist)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 2
arch="$(uname -m)"
name="Alula-$version-macOS-$arch.dmg"
out="$ROOT/build/releases/$version"
bundle="$ROOT/build/rust-macos/$version"
app="$bundle/Alula.app"
for dir in build build/releases build/rust-macos build/dmg-work "$bundle"; do
  [[ ! -L "$dir" ]] || { echo "Refusing linked directory $dir" >&2; exit 1; }
done
if [[ -e "$out" || -L "$out" ]]; then
  echo "Release already exists at $out" >&2
  exit 1
fi
export PYTHONPATH="$ROOT/build/dmg-tools${PYTHONPATH:+:$PYTHONPATH}"
python3 -B -c 'from ds_store import DSStore; from mac_alias import Alias'

mkdir -p build/dmg-work build/releases
work="$(mktemp -d "$ROOT/build/dmg-work/.installer.XXXXXXXX")"
vol="$work/volume"
stage="$work/$version"
image="$stage/$name"
cleanup() {
  # An interrupted attach can leave a mount even if hdiutil returned an error.
  # Never recursively remove a working directory with a live volume inside.
  if [[ -d "$vol" ]] && ! rmdir "$vol" 2>/dev/null; then
    hdiutil detach "$vol" || { echo "Keeping mounted installer at $vol" >&2; return 1; }
    [[ ! -d "$vol" ]] || rmdir "$vol" || return 1
  fi
  rm -rf "$work"
}
trap cleanup EXIT
mkdir "$stage"
inputs() {
  find Cargo.toml Cargo.lock rust-toolchain.toml crates patches resources scripts docs/markdown-showcase.md \
    -type f ! -name '*.pyc' ! -name .DS_Store -print0 | xargs -0 shasum -a 256 | LC_ALL=C sort
}
inputs > "$work/inputs.sha256"
ALULA_RUST_BUILD_ROOT="$bundle" bash scripts/build-macos.sh release
inputs | cmp "$work/inputs.sha256" -
cmp resources/Info.plist "$app/Contents/Info.plist"
[[ "$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")" == "$version" ]]
swift -module-cache-path "$work/swift-cache" scripts/dmg-background.swift "$work" "$version"
hdiutil create -size 128m -fs HFS+ -volname "Alula $version" "$work/installer-rw.dmg"
hdiutil attach -nobrowse -noautoopen -mountpoint "$vol" "$work/installer-rw.dmg"
ditto "$app" "$vol/Alula.app"
ln -s /Applications "$vol/Applications"
mkdir "$vol/.background"
cp "$work/install.tiff" "$vol/.background/install.tiff"
cp resources/AppIcon.icns "$vol/.VolumeIcon.icns"
SetFile -a C "$vol"
python3 -B scripts/dmg-layout.py "$vol" "$version" write
hdiutil detach "$vol"

hdiutil convert "$work/installer-rw.dmg" -format UDZO -imagekey zlib-level=9 -o "$image"
codesign --sign - "$image"
codesign --verify --strict "$image"
hdiutil verify "$image"
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$vol" "$image"
[[ "$(readlink "$vol/Applications")" == /Applications ]]
cmp "$vol/.background/install.tiff" "$work/install.tiff"
cmp "$vol/.VolumeIcon.icns" resources/AppIcon.icns
python3 -B scripts/dmg-layout.py "$vol" "$version" read
diff -qr "$app" "$vol/Alula.app"
bin="$vol/Alula.app/Contents/MacOS"
[[ "$(readlink "$bin/alula-index")" == Alula ]]
[[ "$(lipo -archs "$bin/Alula")" == "$arch" ]]
[[ "$(xcrun vtool -show-build "$bin/Alula" | awk '/minos/ {print $2}')" == 13.0 ]]
ALULA_TEST_APP="$vol/Alula.app" python3 tests/macos_bundle.py
hdiutil detach "$vol"

# Publish the image and checksum together. Concurrent releases cannot replace
# a non-empty directory with rename(2).
(cd "$stage" && shasum -a 256 "$name" > "$name.sha256" && shasum -a 256 -c "$name.sha256")
python3 -c 'import os, sys; os.rename(sys.argv[1], sys.argv[2])' "$stage" "$out"
if [[ "${ALULA_KEEP_PREVIOUS_PACKAGES:-0}" != 1 ]]; then
  python3 "$ROOT/scripts/build_cleanup.py" release "$version" "$arch"
fi
echo "$out/$name"
