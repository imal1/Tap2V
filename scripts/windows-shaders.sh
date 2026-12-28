#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnullvm
toolchain="$PWD/target/toolchain"
wine=${TAP2V_WINE:-"$toolchain/wine/Wine Stable.app/Contents/Resources/wine/bin/wine"}
fxc=${TAP2V_FXC:-"$toolchain/fxc/fxc.exe"}
if [[ ! -x $wine || ! -f $fxc ]]; then
  echo "Specify TAP2V_WINE and TAP2V_FXC or use GPUI_SHADERS_DIR with official .cso files" >&2
  exit 1
fi
# gpui-fast-d3d11 generates the rounded-clip HLSL during cargo check.
unset GPUI_SHADERS_DIR
cargo check --locked --target "$target" -p tap2v --bin tap2v
src=$(find "target/$target/debug/build" -name rounded_clip_shaders.hlsl -print | head -1)
test -s "$src"
export WINEPREFIX="$toolchain/fxc-prefix" WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml=;d3dcompiler_47=n,b"
dir="$toolchain/shaders"
mkdir -p "$dir"
cp "$src" "$dir/source.hlsl"
cd "$dir"
for module in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
  for stage in vs ps; do
    suffix=vertex
    [[ $stage == ps ]] && suffix=fragment
    out="${module}_$stage.cso"
    "$wine" "$fxc" /nologo /T "${stage}_4_1" /E "${module}_$suffix" /Fo "$out" /O3 source.hlsl
    test "$(head -c4 "$out")" = DXBC
  done
done
