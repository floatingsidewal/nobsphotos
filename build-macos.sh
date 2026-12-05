#!/bin/sh
# Builds dist/NoBSPhotos.app (universal if both targets are installed) and
# dist/NoBSPhotos-<version>-macos.zip. Run on a Mac: ./build-macos.sh
# Needs Rust (https://rustup.rs) and the Xcode command line tools (xcode-select --install).
#
# Signing and notarization are optional and set by environment variables:
#   NBP_SIGN_ID          "Developer ID Application: Name (TEAMID)". Unset: ad-hoc signature.
#   Notarization (needs NBP_SIGN_ID), either
#     NBP_NOTARY_PROFILE a notarytool keychain profile (xcrun notarytool store-credentials), or
#     NBP_API_KEY_PATH, NBP_API_KEY_ID, NBP_API_ISSUER  an App Store Connect API key (CI).
set -eu
cd "$(dirname "$0")"

# ONNX Runtime's prebuilt library needs macOS 13.4 or later.
export MACOSX_DEPLOYMENT_TARGET=13.4

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)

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
sed "s/@VERSION@/$version/g" packaging/Info.plist > "$app/Contents/Info.plist"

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

zip="dist/NoBSPhotos-$version-macos.zip"
rm -f "$zip"
if [ -n "${NBP_SIGN_ID:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$NBP_SIGN_ID" "$app"
  codesign --verify --strict --verbose=2 "$app"
  if [ -n "${NBP_NOTARY_PROFILE:-}" ]; then
    auth="--keychain-profile $NBP_NOTARY_PROFILE"
  elif [ -n "${NBP_API_KEY_PATH:-}" ]; then
    auth="--key $NBP_API_KEY_PATH --key-id $NBP_API_KEY_ID --issuer $NBP_API_ISSUER"
  else
    auth=""
  fi
  if [ -n "$auth" ]; then
    ditto -c -k --keepParent "$app" "$zip"
    # shellcheck disable=SC2086
    xcrun notarytool submit "$zip" $auth --wait
    xcrun stapler staple "$app"
    spctl --assess --type execute --verbose "$app"
    rm -f "$zip"
  else
    echo "Signed but not notarized: other Macs will still warn."
  fi
else
  codesign --force --sign - "$app"
  echo "Ad-hoc signed only: other Macs will block it. Set NBP_SIGN_ID to sign."
fi
ditto -c -k --keepParent "$app" "$zip"
echo "Built $app and $zip."
