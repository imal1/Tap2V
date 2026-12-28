#!/usr/bin/env python3
"""Run the release benchmarks without overwriting older runs, including failures."""
import argparse
from datetime import datetime
import json
import math
import os
from pathlib import Path
import runpy
import subprocess as sp
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SIZES = (10000, 100000)
SAMPLES = 1000
BUDGET = 30.0
# The stage names match Library.capture_observed. All offsets use the same
# monotonic clock as the original complete private-clipboard sample.
CAPTURE_STAGES = {
    "read": "读取剪贴板", "post": "投递事件", "delivery": "等待事件处理",
    "decoded": "解析剪贴板事件", "validate": "检查数据与计算指纹", "begin": "开始事务",
    "digest": "查重及隐私过滤", "insert": "写入数据库", "commit": "提交事务",
    "index": "更新索引",
}
MAC_CAPTURE_STAGES = {
    "tick": "等待下一轮采集", "scan": "处理窗口和后台事件", "header": "读取剪贴板类型",
    "decoded": "检查来源与读取正文",
    **{key: CAPTURE_STAGES[key] for key in ("validate", "begin", "digest", "insert", "commit", "index")},
}


def duration(value):
    return type(value) in (int, float) and math.isfinite(value) and value >= 0


def save_checkpoint(path, data, *, indent=None):
    # A stop while serializing the second history size must not truncate
    # the completed first size. Keep the replacement on the same volume.
    stream = tempfile.NamedTemporaryFile(dir=path.parent, mode="w", encoding="utf-8", delete=False)
    pending = Path(stream.name)
    try:
        with stream:
            json.dump(data, stream, ensure_ascii=False, indent=indent, allow_nan=False)
            stream.write("\n")
        pending.replace(path)
    except BaseException:
        pending.unlink(missing_ok=True)
        raise


def capture_parts(row):
    mac = "mac_capture_offsets_ms" in row
    if mac and "capture_offsets_ms" in row:
        raise ValueError("ambiguous capture stages")
    if not mac and "capture_offsets_ms" not in row:
        return {}
    stages = MAC_CAPTURE_STAGES if mac else CAPTURE_STAGES
    offsets = row["mac_capture_offsets_ms" if mac else "capture_offsets_ms"]
    if (not isinstance(offsets, dict) or set(offsets) != set(stages)
            or "native_write_ms" not in row or "before_frame_ms" not in row):
        raise ValueError("incomplete capture stage data")
    last = row["native_write_ms"]
    parts = {"写入剪贴板": last}
    for key, label in [*stages.items(), ("before", "面板更新与请求绘制"), ("draw", "等待和绘制")]:
        totals = (row["before_frame_ms"] if key == "before" else
                  row["samples"] if key == "draw" else offsets[key])
        if len(totals) != SAMPLES or any(not duration(end) or start > end
                                         for start, end in zip(last, totals)):
            raise ValueError(f"inconsistent clipboard offsets for {key}")
        parts[label] = [end - start for start, end in zip(last, totals)]
        last = totals
    return parts


def validate(rows, expected, *, ios=False):
    if len(rows) != expected:
        raise ValueError(f"expected {expected} operations, got {len(rows)}")
    if ios or any("keyboard_inset_ms" in row for row in rows):
        # The 5 s wait in focused mode is not an upper bound on an observed
        # callback. A delayed simulator can report a longer, valid failure.
        if [i for i, row in enumerate(rows) if "keyboard_inset_ms" in row] != [2]:
            raise ValueError("expected one keyboard observation on search")
        inset = rows[2]["keyboard_inset_ms"]
        if not duration(inset) or inset == 0:
            raise ValueError("missing or invalid keyboard transition time")
    if any("appkit_peer" in row or "独立 AppKit" in row["name"] or "独立 NSTextView" in row["name"]
           for row in rows):
        if (len(rows) != 4 or not all(row.get("appkit_peer") is True and row.get("mode") == "metal"
                                     for row in rows)
                or "独立 AppKit" not in rows[1]["name"] or "native_write_ms" not in rows[1]
                or "独立 NSTextView" not in rows[3]["name"]):
            raise ValueError("incomplete AppKit round trip")
    seen = set()
    for row in rows:
        if row["name"] in seen:
            raise ValueError("duplicate operation")
        seen.add(row["name"])
        raw = row["samples"]
        if len(raw) != SAMPLES or row["n"] != SAMPLES:
            raise ValueError("partial run")
        if any(not duration(t) for t in raw):
            raise ValueError("invalid duration")
        # Sub-stage timestamps run on the same clock as the total. They
        # supplement the latency budget and never replace its end point.
        if "ack_received_ms" in row:
            ack = row["ack_received_ms"]
            if len(ack) != SAMPLES or any(not duration(a) or a > t for a, t in zip(ack, raw)):
                raise ValueError("inconsistent confirmation timestamp")
        previous = raw
        for key in ("before_frame_ms", "native_write_ms"):
            if key in row:
                part = row[key]
                if len(part) != len(raw) or any(not duration(elapsed) or elapsed > total
                                                 for elapsed, total in zip(part, previous)):
                    raise ValueError(f"inconsistent {key}")
                previous = part
        capture_parts(row)
        ordered = sorted(raw)
        for p, key in [(50, "p50"), (95, "p95"), (99, "p99"), (100, "max")]:
            value = ordered[math.ceil(SAMPLES * p / 100) - 1]
            if not duration(row[key]) or abs(row[key] - value) > 0.00051:
                raise ValueError(f"invalid {key}")
        if type(row["over"]) is not int or sum(t > BUDGET for t in raw) != row["over"]:
            raise ValueError("invalid failure count")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--ui", choices=["window", "scene", "metal", "d3d", "none", "both"], default="window",
                        help="window requires an unobstructed desktop. scene skips presentation. metal/d3d read back offscreen pixels")
    parser.add_argument("--reports", type=Path, default=ROOT / "target" / "reports")
    parser.add_argument("--appkit-peer", action="store_true",
                        help="time a separate AppKit process using a private pasteboard with --only ui --ui metal")
    parser.add_argument("--mac-present", action="store_true",
                        help="build a separate renderer probe and measure displayed Metal drawables")
    parser.add_argument("--mac-visible", action="store_true",
                        help="also follow subsequent drawables on the same layer until one is visible")
    parser.add_argument("--mac-burst", action="store_true",
                        help="measure first drawables without waiting for a presentation callback before the next command")
    parser.add_argument("--mac-prepared", type=Path,
                        help="use probes built in advance by scripts/mac-present.py --prepare")
    parser.add_argument("--emulator", help="also run an isolated Android pair via this AVD serial")
    parser.add_argument("--simulator", help="also pair with a running Tap2V-QA- iOS simulator")
    parser.add_argument("--wine-peer", type=Path, help="also test the Windows x64 sync peer in Wine")
    parser.add_argument("--guest-links", action="store_true",
                        help="measure only the links between the selected simulator, emulator and Wine peers")
    parser.add_argument("--remote-only", action="store_true",
                        help="skip the second host process when measuring an external client")
    parser.add_argument("--only", choices=["core", "ui", "paired", "receive", "all"], default="all")
    parser.add_argument("--peer-history", choices=["both", "live", "reopen"], default="both",
                        help="paired tests immediately after history seeding and/or on reopened data")
    parser.add_argument("--transport", choices=["both", "exchange", "service"], default="both",
                        help="with production idle scheduling, directly connected, or both")
    parser.add_argument("--wine-qa", type=Path, help="Windows QA executable for a Wine compatibility run")
    parser.add_argument("--wine", type=Path, help="Wine launcher, only used with --wine-qa")
    a = parser.parse_args()
    if a.guest_links and (a.only != "paired" or a.remote_only or
                          sum(map(bool, (a.simulator, a.emulator, a.wine_peer))) < 2):
        parser.error("--guest-links needs --only paired and at least two guests, without --remote-only")
    if a.remote_only and not (a.simulator or a.emulator or a.wine_peer):
        parser.error("--remote-only needs an external sync peer")
    if bool(a.wine_qa) != bool(a.wine) or (a.wine_qa and a.only != "ui"):
        parser.error("use --wine and --wine-qa together with --only ui")
    if a.ui == "d3d" and (not a.wine_qa and os.name != "nt" or a.only not in ("all", "ui")):
        parser.error("--ui d3d requires a Windows or Wine UI build")
    if a.ui == "metal" and (sys.platform != "darwin" or a.wine_qa or a.only not in ("all", "ui")):
        parser.error("--ui metal requires the macOS UI")
    if a.appkit_peer and (a.only != "ui" or a.ui != "metal"):
        parser.error("--appkit-peer requires --only ui --ui metal")
    if a.mac_visible and a.mac_burst:
        parser.error("--mac-visible needs a stable observation interval between events")
    a.mac_present |= a.mac_visible or a.mac_burst
    if a.mac_prepared and not a.mac_present:
        parser.error("--mac-prepared requires a Metal presentation mode")
    if a.mac_present and (sys.platform != "darwin" or a.wine_qa or a.only != "ui" or a.ui != "window"):
        parser.error("--mac-present requires --only ui --ui window on macOS")
    if a.wine_qa:
        a.wine_qa = a.wine_qa.resolve(strict=True)
        a.wine = a.wine.resolve(strict=True)
    os.chdir(ROOT)
    a.reports.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime("bench-%Y%m%d-%H%M%S-"),
                                   dir=a.reports.resolve()))
    print(output, flush=True)
    failures = []
    timings = []
    rows = []
    targets = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    suffix = ".exe" if os.name == "nt" else ""
    cargo = ["cargo", "build", "--release", "--locked"]
    ui = a.ui != "none" and a.only in ("all", "ui")
    paired = a.only in ("all", "paired")
    if a.only == "ui" and not ui:
        parser.error("--ui none cannot be used with --only ui")

    def run(name, cmd, expected, env=None, peer=False):
        print(name, flush=True)
        data = output / f"{name}.json"
        try:
            with (output / f"{name}.log").open("wb") as log:
                if peer:
                    result = sp.run([*cmd, "--output", data], stdout=log, stderr=log, timeout=1800)
                    if not data.is_file():
                        raise ValueError(f"no completed peer pair (exit {result.returncode}), see {name}.log")
                else:
                    with data.open("wb") as destination:
                        result = sp.run(cmd, env=env, stdout=destination, stderr=log, timeout=600)
            result_rows = json.loads(data.read_text())
            validate(result_rows, expected)
            if env and sys.platform == "darwin" and not a.wine_qa and "mac_capture_offsets_ms" not in result_rows[1]:
                raise ValueError("missing macOS clipboard measurements")
            if env and any(("mac_present" in row) != (a.mac_present and i < 3)
                           for i, row in enumerate(result_rows)):
                raise ValueError("unexpected presentation observer configuration")
            if env and any(("mac_follow" in row) != (a.mac_visible and i < 3)
                           for i, row in enumerate(result_rows)):
                raise ValueError("unexpected follow-up drawable observations")
            if env and a.mac_present:
                cadence = "follow" if a.mac_visible else "burst" if a.mac_burst else "present"
                if any(row.get("mac_cadence") != cadence for row in result_rows[:3]):
                    raise ValueError("the presentation probe used a different cadence")
            for row in result_rows:
                if peer and ("ack_received_ms" in row) != name.startswith("paired-"):
                    raise ValueError("unexpected or missing confirmation timestamps")
                if env and env.get("TAP2V_BENCH_MODE") != row.get("mode"):
                    raise ValueError("different measurement mode")
                if env and row.get("appkit_peer", False) is not a.appkit_peer:
                    raise ValueError("unexpected AppKit peer configuration")
                timings.append({"name": row["name"], "metrics": {
                    "P50": row["p50"], "P95": row["p95"], "P99": row["p99"], "Max": row["max"]},
                    "status": "failed" if row["over"] else "passed",
                    "context": f'{name} · {row["over"]}/{row["n"]} > {BUDGET:g} ms'})
                rows.append({k: row[k] for k in ("name", "n", "p50", "p95", "p99", "max", "over")} |
                            {"source": data.name})
            if result.returncode or any(r["over"] for r in result_rows):
                failures.append({"name": name, "reason": "budget" if any(
                    r["over"] for r in result_rows) else "exit", "exit": result.returncode})
        except (OSError, ValueError, KeyError, TypeError, sp.TimeoutExpired) as exc:
            failures.append({"name": name, "reason": str(exc)})
        for filename, content in [("summary", rows), ("timings", timings), ("failures", failures)]:
            save_checkpoint(output / f"{filename}.json", content, indent=2)

    if a.only in ("all", "core", "paired", "receive"):
        sp.run(cargo + ["-p", "tap2v-sync", "--features", "qa", "--example", "performance"], check=True)
    if a.only in ("all", "core"):
        run("core", [targets / "release/examples" / ("performance" + suffix)], 10)
    if a.only == "receive":
        run("receive", [targets / "release/examples" / ("performance" + suffix), "--receive"], 24)
    if paired:
        peers = [sys.executable, ROOT / "scripts/peer-benchmark.py"]
        clients = {} if a.remote_only else {"host": []}
        if a.emulator:
            sp.run([ROOT / "scripts/package-android.sh", "--peer"], check=True)
            clients["android"] = ["--emulator", a.emulator]
        if a.simulator:
            sp.run(["cargo", "build", "--locked", "--profile", "mobile", "--target",
                    "aarch64-apple-ios-sim", "-p", "tap2v-sync", "--features", "qa",
                    "--example", "performance"], check=True)
            clients["ios"] = ["--simulator", a.simulator]
        if a.wine_peer:
            sp.run([ROOT / "scripts/package-windows.sh", "--peer"], check=True)
            clients["wine"] = ["--wine-peer", a.wine_peer.resolve(strict=True)]
        if a.guest_links:
            # Android reaches a loopback listener via the emulator NAT, so
            # always make the emulator the dialing side for these pairs.
            clients = {f"{server}_{client}": [f"--listen-{server}", clients[server][1], *clients[client]]
                       for server, client in (("ios", "android"), ("wine", "android"), ("ios", "wine"))
                       if server in clients and client in clients}
        for variant in (["live", "reopen"] if a.peer_history == "both" else [a.peer_history]):
            flag = ["--reopen"] if variant == "reopen" else []
            suffix_report = "-reopen" if flag else ""
            for mode in (["exchange", "service"] if a.transport == "both" else [a.transport]):
                extra = ["--service"] if mode == "service" else []
                prefix = "service-" if extra else "paired-"
                for label, options in clients.items():
                    run(prefix + label + suffix_report, peers + flag + extra + options, 4, peer=True)
    if ui:
        if a.wine_qa:
            prefix = "wine-"
            executable = [a.wine, a.wine_qa]
        elif a.mac_present:
            probe = runpy.run_path(str(Path(__file__).with_name("mac-present.py")))
            prefix = ""
            if a.mac_prepared:
                cadence = "follow" if a.mac_visible else "burst" if a.mac_burst else "present"
                executable = [probe["prepared"](a.mac_prepared, cadence)]
            else:
                executable = [probe["build"](follow=a.mac_visible, burst=a.mac_burst)]
        else:
            prefix = "windows-" if os.name == "nt" else ""
            features = {"metal":"metal-qa", "d3d":"d3d-qa"}.get(a.ui, "qa")
            sp.run(cargo + ["-p", "tap2v", "--bin", "tap2v", "--features", features], check=True)
            executable = [targets / "release" / ("tap2v" + suffix)]
        for mode in (["window", "scene"] if a.ui == "both" else [a.ui]):
            for count in SIZES:
                run(f"{prefix}{mode}-{count}", [*executable, "--benchmark-ui"],
                    4, {**os.environ, "TAP2V_BENCH_SIZE": str(count), "TAP2V_BENCH_MODE": mode,
                        "TAP2V_BENCH_APPKIT": "1" if a.appkit_peer else "0"})
        if a.mac_present and len(rows) == 8:
            result = probe["inspect"](output)
            if result:
                failures.append(dict(name="mac-present", reason="budget" if result == 1 else "missing"))
                (output / "failures.json").write_text(json.dumps(failures, indent=2) + "\n")
    print(f"{len(rows)} operations, {sum(r['n'] for r in rows)} samples, "
          f"{sum(r['over'] for r in rows)} over {BUDGET:g} ms, {len(failures)} failed checks", flush=True)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
