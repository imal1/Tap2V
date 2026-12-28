#!/bin/bash
set -euo pipefail
out="$1"
arch="$2"
cd "$(dirname "$0")/.."
file="$PWD/packaging/macos/Intents.swift"
sdk="$(xcrun --sdk macosx --show-sdk-path)"
target="$arch-apple-macosx14.6"
mkdir -p "$out"
echo '["AppIntent","AppIntentsPackage","AppShortcutsProvider","AppShortcut","AppEntity","AppEnum"]' > "$out/protocols.json"
xcrun swiftc -target "$target" -sdk "$sdk" -parse-as-library -module-name Tap2V -emit-object -Osize \
  -whole-module-optimization -Xfrontend -emit-const-values-path -Xfrontend "$out/Tap2V.swiftconstvalues" \
  -Xfrontend -const-gather-protocols-file -Xfrontend "$out/protocols.json" "$file" -o "$out/Intents.o"
if [[ $# -ge 3 ]]; then
    echo "$file" > "$out/sources"
    echo "$out/Tap2V.swiftconstvalues" > "$out/values"
    xcrun appintentsmetadataprocessor --output "$3" --toolchain-dir "$(xcode-select -p)/Toolchains/XcodeDefault.xctoolchain" \
      --module-name Tap2V --sdk-root "$sdk" --xcode-version "$(xcodebuild -version|awk '/Build version/{print $3}')" \
      --platform-family macOS --deployment-target 14.6 --target-triple "$target" --source-file-list "$out/sources" \
      --swift-const-vals-list "$out/values" --force
    test -s "$3/Metadata.appintents/extract.actionsdata"
fi
