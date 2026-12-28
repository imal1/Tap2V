#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
arch="${1:-$(uname -m)}"
case "$arch" in
  arm64|aarch64) triple=aarch64-apple-darwin; arch=arm64 ;;
  x86_64) triple=x86_64-apple-darwin ;;
  *) echo "Unsupported architecture" >&2; exit 2 ;;
esac
mkdir -p dist target
if [[ "$arch" == "$(uname -m)" ]]; then
    python3 scripts/release-build.py --locked -p tap2v --bin tap2v --release
    binary=target/release/tap2v
else
    python3 scripts/release-build.py --locked -p tap2v --bin tap2v --release --target "$triple"
    binary="target/$triple/release/tap2v"
fi
out="dist/macos-$arch"
stage="$(mktemp -d "$PWD/target/macos-build.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
app="$stage/Tap2V.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$out"
install -m 755 "$binary" "$app/Contents/MacOS/Tap2V"
xcrun strip -x "$app/Contents/MacOS/Tap2V"
cp packaging/macos/Info.plist "$app/Contents/"
plutil -lint "$app/Contents/Info.plist"
scripts/compile-intents.sh "$stage/intents" "$arch" "$app/Contents/Resources"
cp -R packaging/macos/zh-Hans.lproj "$app/Contents/Resources/"
xcrun swift packaging/macos/Icon.swift "$stage/Tap2V.iconset"
iconutil -c icns -o "$app/Contents/Resources/Tap2V.icns" "$stage/Tap2V.iconset"
signer="${TAP2V_SIGN_IDENTITY:--}"
opts=()
if [[ -n "${TAP2V_PROFILE:-}" ]]; then
    test "$signer" != -
    cp "$TAP2V_PROFILE" "$app/Contents/embedded.provisionprofile"
    opts+=(--entitlements packaging/macos/Cloud.entitlements)
fi
if [[ "$signer" != "-" ]]; then opts+=(--options runtime --timestamp); fi
if (( ${#opts[@]} )); then
    codesign --force --sign "$signer" "${opts[@]}" "$app"
else
    codesign --force --sign "$signer" "$app"
fi
codesign --verify --strict --deep "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$stage/Tap2V.zip"
rm -rf "$out/Tap2V.app"
mv "$app" "$out/Tap2V.app"
mv "$stage/Tap2V.zip" "$out/Tap2V-$arch.zip"
python3 scripts/measure.py "$out/Tap2V.app" "$out/Tap2V-$arch.zip" "$out/size.json"
