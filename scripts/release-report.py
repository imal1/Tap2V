#!/usr/bin/env python3
"""Recheck packages and raw measurements, and publish a compact local evidence directory."""
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
from zipfile import ZipFile
import argparse
import csv
import json
import math
import re
import runpy
import shutil
import subprocess as sp
import sys
import tempfile

from benchmark import ROOT, BUDGET, CAPTURE_STAGES, MAC_CAPTURE_STAGES, SIZES, SAMPLES, capture_parts, validate

PACKAGES = {
    "macos-arm64": ("macOS · Apple Silicon", "Tap2V-arm64.zip"),
    "macos-x86_64": ("macOS · Intel", "Tap2V-x86_64.zip"),
    "windows-x86_64": ("Windows · x64", "Tap2V-x86_64.zip"),
    "ios-device-arm64": ("iOS · arm64", "Tap2V-unprovisioned.ipa"),
    "ios-simulator-arm64": ("iOS · 模拟器", "Tap2V-simulator.zip"),
    "android-arm64-v8a": ("Android · arm64", "Tap2V.apk"),
}
LOGS = {
    "timing-tests": "验收报告复核",
    "package-checks": "分发包",
    "workspace": "Rust",
    "native-mac": "macOS · 开发构建",
    "title-responses": "macOS · 链接标题",
    "background-mac": "macOS · 后台启动",
    "package-mac-arm64": "macOS · Apple Silicon 签名包",
    "package-mac-x86_64": "macOS · Intel 签名包 / Rosetta",
    "exercise": "GPUI",
    "mac-frames": "macOS · Metal 离屏界面",
    "windows-tests": "Windows · Wine",
    "wine-exercise": "Windows · Wine 兼容包",
    "wine-frames": "Windows · Wine D3D11 离屏界面",
    "interop-local": "同机四节点同步",
    "interop": "四端互通 · Mac、模拟器及 Wine",
    "android-tests": "Android · AVD",
    "android-release-tests": "Android · Release",
    "android-shared": "Android · Rust 共享库",
    "ios-tests": "iOS · 模拟器",
    "ios-shared": "iOS · Rust 共享库",
    "ios-keyboard": "iOS · 键盘扩展",
    "ios-pinyin": "iOS · 系统拼音",
    "ios-link": "iOS · 深链接",
    "ios-native": "iOS · 专用剪贴板",
}


def load(file):
    return json.loads(file.read_text())


def save(file, data):
    file.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")


def check(value, message):
    if not value:
        raise ValueError(message)


def bundles(out):
    inventory, sizes, manifest = [], [], []
    for key, (label, archive) in PACKAGES.items():
        base = ROOT / "dist" / key
        measure = load(base / "size.json")
        if archive.endswith(".ipa") and (base / "Tap2V.app/embedded.mobileprovision").is_file():
            archive = "Tap2V.ipa"
        sealed = base / archive
        check(sealed.stat().st_size == measure["download"], f"stale download size for {key}")
        with ZipFile(sealed) as z:
            check(z.testzip() is None, f"damaged archive for {key}")
            if archive.endswith(".apk"):
                size = sealed.stat().st_size + sum(f.file_size - f.compress_size for f in z.infolist())
                check("lib/arm64-v8a/libtap2v.so" in z.namelist(), "missing Android library")
            else:
                package = base / measure["package"]
                files = [p for p in package.rglob("*") if p.is_file() and not p.is_symlink()]
                expected = {}
                for item in files:
                    name = ("Payload/" if archive.endswith(".ipa") else "") + item.relative_to(base).as_posix()
                    expected[name] = item.stat().st_size
                    check(z.read(name) == item.read_bytes(), f"wrong version in archive: {name}")
                paths = [f.filename for f in z.infolist() if not f.is_dir()
                         and not f.filename.startswith("__MACOSX/")]
                check(paths and sorted(paths) == sorted(expected), f"incorrect members in {key}")
                size = sum(expected.values())
        check(size == measure["bytes"] == sum(f["size"] for f in measure["files"]), f"stale size for {key}")
        check(size <= 10_000_000 and measure["pass"], f"{key} exceeds 10 MB")
        digest = sha256(sealed.read_bytes()).hexdigest()
        rel = sealed.relative_to(ROOT / "dist").as_posix()
        manifest.append(f"{digest}  {rel}")
        inventory.append({"name": label, "archive": rel, "sha256": digest,
                          "installed": size, "download": measure["download"], "files": measure["files"]})
        sizes.append({"path":label,"size":size})
    save(out / "packages.json", inventory)
    save(out / "sizes.json", sizes)
    (out / "SHA256SUMS").write_text("\n".join(manifest) + "\n")


# Successful rows can be present even if the process stopped before its final test.
COMPLETED = {
    "timing-tests": "Timing report checks complete",
    "package-checks": "Package checks complete",
    "workspace": "Workspace tests complete",
    "native-mac": "private pasteboard smoke passed",
    "title-responses": "Title response checks complete",
    "background-mac": "Tap2V panel ready",
    "package-mac-arm64": "Tap2V panel ready",
    "package-mac-x86_64": "Tap2V panel ready",
    "exercise": "test independent_pinned_window ... ok",
    "mac-frames": "Metal fixture suite complete",
    "windows-tests": "Windows test suites complete",
    "wine-exercise": "test independent_pinned_window ... ok",
    "wine-frames": "D3D11 fixture suite complete",
    "interop-local": "Native stores converged",
    "interop": "Cross-platform stores converged",
    "android-tests": "test crop_and_mark_with_touch_input ... ok",
    "android-release-tests": "test process_survives_launch ... ok",
    "android-shared": "Android test suites complete",
    "ios-tests": "test text_survives_restart ... ok",
    "ios-shared": "iOS test suites complete",
    "ios-keyboard": "test keyboard_does_not_change_history ... ok",
    "ios-pinyin": "test only_committed_chinese_text_stored ... ok",
    "ios-link": "test deep_link_does_not_change_history ... ok",
    "ios-native": "test second_item_concealed_blocked ... ok",
}


def tests(root, out):
    results, groups, gaps = [], [], []
    for entry, scope in LOGS.items():
        file = root / (entry + ".log")
        if not file.is_file():
            gaps.append({"name":scope, "reason":"missing", "log":file.name})
            continue
        log = file.read_text(errors="replace")
        found = re.findall(r"^test (.+?) \.\.\. (ok|ignored|FAILED)\b", log, re.M)
        for name, state in found:
            status = {"ok":"passed","FAILED":"failed","ignored":"skipped"}[state]
            results.append({"name":f"{scope} · {name}", "status":status})
        passed = sum(s == "ok" for _, s in found)
        groups.append({"name":scope,"passed":passed,"total":len(found)})
        complete = any(line.startswith(COMPLETED[entry]) for line in log.splitlines())
        if entry in {"windows-tests", "ios-shared", "android-shared"}:
            complete = f"{COMPLETED[entry]} ({len(found)})" in log.splitlines()
        if entry.startswith("package-mac-"):
            complete = complete and "private pasteboard smoke passed" in log
        if not found or not complete:
            gaps.append({"name":scope, "reason":"incomplete", "log":file.name})
        elif passed != len(found):
            gaps.append({"name":scope, "reason":"failed or skipped", "log":file.name})
    save(out / "tests.json", results)
    save(out / "test-counts.json", groups)
    save(out / "test-gaps.json", gaps)
    return gaps


def metrics(title, values):
    ordered = sorted(values)
    n = len(values)
    over = sum(t > BUDGET for t in values)
    stats = {f"P{p}": round(ordered[math.ceil(p*n/100)-1], 3) for p in (50,95,99)}
    stats["Max"] = round(ordered[-1], 3)
    return {"name": title, "metrics":stats, "status":"failed" if over else "passed",
            "context":f"{over}/{n} > {BUDGET:g} ms"}


def group(file, row):
    if file == "receive.json":
        return "Mac 接收端连续写入", "1 KiB 保存及游标提交"
    if file.startswith("core"):
        return "Mac 核心", row["name"].split(" · ", 1)[-1]
    if file.startswith(("wine-", "windows-")):
        target = "Wine 兼容包" if file.startswith("wine-") else "Windows"
        mode = " D3D11 离屏回读" if "-d3d-" in file else " 场景" if "-scene-" in file else " 窗口"
        return target + mode, row["name"].split(" · ", 1)[-1]
    if file.startswith("metal-"):
        label = "Mac · AppKit 跨进程" if row.get("appkit_peer") else "Mac · Metal 离屏回读"
        return label, row["name"].split(" · ", 1)[-1]
    if file.startswith("scene-") or file.startswith("window-"):
        return ("Mac 场景" if file.startswith("scene-") else "Mac 窗口"), row["name"].split(" · ", 1)[-1]
    if file.startswith(("Android-", "iOS-")):
        label = "Android" if file.startswith("Android") else "iOS"
        part = row["name"].rsplit(" · ", 1)[-1]
        stage = "系统提交" if "Android 帧提交" in part else "应用"
        return f"{label} {stage}", part
    if file.startswith(("paired-", "service-")):
        pair = {"android":"Mac ⇄ Android 模拟器", "ios":"Mac ⇄ iOS 模拟器",
                "wine":"Mac ⇄ Windows (Wine)", "host":"Mac 双进程",
                "ios_android":"iOS 模拟器 ⇄ Android 模拟器", "wine_android":"Windows (Wine) ⇄ Android 模拟器",
                "ios_wine":"iOS 模拟器 ⇄ Windows (Wine)"}[file.split("-")[1].split(".")[0]]
        test = "后台服务" if file.startswith("service") else "直连"
        return f"{pair} {test}", row["name"].split(" · ")[1]
    raise ValueError(f"unrecognized measurement {file}")


def measurements(out, runs):
    summary, detailed, totals, failures = [], [], [], []
    breakdown, transitions, seen = [], [], set()
    stages, sample_gaps = [], []
    outliers = []
    captures = []
    capture_rows = []
    mac_rows = []
    android_frames = []
    keyboard_over = 0
    confirmations, per_link, late = [], defaultdict(list), []
    legacy_direct = 0
    sources = set()
    for run in runs:
        name, _, folder = run.partition("=")
        check(folder and re.fullmatch(r"[\w-]+", name), "expected a label and path separated by =")
        check(name not in seen, f"duplicate measurement label {name}")
        seen.add(name)
        source = Path(folder).resolve()
        check(source not in sources, f"duplicate measurement directory for {name}")
        sources.add(source)
        dest = out / "measurements" / name
        dest.mkdir(exist_ok=True, parents=True)
        rows = load(source / "summary.json")
        check(rows, f"No measurements in {source}")
        raw, by_group, by_stage = {}, defaultdict(list), defaultdict(list)
        metal_files = set()
        presented_files = set()
        scales = defaultdict(dict)
        display = load(source / "timings.json")
        check(len(display) == len(rows), f"incomplete timing display for {name}")
        for point, shown in zip(rows, display):
            stats = {key: point[key.lower()] for key in ("P50", "P95", "P99", "Max")}
            check(shown["name"] == point["name"] and shown["metrics"] == stats and
                  shown["status"] == ("failed" if point["over"] else "passed"),
                  f"mismatched timing display in {name}")
            file = point["source"]
            check(Path(file).name == file and file.endswith(".json"), "invalid filename")
            if file not in raw:
                data = load(source / file)
                expected = {"core.json": 10, "receive.json": 24}.get(file, 7 if file.startswith("Android-") else 4)
                validate(data, expected, ios=file.startswith("iOS-"))
                if data[0].get("appkit_peer"):
                    check(file.startswith("metal-"), f"unexpected AppKit probe in {name}/{file}")
                if any("metal" in row for row in data):
                    check(file.startswith("iOS-"), f"unexpected Metal trace for {name}/{file}")
                    metal_files.add(file)
                if any("mac_present" in row or "mac_follow" in row for row in data):
                    check(file.startswith("window-"), f"unexpected drawable timestamps for {name}/{file}")
                    check(all("mac_present" in r for r in data[:3]), f"missing first drawable in {name}/{file}")
                    presented_files.add(file)
                if file.startswith("Android-"):
                    # The last three vectors are indexed by the render token
                    # assigned at the start of the corresponding UI operation.
                    for ui, commit in zip(data[:3], data[4:]):
                        operation, end = ui["name"].rsplit(" → ", 1)
                        check(end == "GPUI 帧提交" and commit["name"] == operation + " → Android 帧提交回调"
                              and commit.get("cadence") == ui.get("cadence"),
                              f"unmatched Android frame callbacks in {name}/{file}")
                        for i, (app, system) in enumerate(zip(ui["samples"], commit["samples"])):
                            android_frames.append([name, file, operation, i, app, system, system - app])
                raw[file] = list(data)
                shutil.copyfile(source / file, dest / file)
            record = raw[file].pop(0)
            check(point["name"].endswith(record["name"]) and all(
                point[k] == record[k] for k in ("n","over","max","p50","p95","p99")),
                f"mismatched summary in {name}/{file}")
            size, _, operation = record["name"].partition(" · ")
            family = re.sub(r"-[0-9]+\.json$", ".json", file)
            samples = scales[family, operation]
            check(size not in samples, f"duplicate scale in {name}/{file}")
            samples[size] = len(record["samples"])
            category, phase = group(file, record)
            by_group[category].extend(record["samples"])
            by_stage[category, phase].extend(record["samples"])
            label = f"{name} · {point['name']}"
            detailed.append(metrics(label, record["samples"]))
            if "ack_received_ms" in record:
                check(file.startswith("paired-"), "unexpected confirmation on non-direct operation")
                received = record["ack_received_ms"]
                per_link[category].extend(received)
                confirmations.append(metrics(label, received))
                for i, (ack, end) in enumerate(zip(received, record["samples"])):
                    if end > BUDGET:
                        late.append([name, file, record["name"], i, ack, end - ack, end, int(ack > BUDGET)])
            elif file.startswith("paired-"):
                # Prior versions measured the cursor-inclusive end only. Never
                # estimate the exact ACK endpoint from a different interaction.
                legacy_direct += len(record["samples"])
            parts = capture_parts(record)
            mac_capture = "mac_capture_offsets_ms" in record
            if mac_capture:
                check(file.startswith(("window-", "scene-", "metal-")),
                      f"unexpected Mac clipboard trace in {name}/{file}")
            for key, times in parts.items():
                captures.append(metrics(f"{label.split(' → GPUI')[0]} · {key}", times))
            for index, duration in enumerate(record["samples"]):
                if parts:
                    # Keep all deltas for the same operation together. Maxima
                    # across different stages may refer to different samples.
                    trace = mac_rows if mac_capture else capture_rows
                    trace.append([name, file, index, duration, *(v[index] for v in parts.values())])
                if duration > BUDGET:
                    before = record["before_frame_ms"][index] if "before_frame_ms" in record else None
                    native = record["native_write_ms"][index] if "native_write_ms" in record else None
                    drawing = duration - before if before is not None else None
                    longest = max(parts, key=lambda key: parts[key][index]) if parts else None
                    outliers.append((name, file, record["name"], "samples", index, duration,
                                     before, drawing, native, longest, parts[longest][index] if longest else None))
            if "before_frame_ms" in record:
                before = record["before_frame_ms"]
                paint = [total - prior for total, prior in zip(record["samples"], before)]
                prefix = label.split(" → GPUI")[0]
                breakdown.append(metrics(prefix + " · 请求绘制前", before))
                breakdown.append(metrics(prefix + " · 等待和绘制", paint))
            if "native_write_ms" in record:
                breakdown.append(metrics(label.split(" → GPUI")[0] + " · 原生写入", record["native_write_ms"]))
            if record.get("keyboard_inset_ms") is not None:
                duration = record["keyboard_inset_ms"]
                transitions.append({"name":label.split(" → GPUI")[0], "metrics":{"首次键盘区域通知":round(duration, 3)},
                                    "status":"failed" if duration > BUDGET else "passed",
                                    "context":"单次启动观察"})
                if duration > BUDGET:
                    keyboard_over += 1
                    outliers.append((name, file, record["name"], "keyboard_inset_ms", 0, duration,
                                     None, None, None, None, None))
                    if name not in failures:
                        failures.append(name)
        check(not any(raw.values()), "summary is missing raw groups")
        if metal_files:
            check(metal_files == {f"iOS-{size}.json" for size in SIZES}, f"partial Metal trace for {name}")
            inspect = runpy.run_path(str(Path(__file__).with_name("ios-metal.py")))["inspect"]
            if inspect(dest, out / "metal" / name) and name not in failures:
                failures.append(name)
        if presented_files:
            check(presented_files == {f"window-{size}.json" for size in SIZES},
                  f"partial presentation trace for {name}")
            inspect = runpy.run_path(str(Path(__file__).with_name("mac-present.py")))["inspect"]
            if inspect(dest, out / "mac-present" / name) and name not in failures:
                failures.append(name)
        for category, samples in by_group.items():
            row = metrics(f"{name} · {category}", samples)
            summary.append(row)
            totals.append({"name":row["name"], "n":len(samples),
                           "over":sum(t > BUDGET for t in samples), **row["metrics"]})
        for (category, phase), samples in by_stage.items():
            check(len(samples) >= 1000, f"insufficient samples for {phase}")
            stages.append(metrics(f"{name} · {category} · {phase}", samples))
        for (family, operation), samples in scales.items():
            if samples != {str(n): SAMPLES for n in SIZES}:
                sample_gaps.append({"name":name, "family":family, "operation":operation,
                                    "samples":samples})
        issues = load(source / "failures.json")
        if name not in failures and (issues or any(item["over"] for item in rows)):
            failures.append(name)
        for file in ("summary.json","failures.json","timings.json"):
            shutil.copyfile(source / file, dest / file)
    save(out / "measurement-order.json", [run.partition("=")[0] for run in runs])
    if not runs:
        sample_gaps.append({"reason":"no benchmark runs"})
    save(out / "sample-gaps.json", sample_gaps)
    save(out / "timings.json", summary)
    save(out / "operations.json", detailed)
    save(out / "stages.json", stages)
    save(out / "totals.json", totals)
    save(out / "sub-stages.json", breakdown)
    save(out / "capture-stages.json", captures)
    save(out / "keyboard-start.json", transitions)
    save(out / "ack-operations.json", confirmations)
    save(out / "ack-links.json", [metrics(link, values) for link, values in per_link.items()])
    save(out / "ack-summary.json", {
        "samples": sum(map(len, per_link.values())), "over": sum(row[-1] for row in late),
        "over_including_cursor": len(late), "legacy_without_ack": legacy_direct,
    })
    with (out / "ack-over-budget.csv").open("w", newline="", encoding="utf-8-sig") as stream:
        writer = csv.writer(stream)
        writer.writerow(["run", "file", "operation", "index_zero_based", "ack_received_ms",
                         "after_ack_ms", "inclusive_ms", "ack_over_budget"])
        writer.writerows(late)
    # One row per endpoint sample, never sum overlapping sub-stages or
    # treat a single keyboard-opening observation as a 1000-sample run.
    with (out / "android-frames.csv").open("w", newline="", encoding="utf-8-sig") as stream:
        writer = csv.writer(stream)
        writer.writerow(["run", "file", "operation", "index_zero_based",
                         "gpui_ms", "android_commit_ms", "after_gpui_ms"])
        writer.writerows(android_frames)
    with (out / "capture-trace.csv").open("w", newline="", encoding="utf-8-sig") as stream:
        writer = csv.writer(stream)
        writer.writerow(["run", "file", "index_zero_based", "milliseconds",
                         "写入剪贴板", *CAPTURE_STAGES.values(), "面板更新与请求绘制", "等待和绘制"])
        writer.writerows(capture_rows)
    if mac_rows:
        with (out / "mac-capture-trace.csv").open("w", newline="", encoding="utf-8-sig") as stream:
            writer = csv.writer(stream)
            writer.writerow(["run", "file", "index_zero_based", "milliseconds",
                             "写入剪贴板", *MAC_CAPTURE_STAGES.values(), "面板更新与请求绘制", "等待和绘制"])
            writer.writerows(mac_rows)
    with (out / "over-budget.csv").open("w", newline="", encoding="utf-8-sig") as stream:
        writer = csv.writer(stream)
        writer.writerow(["run", "file", "operation", "field", "index_zero_based", "milliseconds",
                         "before_frame_ms", "wait_and_draw_ms", "native_write_ms",
                         "longest_capture_stage", "longest_capture_stage_ms"])
        writer.writerows(outliers)
    check(len(outliers) == sum(t["over"] for t in totals) + keyboard_over, "outlier count mismatch")
    save(out / "timing-summary.json", {
        "budget_ms": BUDGET, "runs": len(runs), "operations": len(detailed),
        "samples": sum(t["n"] for t in totals), "over": sum(t["over"] for t in totals),
        "keyboard": len(transitions), "keyboard_over": keyboard_over, "failed_runs": failures,
    })
    return failures


def recheck_timings(report):
    """Rebuild every endpoint and outlier from a distributed report without an SDK."""
    directory = report / "measurements"
    ordered = load(report / "measurement-order.json")
    check(isinstance(ordered, list) and ordered, "no measurements to recheck")
    check(all(isinstance(label, str) and re.fullmatch(r"[\w-]+", label) for label in ordered),
          "invalid measurement labels")
    check(set(ordered) == {p.name for p in directory.iterdir() if p.is_dir()},
          "measurement directories differ from manifest")
    for label in ordered:
        folder = directory / label
        files = {r["source"] for r in load(folder / "summary.json")}
        check(files | {"summary.json", "timings.json", "failures.json"} ==
              {p.name for p in folder.glob("*.json")}, f"raw files differ from index for {label}")
    with tempfile.TemporaryDirectory(prefix="tap2v-recheck-") as temporary:
        output = Path(temporary)
        runs = [f"{label}={directory / label}" for label in ordered]
        failed = measurements(output, runs)
        for f in output.glob("*.json"):
            check(load(f) == load(report / f.name), f"stale results in {f.name}")
        check((output / "mac-capture-trace.csv").exists() == (report / "mac-capture-trace.csv").exists(),
              "macOS clipboard trace differs from the raw measurements")
        for name in sorted(p.name for p in output.glob("*.csv")):
            with (output / name).open(encoding="utf-8-sig", newline="") as fresh, \
                 (report / name).open(encoding="utf-8-sig", newline="") as original:
                check(list(csv.reader(fresh)) == list(csv.reader(original)), f"mismatch in {name}")
        def traces(directory):
            return {p.relative_to(directory) for kind in ("metal", "mac-present")
                    for p in (directory / kind).rglob("*") if p.is_file()}

        check(traces(output) == traces(report), "Metal timing files differ from the raw measurements")
        for file in traces(output):
            check((output / file).read_bytes() == (report / file).read_bytes(), f"stale results in {file}")
        total = load(output / "timing-summary.json")
        print(f"Recomputed {total['samples']} samples, {total['over']} over {BUDGET:g} ms, "
              f"{total['keyboard_over']}/{total['keyboard']} keyboard starts over budget")
        for f in sorted((output / "mac-present").glob("*/observations.json")):
            frames = load(f)
            print(f"{f.parent.name} · {frames['presented']}/{frames['frames']} presented, "
                  f"{frames['presented_over']} over {BUDGET:g} ms, "
                  f"{frames['dropped']} dropped, {frames['missing']} unobserved")
            extra = f.parent / "visible-summary.json"
            if extra.exists():
                groups = load(extra)
                print(f"  Including later draws · {sum(g['visible'] for g in groups)} observed, "
                      f"{sum(g['over'] for g in groups)} over {BUDGET:g} ms, "
                      f"{sum(g['missing'] for g in groups)} unobserved")
        print("Timing summaries and every outlier match the raw measurements")
        return int(bool(failed or load(output / "sample-gaps.json")))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=ROOT / "dist/reports")
    parser.add_argument("--tests", type=Path, default=ROOT / "target/reports")
    parser.add_argument("--run", action="append", default=[], metavar="NAME=DIR",
                        help="Include a raw run from benchmark.py or mobile-benchmark.py. Repeat as needed.")
    parser.add_argument("--recheck-timings", type=Path, metavar="REPORT",
                        help="Recompute archived timings only, without building or modifying the report")
    args = parser.parse_args()
    if args.recheck_timings:
        if args.run:
            parser.error("--recheck-timings reads existing measurements. Omit --run.")
        try:
            return recheck_timings(args.recheck_timings)
        except (OSError, ValueError, KeyError, IndexError, TypeError, csv.Error) as exc:
            print(f"Invalid timing report: {exc}", file=sys.stderr)
            return 2
    args.out.mkdir(parents=True, exist_ok=True)
    bundles(args.out)
    sp.run([sys.executable, ROOT / "scripts/source-share.py", "--output", args.out / "source-share.json"],
           check=True)
    gaps = tests(args.tests, args.out)
    for gap in gaps:
        print(f"{gap['log']}: {gap['reason']}", file=sys.stderr)
    failures = measurements(args.out, args.run)
    missing = load(args.out / "sample-gaps.json")
    if missing:
        print("Missing or incomplete history scales. See sample-gaps.json", file=sys.stderr)
    print(f"Verified {len(PACKAGES)} packages and {len(args.run)} benchmark runs")
    if failures:
        print("Failed budgets or missing measurements in " + ", ".join(failures), file=sys.stderr)
    return 1 if gaps or failures or missing else 0


if __name__ == "__main__":
    raise SystemExit(main())
