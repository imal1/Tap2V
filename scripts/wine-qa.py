#!/usr/bin/env python3
"""Build the isolated Wine UI probe. No output goes into the Windows distribution."""
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess as sp
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-gnullvm"


def change(source, old, new):
    if source.count(old) != 1:
        raise RuntimeError("Unexpected GPUI source in Wine compatibility build")
    return source.replace(old, new)


def run_tests():
    # The unmodified Win32 unit tests share only the test runtime DLLs
    # prepared by --wine-qa. Cargo identifies the actual hashed binary.
    out = ROOT / "target/wine-smoke"
    if not (out / "icuuc.dll").is_file():
        raise SystemExit("Run scripts/package-windows.sh --wine-qa first")
    wine = os.environ.get("TAP2V_WINE") or os.environ.get("WINE")
    if not wine:
        raise SystemExit("Set TAP2V_WINE to the Wine executable")
    result = sp.check_output(["cargo", "test", "--locked", "--no-run", "--workspace", "--tests",
                              "--features", "tap2v-sync/qa", "--target", TARGET, "--message-format=json"])
    files = {}
    for line in result.splitlines():
        event = json.loads(line)
        if event.get("executable") and event["profile"]["test"]:
            name = event["target"]["name"]
            if name in files:
                raise SystemExit(f"Duplicate test target: {name}")
            files[name] = event["executable"]
    required = {"tap2v", "history", "channels", "tap2v_core", "tap2v_sync", "tap2v_extensions"}
    if missing := required.difference(files):
        raise SystemExit(f"Missing Windows test targets: {sorted(missing)}")
    # The Win32 and shared tests run without desktop drivers. Window and
    # D3D11 tests have separate launchers and do not use these overrides.
    env = dict(os.environ, WINEDLLOVERRIDES="winemac.drv,winex11.drv,mscoree,mshtml,winedbg=")
    total = 0
    with tempfile.TemporaryDirectory(prefix="tests-", dir=out) as stage:
        shutil.copyfile(out / "icuuc.dll", Path(stage) / "icuuc.dll")
        for name, source in sorted(files.items()):
            test = Path(stage) / (name + ".exe")
            shutil.copyfile(source, test)
            print(f"Running {name}", flush=True)
            proc = sp.run([wine, test, "--test-threads=1"], env=env, stdout=sp.PIPE, timeout=180)
            log = proc.stdout.decode("utf-8", errors="replace")
            print(log, end="", flush=True)
            proc.check_returncode()
            count = len(re.findall(r"^test .+? \.\.\. ok\s*$", log, re.M))
            if (f"test result: ok. {count} passed; 0 failed; 0 ignored;" not in log or
                    (not count and name != "tap2v_extensions")):
                raise SystemExit(f"Incomplete Windows test output: {name}")
            total += count
    print(f"Windows test suites complete ({total})")


def main():
    os.chdir(ROOT)
    if sys.argv[1:] == ["--wine-tests"]:
        run_tests()
        return
    frames = os.environ.get("TAP2V_WINE_FRAMES") == "1"
    feature = "d3d-qa" if frames else "qa"
    filename = "qa-frames.exe" if frames else "qa-release.exe"
    config = json.loads(sp.check_output([
        "cargo", "metadata", "--format-version", "1", "--locked",
        "--filter-platform", TARGET, "--features", "tap2v/" + feature]))
    dep, = [p for p in config["packages"] if p["name"] == "gpui-fast-windows"
            and p["version"] == "0.1.24" and p["source"].startswith("registry+")]
    out = ROOT / "target/wine-smoke"
    out.mkdir(parents=True, exist_ok=True)
    dxvk = os.environ.get("TAP2V_DXVK_X64")
    if not dxvk:
        raise SystemExit("Set TAP2V_DXVK_X64 to the x64 folder of the Mac DXVK test runtime")
    for dll in ("d3d11.dll", "d3d10core.dll"):
        shutil.copyfile(Path(dxvk, dll), out / dll)
    env = dict(os.environ, CARGO_TARGET_DIR=str(ROOT / "target/wine-qa-build"),
               GPUI_SHADERS_DIR=str(Path(os.environ["GPUI_SHADERS_DIR"]).resolve()))
    with tempfile.TemporaryDirectory(prefix="wine-probe-", dir=ROOT / "target") as tmp:
        stage = Path(tmp)
        for file in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
            shutil.copyfile(ROOT / file, stage / file)
        for folder in (".cargo", "crates", "packaging"):
            shutil.copytree(ROOT / folder, stage / folder, copy_function=shutil.copy)
        # Wine lacks the Direct Manipulation COM object. Keep gesture handling
        # for hosts where it is available, allowing it to be absent in this probe.
        host = stage / "host"
        shutil.copytree(Path(dep["manifest_path"]).parent, host)
        window = host / "src/window.rs"
        contents = change(window.read_text(), "direct_manipulation: DirectManipulationHandler,",
                          "direct_manipulation: Option<DirectManipulationHandler>,")
        window.write_text(change(contents, '.context("initializing Direct Manipulation")?;', '.ok();'))
        events = host / "src/events.rs"
        contents = events.read_text()
        for action in ("set_scale_factor(new_scale_factor)", "on_pointer_hit_test(wparam)", "update()"):
            field = ("self.state\n            .direct_manipulation\n            ."
                     if action.startswith("set_scale") else "self.state.direct_manipulation.")
            contents = change(contents, field + action + ";",
                              "if let Some(h)=&self.state.direct_manipulation {h." + action + ";}")
        events.write_text(change(contents, "self.state.direct_manipulation.drain_events()",
                                 "self.state.direct_manipulation.as_ref().map(|h|h.drain_events()).unwrap_or_default()"))
        with (stage / "Cargo.toml").open("a") as manifest:
            manifest.write('\n[patch.crates-io]\ngpui-fast-windows={path="host"}\n')
        # The clipboard code used by GPUI imports only u_strlen from ICU.
        shim = stage / "icuuc.c"
        shim.write_text("#include <wchar.h>\n__declspec(dllexport) int u_strlen(const wchar_t *s)"
                        " { return (int)wcslen(s); }\n")
        sp.run([env["CC_x86_64_pc_windows_gnullvm"], "-shared", shim, "-o", out / "icuuc.dll"], check=True)
        args = ["--offline", "--release", "-p", "tap2v", "--bin", "tap2v",
                "--features", feature, "--target", TARGET]
        sp.run(["cargo", "build", *args], cwd=stage, env=env, check=True)
        runpy.run_path(str(ROOT / "scripts/release-build.py"))["check_sources"](args, env, stage)
        shutil.copyfile(Path(env["CARGO_TARGET_DIR"], TARGET, "release/tap2v.exe"), out / filename)
    print(out / filename)


if __name__ == "__main__":
    main()
