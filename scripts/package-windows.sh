#!/bin/bash
# Cross-package x64 using LLVM MinGW, Windows SDK shaders, and Authenticode.
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnullvm
export PATH="${TAP2V_LLVM_MINGW:-$PWD/target/toolchain/llvm-mingw}/bin:$PATH"
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang
export CXX_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang++
export AR_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-ar
export RC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-windres
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER="$CC_x86_64_pc_windows_gnullvm"
if [[ "${1:-}" == "--peer" ]]; then
    exec cargo build --locked -p tap2v-sync --features qa --example performance --release --target "$target"
fi
if [[ -z "${GPUI_SHADERS_DIR:-}" ]]; then
    scripts/windows-shaders.sh
    export GPUI_SHADERS_DIR="$PWD/target/toolchain/shaders"
fi
for module in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
    for stage in vs ps; do
        test "$(head -c4 "$GPUI_SHADERS_DIR/${module}_$stage.cso")" = DXBC
    done
done
if [[ "${1:-}" == "--wine-qa" || "${1:-}" == "--wine-tests" ]]; then
    exec python3 scripts/wine-qa.py "$1"
fi
python3 scripts/release-build.py --locked -p tap2v --release --bin tap2v --target "$target"
sign=${OSSLSIGNCODE:-osslsigncode}
work=$(mktemp -d "$PWD/target/windows-build.XXXXXX")
trap 'rm -rf "$work"' EXIT
out="dist/windows-x86_64"
mkdir -p "$work/Tap2V" "$out"
llvm-strip --strip-all -o "$work/unsigned.exe" "target/$target/release/tap2v.exe"
exe="$work/Tap2V/Tap2V.exe"
verify=()
if [[ -n "${TAP2V_WIN_PFX:-}" ]]; then
    test -f "$TAP2V_WIN_PFX"
    creds=(-pkcs12 "$TAP2V_WIN_PFX" -readpass "${TAP2V_WIN_PASSWORD_FILE:?}")
else
    # Ad hoc developer certificate, never added to any system trust store.
    echo 'Using a local, untrusted test certificate.'
    key=target/windows-dev.key
    cert=target/windows-dev.crt
    if [[ ! -f $key || ! -f $cert ]]; then
        (umask 077
         openssl req -x509 -newkey rsa:2048 -nodes -days 365 -sha256 \
          -subj "/CN=Tap2V Local Testing/" -addext "extendedKeyUsage=codeSigning" \
          -addext "keyUsage=digitalSignature" -addext "basicConstraints=critical,CA:FALSE" \
          -keyout "$key" -out "$cert" 2>"$work/key.log")
    fi
    creds=(-certs "$cert" -key "$key")
    verify=(-CAfile "$cert")
fi
"$sign" sign "${creds[@]}" -h sha256 -n "Tap2V" -in "$work/unsigned.exe" -out "$exe"
"$sign" verify ${verify[@]+"${verify[@]}"} -in "$exe"
llvm-objdump -p "$exe" | grep 'DLL Name' > "$out/imports.txt"
(cd "$work" && zip -q -r Tap2V-x86_64.zip Tap2V)
rm -rf "$out/Tap2V"
mv "$work/Tap2V" "$work/Tap2V-x86_64.zip" "$out/"
python3 scripts/measure.py "$out/Tap2V" "$out/Tap2V-x86_64.zip" "$out/size.json"
