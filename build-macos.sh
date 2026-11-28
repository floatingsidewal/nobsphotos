#!/bin/sh
# Builds dist/NoBSPhotos.app (universal if both targets are installed). Run on a Mac:
#   ./build-macos.sh
# Needs Rust (https://rustup.rs) and the Xcode command line tools (xcode-select --install).
set -eu
cd "$(dirname "$0")"

targets=""
for t in aarch64-apple-darwin x86_64-apple-darwin; do
  if rustup target list --installed | grep -q "$t"; then targets="$targets $t"; fi
done
[ -n "$targets" ] || targets="$(rustc -vV | sed -n 's/host: //p')"

bins=""
for t in $targets; do
  cargo build --release --target "$t"
  bins="$bins target/$t/release/nbp"
done

app=dist/NoBSPhotos.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# shellcheck disable=SC2086
lipo -create $bins -output "$app/Contents/MacOS/nbp"
cp packaging/Info.plist "$app/Contents/Info.plist"

# App icon, drawn by nbp itself.
tmp=$(mktemp -d)
"$app/Contents/MacOS/nbp" --write-icon "$tmp/icon.png"
mkdir "$tmp/nbp.iconset"
for s in 16 32 128 256 512; do
  sips -z $s $s "$tmp/icon.png" --out "$tmp/nbp.iconset/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2)); sips -z $d $d "$tmp/icon.png" --out "$tmp/nbp.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$tmp/nbp.iconset" -o "$app/Contents/Resources/nbp.icns"
rm -rf "$tmp"

codesign --force --deep --sign - "$app" 2>/dev/null || true
echo "Built $app. Open it, then use ••• > Register locally to make it the default."
