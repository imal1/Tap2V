#!/usr/bin/env python3
"""Run isolated frontmost GPUI measurements on a dedicated Android or iOS simulator."""
import argparse
import hashlib
from datetime import datetime
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

from benchmark import BUDGET, ROOT, SIZES, validate

PACKAGE = "app.tap2v"


def android(serial, cadence):
    if not serial.startswith("emulator-"):
        raise ValueError("A dedicated emulator is required")
    sdk = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
    adb = [sdk / "platform-tools/adb", "-s", serial]
    sp.run(adb + ["wait-for-device"], check=True, timeout=45)
    if sp.check_output(adb + ["shell", "getprop", "ro.kernel.qemu"]).strip() != b"1":
        raise ValueError("Not an emulator")
    apk = ROOT / "dist/android-qa-arm64-v8a/Tap2V.apk"
    # ADB streamed installation can lose its last status message even after
    # Package Manager commits. Verify the installed APK in either case.
    expected = hashlib.sha256(apk.read_bytes()).hexdigest()
    def installed():
        path = sp.run(adb + ["shell","pm","path",PACKAGE], text=True,
                      stdout=sp.PIPE, check=False).stdout.strip()
        if not path.startswith("package:"):
            return False
        actual = sp.check_output(adb + ["shell","sha256sum",path.splitlines()[0][8:]], text=True)
        return actual.split()[0] == expected
    if not installed():
        sp.run(adb + ["install", "--no-incremental", "-r", apk], timeout=150)
        if not installed():
            raise RuntimeError("The installed APK does not match the QA build")
    access = adb + ["shell", "run-as", PACKAGE]
    sp.run(access + ["id"], check=True, stdout=sp.DEVNULL)

    def measure(n, output):
        sp.run(adb + ["shell", "am", "force-stop", PACKAGE], check=True)
        target = "cache/qa-result.json"
        sp.run(access + ["rm", "-f", target], check=True)
        sp.run(adb + ["shell", "am", "start", "-W", "-n", PACKAGE + "/.MainActivity",
                      "--ei", "tap2v.qa.rows", str(n), "--ez", "tap2v.qa.settled", str(cadence == "settled").lower()],
               check=True, timeout=40)
        deadline = time.monotonic() + 600
        while time.monotonic() < deadline:
            time.sleep(1)
            if sp.run(access + ["test", "-f", target], stdout=sp.DEVNULL).returncode == 0:
                data = sp.check_output(adb + ["exec-out", "run-as", PACKAGE, "cat", target])
                with (output / f"gfxinfo-{n}.log").open("wb") as log:
                    sp.run(adb + ["shell", "dumpsys", "gfxinfo", PACKAGE], stdout=log)
                sp.run(adb + ["shell", "am", "force-stop", PACKAGE], check=True)
                return json.loads(data)
            if sp.run(adb + ["shell", "pidof", PACKAGE], stdout=sp.DEVNULL).returncode:
                raise RuntimeError("Android app exited before finishing measurements")
        raise TimeoutError("Android benchmark did not return a report")

    return "Android", measure


def ios(udid, cadence):
    sim = ["xcrun", "simctl"]
    app = ROOT / "dist/ios-simulator-qa-arm64/Tap2V.app"
    inventory = json.loads(sp.check_output(sim + ["list", "devices", "-j"]))["devices"]
    if not any(d["udid"] == udid and d["state"] == "Booted"
               for runtime, devices in inventory.items() if ".iOS-" in runtime for d in devices):
        raise ValueError("Specify the UDID of a booted iOS simulator")
    sp.run(sim + ["install", udid, app], check=True)
    installed = Path(sp.check_output(sim + ["get_app_container", udid, PACKAGE, "app"], text=True).strip())
    if hashlib.sha256((app / "Tap2V").read_bytes()).digest() != hashlib.sha256((installed / "Tap2V").read_bytes()).digest():
        raise RuntimeError("The installed app does not match the iOS QA build")
    home = Path(sp.check_output(sim + ["get_app_container", udid, PACKAGE, "data"], text=True).strip())

    def measure(n, output):
        target = home / "tmp" / "qa-result.json"
        target.unlink(missing_ok=True)
        launch = sp.check_output(sim + ["launch", "--terminate-running-process", udid, PACKAGE, "--benchmark-ui"],
                                 env={**os.environ, "SIMCTL_CHILD_TAP2V_BENCH_SIZE": str(n),
                                      "SIMCTL_CHILD_TAP2V_INPUT_CADENCE": cadence}, text=True)
        pid = int(launch.strip().rsplit(": ", 1)[1])
        if pid <= 1:
            raise RuntimeError("Missing simulator process identifier")
        deadline = time.monotonic() + 600
        while time.monotonic() < deadline:
            if target.is_file():
                return json.loads(target.read_text())
            try:
                os.kill(pid, 0)  # Simulator runs the app as a local process.
            except ProcessLookupError:
                if target.is_file():
                    return json.loads(target.read_text())
                raise RuntimeError("iOS exited before returning the report")
            time.sleep(1)
        raise TimeoutError("iOS benchmark did not return a report")

    return "iOS", measure


def main():
    parser = argparse.ArgumentParser()
    selector = parser.add_mutually_exclusive_group(required=True)
    selector.add_argument("--emulator")
    selector.add_argument("--simulator")
    selector.add_argument("--ios-raw", type=Path,
                          help="Rebuild a separate report from recorded iOS data without running a simulator.")
    parser.add_argument("--reports", type=Path, default=ROOT / "target/reports")
    parser.add_argument("--cadence", choices=["burst", "settled", "focused"], default="burst",
                        help="Android settled waits for the last commit. iOS focused requests the keyboard before typing.")
    parser.add_argument("--sizes", nargs="+", type=int, choices=SIZES, default=SIZES)
    args = parser.parse_args()
    if not args.emulator and args.cadence == "settled":
        parser.error("settled requires the Android swap-chain callback")
    if args.emulator and args.cadence == "focused":
        parser.error("focused requires the iOS software keyboard")
    args.reports.mkdir(parents=True, exist_ok=True)
    now = datetime.now().strftime("mobile-%Y%m%d-%H%M%S-")
    out = Path(tempfile.mkdtemp(prefix=now, dir=args.reports.resolve()))
    print(out, flush=True)
    if args.ios_raw:
        platform = "iOS"

        def measure(count, output):
            return json.loads((args.ios_raw / f"iOS-{count}.json").read_text())
    else:
        platform, measure = android(args.emulator, args.cadence) if args.emulator else ios(args.simulator, args.cadence)
    summary, timings, failures = [], [], []
    for count in args.sizes:
        try:
            rows = measure(count, out)
            path = out / f"{platform}-{count}.json"
            path.write_text(json.dumps(rows, ensure_ascii=False) + "\n")
            validate(rows, 7 if args.emulator else 4, ios=platform == "iOS")
            for r in rows:
                if r.get("cadence") != args.cadence:
                    raise ValueError("Incorrect measurement cadence")
                if not r["name"].startswith(f"{count} ·") or r["mode"] != "window":
                    raise ValueError("Incorrect fixture or mode")
                pace = ("逐次" if args.cadence == "settled" else "连续") + " · " if args.emulator else ""
                if platform == "iOS":
                    pace = "先聚焦 · " if args.cadence == "focused" else "连续 · "
                    if "keyboard_inset_ms" in r:
                        interval = r["keyboard_inset_ms"]
                        if interval > BUDGET:
                            failures.append({"name":path.name, "reason":"initial keyboard inset",
                                             "ms":interval})
                label = f"{platform} · " + pace + r["name"]
                summary.append({k: r[k] for k in ("n","p50","p95","p99","max","over")} |
                               {"name":label, "source":path.name})
                timings.append({"name":label,"metrics":{
                    "P50":r["p50"],"P95":r["p95"],"P99":r["p99"],"Max":r["max"]},
                    "status":"failed" if r["over"] else "passed",
                    "context":f'{r["over"]}/{r["n"]} > {BUDGET:g} ms'})
            if any(r["over"] for r in rows):
                failures.append({"name":path.name, "reason":"budget"})
        except (ValueError, RuntimeError, TimeoutError, sp.SubprocessError, OSError) as e:
            failures.append({"name":str(count),"reason":str(e)})
        for key, data in [("summary", summary), ("timings", timings), ("failures", failures)]:
            (out / (key + ".json")).write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
        print(f"{platform} {count}, total samples {sum(r['n'] for r in summary)}, failures {len(failures)}",
              flush=True)
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
