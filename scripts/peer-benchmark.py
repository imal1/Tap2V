#!/usr/bin/env python3
"""Verify both directions on disposable profiles. With --emulator, use a dedicated running AVD."""
import argparse
import json
import os
import shutil
import tempfile
from pathlib import Path
import subprocess as sp
from concurrent.futures import ThreadPoolExecutor
import sys
import uuid
from benchmark import SIZES, save_checkpoint, validate

parser = argparse.ArgumentParser()
endpoint = parser.add_mutually_exclusive_group()
endpoint.add_argument("--emulator", help="serial of an isolated test emulator, e.g. emulator-5582")
endpoint.add_argument("--simulator", help="UDID of a running Tap2V-QA- iOS simulator")
endpoint.add_argument("--wine-peer", type=Path, help="Wine launcher for the Windows x64 sync executable")
listener = parser.add_mutually_exclusive_group()
listener.add_argument("--listen-ios", help="run the listening peer inside a Tap2V-QA- iOS simulator")
listener.add_argument("--listen-wine", type=Path, help="run the listening Windows peer in Wine")
parser.add_argument("--sizes", nargs="+", type=int, choices=SIZES, default=SIZES)
parser.add_argument("--output", type=Path, required=True)
parser.add_argument("--reopen", action="store_true", help="reopen a populated database before pairing")
parser.add_argument("--service", action="store_true", help="include real background worker scheduling")
args = parser.parse_args()
if len(set(args.sizes)) != len(args.sizes):
    parser.error("each history size may only be used once")
args.output = args.output.absolute()
if args.listen_wine and not args.emulator:
    parser.error("--listen-wine requires --emulator")
if args.listen_ios and not (args.emulator or args.wine_peer):
    parser.error("--listen-ios requires --emulator or --wine-peer")
home = Path(__file__).resolve().parents[1]
os.chdir(home)
target = Path(os.environ.get("CARGO_TARGET_DIR", home / "target"))
sender = target / "release/examples" / ("performance.exe" if os.name == "nt" else "performance")
guest = target / "aarch64-linux-android/mobile/examples/performance"
sdk = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
adb = [sdk / "platform-tools/adb", "-s", args.emulator]
remote = f"/data/local/tmp/tap2v-test-{uuid.uuid4().hex}"
server = [sender]
client = [sender]
staging = None
host_name = {"darwin": "Mac", "win32": "Windows"}.get(sys.platform, "Host")
guest_name = host_name + " 第二进程"
sim = args.simulator or args.listen_ios
if sim:
    devices = json.loads(sp.check_output(["xcrun", "simctl", "list", "devices", "-j"]))["devices"]
    if not any(d["udid"] == sim and d["state"] == "Booted"
               and d["name"].startswith("Tap2V-QA-")
               for runtime, items in devices.items() if ".iOS-" in runtime for d in items):
        sys.exit("Use a dedicated booted Tap2V-QA- iOS simulator")
    binary = target / "aarch64-apple-ios-sim/mobile/examples/performance"
    # Keep the simulator executable on its local volume, even when the
    # checkout lives on an external drive. All stores are disposable.
    staging = tempfile.TemporaryDirectory(prefix="tap2v-ios-peer-")
    staged = Path(staging.name) / "performance"
    shutil.copy2(binary.resolve(strict=True), staged)
    if binary.read_bytes() != staged.read_bytes():
        sys.exit("Simulator peer binary changed")
    ios_cmd = ["xcrun", "simctl", "spawn", sim, staged]
    if args.listen_ios:
        server, host_name = ios_cmd, "iOS 模拟器"
    else:
        client, guest_name = ios_cmd, "iOS 模拟器"
wine = args.wine_peer or args.listen_wine
if wine:
    binary = target / "x86_64-pc-windows-gnullvm/release/examples/performance.exe"
    wine_cmd = [wine.resolve(strict=True), binary.resolve(strict=True)]
    if args.listen_wine:
        server, host_name = wine_cmd, "Windows (Wine)"
    else:
        client, guest_name = wine_cmd, "Windows (Wine)"
if args.emulator:
    guest_name = "Android 模拟器"
    if not args.emulator.startswith("emulator-"):
        sys.exit("Use an Android emulator created for these tests")
    # A newly started adb server can enumerate a running emulator as offline
    # for the first few hundred milliseconds.
    sp.run(adb + ["wait-for-device"], check=True, timeout=45)
    if sp.check_output(adb + ["shell", "getprop", "ro.kernel.qemu"], text=True, timeout=45).strip() != "1":
        sys.exit("Use an Android emulator created for these tests")
    client = adb + ["shell", "-T", "TMPDIR=/data/local/tmp", remote]
report = []
try:
    if args.emulator:
        sp.run(adb + ["push", guest, remote], check=True, timeout=60, stdout=sys.stderr)
    for rows in args.sizes:
        procs = []
        readers = ThreadPoolExecutor(max_workers=2)
        try:
            for cmd in [server + ["host", str(rows)], client + ["guest", str(rows)]]:
                if args.reopen:
                    cmd.append("--reopen")
                if args.service:
                    cmd.append("--service")
                procs.append(sp.Popen(cmd, stdin=sp.PIPE, stdout=sp.PIPE, text=True))
            host, device = procs
            ready = [readers.submit(p.stdout.readline) for p in procs]
            left, right = (r.result(timeout=600).strip() for r in ready)
            if not all(line.startswith("tap2v1@") for line in [left, right]):
                raise RuntimeError("Benchmark endpoints did not finish initialization")
            if args.emulator:
                left = left.replace("127.0.0.1", "10.0.2.2")
            for process, code in [(host, right), (device, left)]:
                process.stdin.write(code + "\n")
                process.stdin.flush()
            outputs = [readers.submit(p.stdout.readline) for p in procs]
            for process, result, direction in zip(procs, outputs, ("主机 → 客机", "客机 → 主机")):
                res = result.result(timeout=240)
                if process.wait(timeout=240):
                    raise RuntimeError("Benchmark did not finish")
                metrics = json.loads(res)
                validate(metrics, 1)
                m = metrics[0]
                if m["name"] != f"{rows} · {direction}" or ("ack_received_ms" in m) == args.service:
                    raise RuntimeError("Unexpected peer direction, scale or acknowledgement")
                m["name"] = m["name"].replace("主机", host_name).replace("客机", guest_name)
                m["name"] += " · 已有历史" if args.reopen else " · 连续写入后"
                m["name"] += " · 服务" if args.service else " · 直连"
                report.append(m)
            # Only publish complete, independently verified round trips.
            save_checkpoint(args.output, report)
            print(f"{rows} rows · both receiver databases reopened and verified", file=sys.stderr)
        finally:
            for p in procs:
                if p.poll() is None:
                    p.kill()
                p.wait()
            readers.shutdown()
finally:
    if staging:
        staging.cleanup()
    if args.emulator:
        sp.run(adb + ["shell", "rm", "-f", remote], check=True, timeout=30)
if any(r["over"] for r in report):
    sys.exit("30 ms latency budget exceeded, see the per-sample report")
