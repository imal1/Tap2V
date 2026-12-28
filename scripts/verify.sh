#!/bin/bash
# Offline after the first dependency fetch: CARGO_NET_OFFLINE=true scripts/verify.sh
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -gt 1 || ( $# -eq 1 && "${1:-}" != --background ) ]]; then
    echo "Usage: scripts/verify.sh [--background]" >&2
    exit 2
fi
mode="${1:-}"
out="${TAP2V_REPORTS:-$PWD/target/reports}"
mkdir -p "$out"
if [[ "$mode" == --background ]]; then
    # Keep this run separate from previously recorded visible-window results.
    out=$(mktemp -d "$out/background.XXXXXXXX")
    export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-1}" RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-1}"
    export RUST_TEST_THREADS="${RUST_TEST_THREADS:-1}"
    echo "Background checks only. Visible UI tests excluded. Reports: $out"
fi
run() {
    local report=$1
    shift
    echo "Running $*"
    if ! "$@" >"$out/$report.log" 2>&1; then
        tail -40 "$out/$report.log" >&2
        return 1
    fi
}
run fmt cargo fmt --all --check
# Cargo does not follow include!("launch.rs") on all targets.
find crates -type f -name '*.rs' -print0 | xargs -0 rustfmt --edition 2024 --config skip_children=true --check
run clippy cargo clippy --locked --workspace --all-features --all-targets -- -D warnings
run workspace cargo test --locked --workspace --all-features
echo "Workspace tests complete" >>"$out/workspace.log"
run timing-tests python3 scripts/test-timings.py
run share python3 scripts/source-share.py --output "$out/source-share.json"
if [[ "$(uname -s)" == Darwin ]]; then
    run exercise-build cargo build --locked --features qa -p tap2v --bin tap2v
    run native-mac target/debug/tap2v --mac-smoke
    grep -q 'private pasteboard smoke passed' "$out/native-mac.log"
    run title-build xcrun clang -Werror -Wno-deprecated-declarations -mmacosx-version-min=14.6 \
        -fobjc-arc -fblocks -framework AVFAudio -framework AppKit -framework Intents -framework Carbon \
        -framework ServiceManagement -framework ApplicationServices -framework ImageIO -framework QuartzCore \
        -framework Security -framework UniformTypeIdentifiers scripts/mac-titles.m -o target/mac-title-tests
    run title-responses target/mac-title-tests
    grep -q 'Title response checks complete' "$out/title-responses.log"
    run background-mac target/debug/tap2v --smoke-ui --background
    grep -q 'test background_panel_stays_hidden ... ok' "$out/background-mac.log"
    grep -q 'Tap2V panel ready' "$out/background-mac.log"
    if [[ "$mode" == --background ]]; then
        run mac-frames python3 scripts/mac-frames.py --background --reports "$out"
        grep -q 'Metal fixture suite complete' "$out/mac-frames.log"
    else
        run exercise target/debug/tap2v --exercise-ui
        grep -q 'test independent_pinned_window ... ok' "$out/exercise.log"
    fi
fi
if [[ "$mode" == --background ]]; then
    echo "Background checks passed. See $out"
else
    echo "Verification passed. See $out"
fi
