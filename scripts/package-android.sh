#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export JAVA_HOME="${JAVA_HOME:-$(/usr/libexec/java_home -v 21)}"
export PATH="$JAVA_HOME/bin:$PATH"
bt="$sdk/build-tools/${ANDROID_BUILD_TOOLS:-36.0.0}"
jar="$sdk/platforms/${ANDROID_PLATFORM:-android-37.0}/android.jar"
base=packaging/android
abi=arm64-v8a
triple=aarch64-linux-android
out="dist/android-$abi"
features=()
if [[ "${TAP2V_ANDROID_QA:-0}" == 1 ]]; then
    out="dist/android-qa-$abi"
    features+=(--features qa)
fi
if [[ "${1:-}" != --host-only ]]; then
    ndk="${ANDROID_NDK_HOME:-$sdk/ndk/29.0.14206865}"
    tools="$ndk/toolchains/llvm/prebuilt/${ANDROID_NDK_HOST:-darwin-x86_64}/bin"
    export CC_aarch64_linux_android="$tools/aarch64-linux-android29-clang"
    export AR_aarch64_linux_android="$tools/llvm-ar"
    export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
    if [[ ! -x "$CC_aarch64_linux_android" ]]; then
        echo "Missing Android NDK compiler at $CC_aarch64_linux_android" >&2
        exit 1
    fi
    if [[ "${1:-}" == --peer ]]; then
        python3 scripts/release-build.py --example performance --features qa --profile mobile --locked --target "$triple" -p tap2v-sync
        exit 0
    fi
fi
mkdir -p target "$out"
work=$(mktemp -d "$PWD/target/android-build.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/classes" "$work/dex" "$work/lib/$abi"
"$bt/aapt2" compile --dir "$base/res" -o "$work/resources.zip"
opt=()
if [[ "${TAP2V_ANDROID_QA:-0}" == 1 ]]; then opt+=(--debug-mode); fi
"$bt/aapt2" link -I "$jar" --manifest "$base/AndroidManifest.xml" ${opt[@]+"${opt[@]}"} -o "$work/base.apk" "$work/resources.zip"
javac -encoding UTF-8 -source 11 -target 11 -Xlint:-options -classpath "$jar" -d "$work/classes" "$base"/app/tap2v/*.java
"$bt/d8" --min-api 29 --release --lib "$jar" --output "$work/dex" "$work"/classes/app/tap2v/*.class
if [[ "${1:-}" == --host-only ]]; then
    echo "Android manifest, resources and DEX built"
    exit 0
fi
python3 scripts/release-build.py --lib --profile mobile --locked --target "$triple" -p tap2v ${features[@]+"${features[@]}"}
"$tools/llvm-strip" --strip-unneeded -o "$work/lib/$abi/libtap2v.so" "target/$triple/mobile/libtap2v.so"
(cd "$work/dex" && zip -q -0 "$work/base.apk" classes.dex)
(cd "$work" && zip -q -0 base.apk "lib/$abi/libtap2v.so")
"$bt/zipalign" -P 16 -f 4 "$work/base.apk" "$work/aligned.apk"
keystore="${TAP2V_ANDROID_KEYSTORE:-target/android-local.jks}"
if [[ -z "${TAP2V_ANDROID_KEYSTORE:-}" ]]; then
    export TAP2V_KEY_PASS=android
    if [[ ! -f "$keystore" ]]; then
        (umask 077
         keytool -genkeypair -keystore "$keystore" -storepass:env TAP2V_KEY_PASS -keypass:env TAP2V_KEY_PASS \
          -alias tap2v-local -dname "CN=Tap2V Local Testing" -validity 3650 -keyalg RSA -keysize 2048)
    fi
fi
apk="$out/Tap2V.apk"
"$bt/apksigner" sign --ks "$keystore" --ks-pass env:TAP2V_KEY_PASS --key-pass env:TAP2V_KEY_PASS --out "$apk" "$work/aligned.apk"
"$bt/apksigner" verify --verbose "$apk"
"$bt/zipalign" -c -P 16 4 "$apk"
python3 scripts/apk-size.py "$apk" "$out/size.json"
