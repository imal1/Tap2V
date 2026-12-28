#!/usr/bin/env python3
"""Run the shared Rust tests in disposable mobile simulators, without opening a UI."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import tempfile
import uuid

ROOT = Path(__file__).resolve().parents[1]
TARGETS = {"channels", "history", "tap2v_core", "tap2v_sync", "tap2v_extensions"}


def build(target, env):
    cmd = ["cargo", "test", "--no-run", "--locked", "--lib", "--tests", "--all-features",
           "-p", "tap2v-core", "-p", "tap2v-sync", "-p", "tap2v-extensions",
           "--target", target, "--message-format=json-render-diagnostics"]
    files = {}
    for line in sp.check_output(cmd, cwd=ROOT, env=env).splitlines():
        item = json.loads(line)
        if item.get("executable") and item["profile"]["test"]:
            name = item["target"]["name"]
            if name in files or not re.fullmatch(r"[A-Za-z0-9_]+", name):
                raise ValueError(f"Unexpected test target: {name}")
            files[name] = Path(item["executable"])
    if missing := TARGETS.difference(files):
        raise ValueError(f"Missing test targets: {sorted(missing)}")
    return sorted(files.items())


def check_results(name, log):
    # A crash-recovery test can start an identically named test in a child.
    # Its "running 1 test" may be interleaved with the parent's progress line.
    cases = re.findall(r"^test (\S+) \.\.\. (?:\s*running 1 test\s+)?ok\s*$", log, re.M)
    summary = re.findall(r"^test result: ok\. (\d+) passed; 0 failed; 0 ignored; "
                         r"0 measured; 0 filtered out;", log, re.M)
    if (summary != [str(len(cases))] or len(cases) != len(set(cases))
            or (not cases and name != "tap2v_extensions")):
        raise ValueError(f"Incomplete mobile test output: {name}")
    return cases


def run(name, command, env):
    print(f"Running {name}", flush=True)
    proc = sp.run([*command, "--test-threads=1"], env=env, text=True, timeout=180,
                  stdout=sp.PIPE, stderr=sp.STDOUT)
    try:
        proc.check_returncode()
        cases = check_results(name, proc.stdout)
    except (sp.CalledProcessError, ValueError):
        print(proc.stdout, flush=True)
        raise
    for case in cases:
        print(f"test {case} ... ok", flush=True)
    return len(cases)


def ios(udid, env):
    devices = json.loads(sp.check_output(["xcrun", "simctl", "list", "devices", "-j"],
                                         env=env, timeout=60))["devices"]
    if not any(d["udid"] == udid and d["state"] == "Booted" and d["name"].startswith("Tap2V-QA-")
               for group in devices.values() for d in group):
        raise ValueError("Use a booted Tap2V-QA-... simulator")
    files = build("aarch64-apple-ios-sim", env)
    env["SIMCTL_CHILD_RUST_TEST_THREADS"] = "1"
    total = 0
    with tempfile.TemporaryDirectory(prefix="ios-tests-", dir=ROOT / "target") as tmp:
        for name, source in files:
            binary = Path(tmp) / name
            shutil.copy2(source, binary)
            total += run(name, ["xcrun", "simctl", "spawn", udid, binary], env)
    return total


def android(serial, env):
    if not re.fullmatch(r"emulator-\d+", serial):
        raise ValueError("An Android emulator serial is required")
    sdk = Path(env.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
    ndk = Path(env.get("ANDROID_NDK_HOME", sdk / "ndk/29.0.14206865"))
    tools = ndk / "toolchains/llvm/prebuilt" / env.get("ANDROID_NDK_HOST", "darwin-x86_64") / "bin"
    adb = [sdk / "platform-tools/adb", "-s", serial]

    def invoke(*args):
        return sp.check_output([*adb, *args], text=True, env=env, timeout=90).strip()

    def shell(*args):
        return invoke("shell", "-T", *args)

    if (invoke("emu", "avd", "name").splitlines()[:1] != ["Tap2VPhone"]
            or shell("getprop", "ro.kernel.qemu") != "1"
            or shell("getprop", "ro.product.cpu.abi") != "arm64-v8a"):
        raise ValueError("Use the disposable Tap2VPhone arm64 AVD")
    cc = str(tools / "aarch64-linux-android29-clang")
    env.update(CC_aarch64_linux_android=cc, AR_aarch64_linux_android=str(tools / "llvm-ar"),
               CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=cc)
    files = build("aarch64-linux-android", env)
    work = "/data/local/tmp/tap2v-tests-" + uuid.uuid4().hex
    shell("mkdir", "-m", "700", work)
    total = 0
    try:
        for name, source in files:
            binary = work + "/" + name
            invoke("push", source, binary)
            if shell("sha256sum", binary).split()[0] != hashlib.sha256(source.read_bytes()).hexdigest():
                raise ValueError(f"Unexpected device binary: {name}")
            shell("chmod", "700", binary)
            total += run(name, [*adb, "shell", "-T", "TMPDIR=" + work, "RUST_TEST_THREADS=1",
                                binary], env)
    finally:
        shell("rm", "-rf", work)
    return total


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    devices = parser.add_mutually_exclusive_group(required=True)
    devices.add_argument("--simulator", metavar="UDID")
    devices.add_argument("--emulator", metavar="SERIAL")
    args = parser.parse_args()
    env = {k: v for k, v in os.environ.items() if not k.startswith(("SIMCTL_CHILD_", "TAP2V_TEST_"))}
    env.setdefault("CARGO_BUILD_JOBS", "1")
    if args.simulator:
        print(f"iOS test suites complete ({ios(args.simulator, env)})")
    else:
        print(f"Android test suites complete ({android(args.emulator, env)})")
