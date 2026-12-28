#!/usr/bin/env python3
"""Offline regression checks for the 30 ms gate and checklist evidence. No application data."""
import csv
from hashlib import sha256
from pathlib import Path
import runpy
import subprocess as sp
import sys
from tempfile import TemporaryDirectory

from benchmark import CAPTURE_STAGES, MAC_CAPTURE_STAGES, SAMPLES, SIZES, save_checkpoint, validate
from parity import CHECKLIST, join

SCRIPT = Path(__file__).with_name("release-report.py")
report = runpy.run_path(str(SCRIPT))
save, load = report["save"], report["load"]


def check(value, name):
    if not value:
        raise RuntimeError(name)
    print(f"test {name} ... ok")


def expect_rejected(callback, name):
    try:
        callback()
    except ValueError:
        check(True, name)
        return
    raise RuntimeError(name)


def fixture(dest, slow):
    # Exercise both sides of the boundary even when the displayed times
    # round to the same value. The fixture never leaves the temporary folder.
    summary, display, issues = [], [], []
    for size in SIZES:
        rows = []
        file = f"iOS-{size}.json"
        for op in ("show", "capture", "search", "paste"):
            missed = slow and size == SIZES[1] and op == "capture"
            name = f"{size} · {op}"
            point = dict(name=name, n=SAMPLES, p50=30, p95=30, p99=30, max=30, over=int(missed))
            data = dict(point, samples=[30.] * SAMPLES)
            if missed:
                data["samples"][143] = 30.0001
                issues.append({"name":file, "reason":"budget"})
            if op == "capture":
                data.update(native_write_ms=[1.] * SAMPLES, before_frame_ms=[12.] * SAMPLES,
                            capture_offsets_ms={k: [i+2.] * SAMPLES for i, k in enumerate(CAPTURE_STAGES)})
            if op == "search":
                data["keyboard_inset_ms"] = 30
            rows.append(data)
            summary.append(dict(point, source=file))
            display.append(dict(name=name, metrics={k: 30 for k in ["P50", "P95", "P99", "Max"]},
                                status="failed" if missed else "passed"))
        save(dest / file, rows)
    save(dest / "summary.json", summary)
    save(dest / "timings.json", display)
    save(dest / "failures.json", issues)


def recheck(root, code, test):
    def inventory():
        return {p: sha256(p.read_bytes()).digest() for p in root.rglob("*") if p.is_file()}
    before = inventory()
    p = sp.run([sys.executable, SCRIPT, "--recheck-timings", root], capture_output=True)
    check(p.returncode == code and before == inventory(), test)


def check_keyboard(root):
    src, dst = root / "keyboard", root / "keyboard-report"
    src.mkdir()
    fixture(src, False)
    file = src / "iOS-10000.json"
    rows = load(file)
    key = "keyboard_inset_ms"
    rows[2][key] = 6739.433958
    save(file, rows)
    report["measurements"](dst, [f"keyboard={src}"])
    summary = load(dst / "timing-summary.json")
    with (dst / "over-budget.csv").open(encoding="utf-8-sig", newline="") as stream:
        exceptions = list(csv.DictReader(stream))
    check(summary["samples"] == 8000 and summary["over"] == 0 and
          summary["keyboard"] == 2 and summary["keyboard_over"] == 1 and
          len(exceptions) == 1 and float(exceptions[0]["milliseconds"]) == rows[2][key],
          "long_keyboard_callback_preserved_without_dropping_other_samples")
    recheck(dst, 1, "keyboard_alone_fails_the_latency_gate")
    for size in SIZES:
        raw = src / f"iOS-{size}.json"
        save(raw, [dict(r, cadence="burst", mode="window") for r in load(raw)])
    before = {p.name:p.read_bytes() for p in src.iterdir()}
    result = sp.run([sys.executable, SCRIPT.with_name("mobile-benchmark.py"), "--ios-raw", src,
                     "--reports", root], text=True, capture_output=True)
    replay = Path(result.stdout.splitlines()[0])
    check(result.returncode == 1 and len(load(replay / "summary.json")) == 8 and
          load(replay / "failures.json") == [dict(name=file.name, reason="initial keyboard inset",
                                                   ms=rows[2][key])] and
          before == {p.name:p.read_bytes() for p in src.iterdir()} and
          all(load(src / f"iOS-{n}.json") == load(replay / f"iOS-{n}.json") for n in SIZES),
          "offline_keyboard_replay_retains_input_files_and_budget_failure")
    for label, value in [("zero", 0), ("null", None), ("boolean", True), ("infinite", float("inf"))]:
        rows[2][key] = value
        expect_rejected(lambda: validate(rows, 4, ios=True), "invalid_keyboard_" + label)
    rows[2].pop(key)
    expect_rejected(lambda: validate(rows, 4, ios=True), "missing_ios_keyboard_observation")
    rows[1][key] = rows[2][key] = 10
    expect_rejected(lambda: validate(rows, 4, ios=True), "duplicate_ios_keyboard_observation")


def check_acknowledgement(root):
    src, dst = root / "paired", root / "ack-test"
    src.mkdir()
    raw, summary, display = [], [], []
    for size in SIZES:
        for direction in ("A → B", "B → A"):
            name = f"{size} · {direction} · test"
            point = dict(name=name, n=SAMPLES, p50=1, p95=1, p99=1, max=32, over=1)
            ack = [0.8] * SAMPLES
            ack[16] = 29 if direction == "A → B" else 31
            total = [1.] * SAMPLES
            total[16] = 32
            raw.append(dict(point, samples=total, ack_received_ms=ack))
            summary.append(dict(point, source="paired-host.json"))
            display.append(dict(name=name, metrics=dict(P50=1, P95=1, P99=1, Max=32), status="failed"))
    save(src / "paired-host.json", raw)
    save(src / "summary.json", summary)
    save(src / "timings.json", display)
    save(src / "failures.json", [dict(name="paired-host", reason="budget")])
    report["measurements"](dst, [f"paired={src}"])
    check(load(dst / "ack-summary.json") == dict(samples=4000, over=2, over_including_cursor=4,
                                                  legacy_without_ack=0),
          "confirmation_split_from_local_cursor")
    recheck(dst, 1, "confirmation_measurements_recomputed")
    raw[0]["ack_received_ms"][0] = 2
    expect_rejected(lambda: validate(raw, 4), "confirmation_after_completion_rejected")
    (dst / "ack-over-budget.csv").write_bytes(b"")
    recheck(dst, 2, "confirmation_detail_cannot_be_removed")


def check_appkit_peer():
    rows = [dict(name="10000 · " + stage, mode="metal", appkit_peer=True, samples=[1.] * SAMPLES,
                 n=SAMPLES, p50=1, p95=1, p99=1, max=1, over=0)
            for stage in ("show", "独立 AppKit 进程写入私有剪贴板", "search", "选中至独立 NSTextView 插入并确认")]
    rows[1]["native_write_ms"] = [0.5] * SAMPLES
    validate(rows, 4)
    check(report["group"]("metal-10000.json", rows[3])[0] == "Mac · AppKit 跨进程",
          "independent_text_view_reported_separately")
    for field, value in [("name", "10000 · 选中至 Cmd+V 事件准备完成"), ("appkit_peer", False), ("mode", "window")]:
        wrong = [*rows[:3], dict(rows[3], **{field: value})]
        expect_rejected(lambda: validate(wrong, 4), f"mismatched_appkit_{field}_rejected")
    for row in rows:
        del row["appkit_peer"]
    expect_rejected(lambda: validate(rows, 4), "missing_appkit_marker_rejected")


def check_prepared_probes(root):
    module = runpy.run_path(str(SCRIPT.with_name("mac-present.py")))
    directory = root / "probes"
    directory.mkdir()
    binary = directory / "burst"
    binary.write_bytes(b"test probe")
    binary.chmod(0o700)
    path = directory / "manifest.json"
    hashes = {"burst": sha256(binary.read_bytes()).hexdigest()}
    prepared = module["prepared"]
    save(path, {"inputs": module["inputs"](), "executables": hashes})
    check(prepared(directory, "burst") == binary, "prepared_probe_matches_current_checkout")
    expect_rejected(lambda: prepared(directory, "../burst"), "prepared_probe_invalid_mode_rejected")
    expect_rejected(lambda: prepared(directory, "follow"), "prepared_probe_missing_mode_rejected")
    binary.write_bytes(b"changed")
    expect_rejected(lambda: prepared(directory, "burst"), "modified_metal_probe_rejected")
    binary.write_bytes(b"test probe")
    save(path, {"inputs": {}, "executables": hashes})
    expect_rejected(lambda: prepared(directory, "burst"), "outdated_metal_probe_sources_rejected")


def check_mac_capture(root):
    src, dst = root / "mac", root / "mac-report"
    src.mkdir()
    fixture(src, False)
    for size in SIZES:
        rows = load(src / f"iOS-{size}.json")
        rows[2].pop("keyboard_inset_ms")
        capture = rows[1]
        capture.pop("capture_offsets_ms")
        capture["mac_capture_offsets_ms"] = {k: [i + 2.] * SAMPLES for i, k in enumerate(MAC_CAPTURE_STAGES)}
        save(src / f"window-{size}.json", rows)
    summary = load(src / "summary.json")
    for point in summary:
        point["source"] = point["source"].replace("iOS-", "window-")
    save(src / "summary.json", summary)
    report["measurements"](dst, [f"app={src}"])
    trace = dst / "mac-capture-trace.csv"
    with trace.open(encoding="utf-8-sig", newline="") as stream:
        lines = list(csv.DictReader(stream))
    check(len(lines) == len(SIZES) * SAMPLES and all(row["等待下一轮采集"] == "1.0"
          and row["等待和绘制"] == "18.0" for row in lines), "mac_poll_and_frame_split")
    recheck(dst, 0, "mac_capture_recomputed")
    trace.write_bytes(trace.read_bytes().splitlines(True)[0])
    recheck(dst, 2, "mac_capture_row_omission_rejected")
    capture["capture_offsets_ms"] = {}
    expect_rejected(lambda: validate(rows, 4), "ambiguous_capture_rejected")
    capture.pop("capture_offsets_ms")
    capture["mac_capture_offsets_ms"]["header"][7] = 0
    expect_rejected(lambda: validate(rows, 4), "mac_capture_reordered_header_rejected")


def check_android_frames(root):
    src, dst = root / "android", root / "android-test"
    src.mkdir()
    raw, summary, display = [], [], []
    for end in ("GPUI 帧提交", "Android 帧提交回调"):
        for operation in ("show", "capture", "search", "paste"):
            if operation == "paste" and end.startswith("Android"):
                continue
            name = "10000 · " + operation + ("" if operation == "paste" else " → " + end)
            value = 2 if end.startswith("Android") else 1
            row = dict(name=name, n=SAMPLES, over=0, p50=value, p95=value, p99=value, max=value)
            raw.append(dict(row, samples=[value] * SAMPLES))
            summary.append(dict(row, source="Android-10000.json"))
            display.append(dict(name=name, metrics={k: value for k in ("P50", "P95", "P99", "Max")},
                                status="passed"))
    data = src / "Android-10000.json"
    save(data, raw)
    save(src / "summary.json", summary)
    save(src / "timings.json", display)
    save(src / "failures.json", [])
    report["measurements"](dst, [f"android={src}"])
    with (dst / "android-frames.csv").open(encoding="utf-8-sig", newline="") as stream:
        pairs = list(csv.DictReader(stream))
    check(len(pairs) == 3 * SAMPLES and all(float(row["after_gpui_ms"]) == 1 for row in pairs),
          "android_commits_match_their_render_token")
    recheck(dst, 1, "missing_history_scale_never_passes")
    raw[4], raw[5] = raw[5], raw[4]
    save(data, raw)
    expect_rejected(lambda: report["measurements"](dst, [f"android={src}"]),
                    "unmatched_frame_callbacks_rejected")


def check_metal():
    observe = runpy.run_path(str(SCRIPT.with_name("ios-metal.py")))["observe"]
    channels = dict(encoded_ms=1, completed_ms=32, gpu_start_ms=2, gpu_end_ms=30, status=4)
    values = {field:[value] * SAMPLES for field, value in channels.items()}
    row = dict(samples=[1.5] * SAMPLES, metal=values)
    valid = list(observe(row))
    check(len(valid) == SAMPLES and all(f["gpu_observed"] and f["completion_observed"] and
          f["gpu_end_ms"] == 30 and f["completed_ms"] == 32 for f in valid),
          "gpu_end_and_completion_callback_are_separate_times")
    values["gpu_start_ms"][0] = values["gpu_end_ms"][0] = 0
    values["gpu_start_ms"][1] = 31
    values["gpu_end_ms"][2] = 33
    values["status"][3] = 5
    values["encoded_ms"][4] = 0
    damaged = list(observe(row))
    check([f["gpu_observed"] for f in damaged[:6]] == [False] * 5 + [True] and
          [f["completion_observed"] for f in damaged[:6]] == [True] * 3 + [False, False, True],
          "missing_or_out_of_order_gpu_times_cannot_pass")
    values["status"].pop()
    expect_rejected(lambda: list(observe(row)), "missing_metal_frame_rejected")


def check_metal_report(root):
    src, dst = root / "ios-metal", root / "ios-metal-report"
    src.mkdir()
    fixture(src, False)
    for size in SIZES:
        file = src / f"iOS-{size}.json"
        rows = load(file)
        for row in rows[:3]:
            row["metal"] = {k:[v] * SAMPLES for k, v in dict(
                encoded_ms=28, gpu_start_ms=29, gpu_end_ms=30, completed_ms=30, status=4).items()}
        save(file, rows)
    report["measurements"](dst, [f"ios={src}"])
    recheck(dst, 0, "metal_complete_and_no_missed_frame")
    rows[1]["metal"]["completed_ms"][424] = 30.0001
    save(file, rows)
    report["measurements"](dst, [f"ios={src}"])
    recheck(dst, 1, "late_metal_callback_fails_the_run")
    table = dst / "metal" / "ios" / "metal-frames.csv"
    table.write_bytes(table.read_bytes().splitlines(True)[0])
    recheck(dst, 2, "missing_metal_rows_detected")
    del rows[1]["metal"]
    save(file, rows)
    expect_rejected(lambda: report["measurements"](dst, [f"ios={src}"]), "partial_metal_group_rejected")


def check_presented_frames(root):
    src, dst = root / "presented", root / "presentation-report"
    src.mkdir()
    fixture(src, False)
    for size in SIZES:
        source = src / f"window-{size}.json"
        rows = load(src / f"iOS-{size}.json")
        rows[2].pop("keyboard_inset_ms")
        rows[1].pop("capture_offsets_ms")
        for row in rows:
            row["mode"] = "window"
        for row in rows[:3]:
            row["mac_present"] = {k: [v] * SAMPLES for k, v in dict(
                encoded_ms=25, gpu_start_ms=26, gpu_end_ms=27, completed_ms=28, status=4,
                presented_ms=30, notification_ms=32).items()}
        save(source, rows)
    summary = load(src / "summary.json")
    for point in summary:
        point["source"] = point["source"].replace("iOS-", "window-")
    save(src / "summary.json", summary)
    run = f"mac={src}"
    report["measurements"](dst, [run])
    recheck(dst, 0, "presentation_measures_display_not_notification")
    observed = dst / "mac-present/mac"
    for n in SIZES:
        file = src / f"window-{n}.json"
        rows = load(file)
        for row in rows[:3]:
            row["mac_cadence"] = "burst"
        save(file, rows)
    report["measurements"](dst, [run])
    check(load(observed / "observations.json")["cadence"] == "burst", "burst_cadence_preserved")
    rows[1]["mac_cadence"] = "present"
    save(source, rows)
    expect_rejected(lambda: report["measurements"](dst, [run]), "mixed_observation_cadence_rejected")
    rows[1]["mac_cadence"] = "burst"
    trace = rows[1]["mac_present"]
    trace["presented_ms"][584] = 30.0001
    save(source, rows)
    report["measurements"](dst, [run])
    recheck(dst, 1, "late_presentation_fails_the_run")
    trace["presented_ms"][584] = 0
    save(source, rows)
    report["measurements"](dst, [run])
    counts = load(observed / "observations.json")
    check(counts["dropped"] == 1 and counts["presented"] == 5999 and counts["presented_over"] == 0
          and len(load(observed / "endpoints.json")) == 11, "zero_timestamp_is_a_dropped_frame")
    recheck(dst, 1, "dropped_frame_fails_the_run")
    trace["notification_ms"][584] = 0
    save(source, rows)
    report["measurements"](dst, [run])
    check(load(observed / "observations.json")["missing"] == 1, "missing_presentation_notification_recorded")
    (observed / "frames.csv").write_bytes(b"")
    recheck(dst, 2, "presentation_rows_required_for_recheck")
    for n in SIZES:
        file = src / f"window-{n}.json"
        rows = load(file)
        for row in rows[:3]:
            row["render_offsets_ms"] = {k: [v] * SAMPLES for k, v in dict(
                armed=15, requested=18, got_drawable=22).items()}
        save(file, rows)
    report["measurements"](dst, [run])
    recheck(dst, 1, "detailed_render_trace_keeps_missing_presentation")
    check("got_drawable_ms" in (observed / "frames.csv").read_text().splitlines()[0],
          "drawable_acquisition_timestamps_preserved")
    marks = rows[2].pop("render_offsets_ms")
    save(source, rows)
    expect_rejected(lambda: report["measurements"](dst, [run]), "partial_render_trace_rejected")
    rows[2]["render_offsets_ms"] = marks
    marks["got_drawable"][99] = 11
    save(source, rows)
    expect_rejected(lambda: report["measurements"](dst, [run]), "out_of_order_drawable_rejected")
    marks["got_drawable"][99] = 22
    save(source, rows)
    for n in SIZES:
        file = src / f"window-{n}.json"
        rows = load(file)
        for row in rows[:3]:
            row["mac_follow"] = [[] for _ in range(SAMPLES)]
            row["mac_cadence"] = "follow"
        save(file, rows)
    rows[0].pop("mac_cadence")
    save(source, rows)
    expect_rejected(lambda: report["measurements"](dst, [run]), "missing_visible_cadence_rejected")
    rows[0]["mac_cadence"] = "follow"
    # The original attempt was dropped. A second also dropped, and the
    # third became visible late. Keep all three observations in the audit.
    rows[1]["mac_present"]["notification_ms"][584] = 31
    more = rows[1]["mac_follow"]
    more[584] = [[27, 0, 33], [29, 30.0001, 39]]
    save(source, rows)
    report["measurements"](dst, [run])
    counts = load(observed / "visible-summary.json")[4]
    first = load(observed / "observations.json")
    check(counts["over"] == counts["recovered"] == counts["additional_dropped"] == 1
          and counts["visible"] == 1000 and counts["additional"] == 2
          and first["dropped"] == 1 and first["presented"] == 5999,
          "later_visible_frame_preserves_initial_drop")
    recheck(dst, 1, "late_replacement_keeps_failed_gate")
    (observed / "visible.csv").write_bytes(b"")
    recheck(dst, 2, "changed_replacement_trace_rejected")
    more[584] = [[27, 0, 33], [29, 0, 0]]
    save(source, rows)
    report["measurements"](dst, [run])
    counts = load(observed / "visible-summary.json")[4]
    check(counts["visible"] == 999 and counts["missing"] == counts["additional_missing"] == 1
          and len(load(observed / "visible-times.json")) == 5, "missing_visible_frame_has_no_percentiles")
    more[584] = [[28, 30, 32], [27, 31, 35]]
    save(source, rows)
    expect_rejected(lambda: report["measurements"](dst, [run]), "unordered_replacement_draws_rejected")
    more[584] = [[28, 30, 0]]
    save(source, rows)
    expect_rejected(lambda: report["measurements"](dst, [run]), "replacement_without_callback_rejected")
    more[584] = []
    del rows[0]["mac_follow"]
    save(source, rows)
    expect_rejected(lambda: report["measurements"](dst, [run]), "partial_replacement_trace_rejected")
    rows[0]["mac_follow"] = [[] for _ in range(SAMPLES)]
    del rows[2]["mac_present"]
    save(source, rows)
    expect_rejected(lambda: report["measurements"](dst, [run]), "partial_drawable_trace_rejected")


def check_service():
    trace = runpy.run_path(str(SCRIPT.with_name("sync-phases.py")))["observations"]
    data = []
    for size in SIZES:
        for arrow in ("A → B", "B → A"):
            name = f"{size} · {arrow} · 历史 · 服务"
            samples = [1.] * SAMPLES
            samples[700] = 32
            data.append(dict(name=name, n=SAMPLES, samples=samples, p50=1, p95=1, p99=1, max=32, over=1,
                             phase_over_3ms=[]))
    data[0]["phase_over_3ms"] = [["h", 700, "commit", 30], ["g", 700, "receive_commit", 18],
                                ["h", 701, "insert", 4], ["g", 700, "receive_commit", 5]]
    data[1]["phase_over_3ms"] = [["h", 700, "scheduled", 10]]
    events = list(trace(data))
    check(len(events) == 4 and events[0]["phases"] ==
          [dict(side="sender", phase="commit", count=1, max_ms=30),
           dict(side="receiver", phase="scheduled", count=1, max_ms=10)]
          and events[1]["phases"] == [dict(side="receiver", phase="receive_commit", count=2, max_ms=18)]
          and events[2]["phases"] == events[3]["phases"] == [],
          "peer_phases_share_scale_direction_and_operation")
    data[1]["name"] = data[1]["name"].replace("B → A", "C → A")
    expect_rejected(lambda: list(trace(data)), "peer_phase_direction_mismatch_rejected")

    receive = runpy.run_path(str(SCRIPT.with_name("sync-phases.py")))["receive_observations"]
    rows = [dict(name=f"{size} · 持续落库 · 第 {block} 千条", n=SAMPLES,
                 samples=[1.] * SAMPLES, p50=1, p95=1, p99=1, max=1, over=0, phase_over_1ms=[])
            for size in SIZES for block in range(1, 13)]
    for i in (0, 12, 23):
        rows[i].update(max=38, over=1)
        rows[i]["samples"][21] = 38
        rows[i]["phase_over_1ms"] = [[21, "receive_store", 3], [21, "receive_commit", 34]]
    rows[12]["phase_over_1ms"] = []
    delayed = list(receive(rows))
    check([(r["size"], r["sequence"], r["longest"]) for r in delayed] ==
          [(10000, 21, "receive_commit"), (100000, 21, None), (100000, 11021, "receive_commit")],
          "receiver_trace_preserves_scale_block_and_missing_phase")
    rows[22]["phase_over_1ms"] = [[9, "receive_store", 2], [9, "receive_store", 3]]
    expect_rejected(lambda: list(receive(rows)), "duplicate_receiver_phase_rejected")
    rows[22].pop("phase_over_1ms")
    expect_rejected(lambda: list(receive(rows)), "missing_receiver_trace_rejected")


def check_evidence():
    with TemporaryDirectory() as folder:
        base = Path(folder)
        log = base / "windows-tests.log"
        def incomplete(end):
            log.write_text("test windows ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n" + end)
            return any(item["log"] == log.name for item in report["tests"](base, base))
        check(incomplete("") and incomplete("Windows test suites complete (2)\n")
              and not incomplete("Windows test suites complete (1)\n"),
              "windows_first_binary_or_truncated_suite_not_complete")
        for key, label in (("android", "Android"), ("ios", "iOS")):
            log = base / f"{key}-shared.log"
            check(incomplete("") and incomplete(f"{label} test suites complete (2)\n")
                  and not incomplete(f"{label} test suites complete (1)\n"),
                  f"{key}_incomplete_shared_tests_rejected")
        parse = runpy.run_path(str(Path(__file__).with_name("mobile-tests.py")))["check_results"]
        child = "test restore ... \nrunning 1 test\nok\n"
        end = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;\n"
        check(parse("history", child + end) == ["restore"], "mobile_crash_child_counted_once")
        expect_rejected(lambda: parse("history", child), "mobile_missing_summary_rejected")
        expect_rejected(lambda: parse("history", child * 2 + end.replace("1 passed", "2 passed")),
                        "mobile_duplicate_cases_rejected")
    document = CHECKLIST.read_text(encoding="utf-8")
    record = {"name":"GPUI · login_denial_keeps_startup_disabled", "status":"passed"}

    def login(*tests):
        return next(row for row in join(document, tests) if row["name"] == "登录启动")

    check(login(record)["subchecks"] == "passed" and not login(record)["missing"]
          and all(r["subchecks"] == "untested" for r in join(document, [])),
          "no_test_is_never_approval")
    skipped = dict(record, name="other · mod::login_denial_keeps_startup_disabled", status="skipped")
    check(login(record, skipped)["subchecks"] == "untested"
          and login(record, dict(skipped, status="failed"))["subchecks"] == "failed",
          "successful_variant_does_not_hide_skips_or_failures")
    expect_rejected(lambda: join(document.replace("| 登录启动 |", "| 环境 |"), [record]),
                    "deleted_checklist_row_rejected")


def check_evidence_archive():
    package = runpy.run_path(str(Path(__file__).with_name("package-evidence.py")))
    files = package["evidence_files"]
    archive = package["archive"]
    with TemporaryDirectory(prefix="tap2v-package-") as tmp:
        root = Path(tmp)
        data = root / "reports"
        data.mkdir()
        f = data / "summary.json"
        save(f, {"checks": 3})
        sealed = root / "evidence.zip"
        archive(sealed, data, files(data), "Test", True)
        check(package["inventory"](data, files(data)) ==
              [{"file": f.name, "sha256": sha256(f.read_bytes()).hexdigest()}], "evidence_hash_covers_bytes")
        save(f, {"checks": 4})
        expect_rejected(lambda: archive(sealed, data, files(data), "Test", False),
                        "changed_evidence_rejected")
        save(f, {"test": "/Users/fixture/private"})
        expect_rejected(lambda: files(data), "private_path_in_evidence_rejected")
        save(f, {"checks": 3})
        link = data / "copy.json"
        link.symlink_to(f)
        expect_rejected(lambda: files(data), "evidence_symlink_rejected")
        link.unlink()
        (data / "extra.log").write_text("fixture")
        expect_rejected(lambda: files(data), "extraneous_log_rejected")


def check_lan_pair():
    lan = runpy.run_path(str(SCRIPT.with_name("lan-report.py")))
    collect = lan["collect"]
    runs = []
    for size in SIZES:
        batch = dict(format="tap2v-lan-v1", history=size, bytes=1024, route="loopback",
                     reopen=False, directions=[])
        for direction in lan["DIRECTIONS"]:
            point = dict(name=f"{size} · {direction}", n=SAMPLES, p50=30, p95=30, p99=30,
                         max=30, over=0)
            batch["directions"].append({k: dict(point, samples=[30.] * SAMPLES)
                                        for k in ("ack", "cursor")})
        runs.append(batch)
    counts, data, late = collect(runs)
    check(counts["route"] == "loopback" and counts["samples"] == 4000 and not late
          and len(data) == 8, "loopback_does_not_claim_physical_network")
    expect_rejected(lambda: collect(runs[:1]), "lan_incomplete_sizes_rejected")
    expect_rejected(lambda: collect([runs[0], dict(runs[1], route="private-ipv4")]),
                    "lan_inconsistent_routes_rejected")
    expect_rejected(lambda: collect([runs[0], dict(runs[1], reopen=True)]),
                    "lan_different_store_states_rejected")
    final = runs[-1]["directions"][1]
    final["cursor"]["samples"][923] = 30.0002
    final["cursor"]["over"] = 1
    counts, _, late = collect(runs)
    check(counts["over"] == 0 and counts["over_including_cursor"] == 1 and late[0]["index"] == 923,
          "lan_tracks_slow_cursor_separately")
    final["ack"]["samples"][923] = 30.0001
    final["ack"]["over"] = 1
    check(collect(runs)[0]["over"] == 1, "lan_precision_below_display_rounding")
    final["ack"]["samples"][923] = 30.0003
    expect_rejected(lambda: collect(runs), "lan_confirmation_after_cursor_rejected")


def check_android_selection():
    smoke = runpy.run_path(str(SCRIPT.with_name("android-smoke.py")))
    selection = smoke["selection"]
    night_mode = smoke["night_mode"]
    for value in ("no", "yes", "auto", "custom_schedule", "custom_bedtime"):
        check(night_mode(f"Night mode: {value}\n") == value, "android_night_mode_" + value)
    expect_rejected(lambda: night_mode("Night mode: custom"), "android_unsupported_night_mode_rejected")
    expect_rejected(lambda: night_mode("Error: no"), "android_night_mode_error_not_a_setting")
    def pixels(*bands):
        return lambda x, y: (228, 237, 255) if any(a <= y < b for a, b in bands) else (255, 255, 255)
    for pitch, end, fifth in ((88, 355, 627), (124, 391, 771)):
        check(selection(pixels((275, end))) == (0, pitch)
              and selection(pixels((fifth, fifth + end - 275))) == (4, pitch),
              f"android_first_and_fifth_selected_in_{pitch}px_rows")
    expect_rejected(lambda: selection(pixels()), "android_missing_selection_rejected")
    expect_rejected(lambda: selection(pixels((275, 355), (627, 707))), "android_multiple_selections_rejected")
    expect_rejected(lambda: selection(pixels((650, 730))), "android_misaligned_row_rejected")


def check_apple_profiles():
    from datetime import datetime, timedelta, timezone
    import plistlib
    from apple_profiles import CLOUD, CONTAINERS, GROUPS, SERVICES, TEAM, ios_entitlements
    group = "group.app.tap2v.shared"
    team = "TESTTEAM01"
    other = "iCloud.example.other"
    bundle = "app.tap2v"
    auth = {TEAM: team, GROUPS: ["group.other", group],
            "application-identifier": "PREFIX0001." + bundle, "get-task-allow": False,
            SERVICES: ["CloudKit", "CloudDocuments"], **{k: [other, CLOUD] for k in CONTAINERS}}
    now = datetime.now(timezone.utc)
    profile = {"ExpirationDate": now + timedelta(days=14), "TeamIdentifier": [team],
               "ApplicationIdentifierPrefix": ["PREFIX0001"], "Entitlements": auth}
    def select(grants=auth, main=True):
        return ios_entitlements(dict(profile, Entitlements=grants), bundle, group, main, team)
    ent = select()
    allowed = plistlib.loads((SCRIPT.parents[1] / "packaging/macos/Cloud.entitlements").read_bytes())
    check({k: ent[k] for k in (*CONTAINERS, SERVICES)} == allowed and ent[GROUPS] == [group]
          and not ent["get-task-allow"], "signed_cloud_uses_only_tap2v_container_and_documents")
    check(not set(allowed).intersection(select(main=False)), "extensions_have_no_cloud_scope")
    wildcard = select({**auth, CONTAINERS[1]: ["*"], SERVICES: ["*"]})
    check(wildcard[CONTAINERS[1]] == [CLOUD] and wildcard[SERVICES] == ["CloudDocuments"],
          "cloud_wildcards_not_copied_to_application")
    for field, bad, name in ((CONTAINERS[1], [other], "other_container"),
                             (SERVICES, ["CloudKit"], "cloudkit_only"),
                             (CONTAINERS[0], CLOUD, "malformed_grant")):
        claims = select({**auth, field: bad})
        check(not set(allowed).intersection(claims), "no_cloud_scope_for_" + name)
    expect_rejected(lambda: select({**auth, "application-identifier": "PREFIX0001.extra." + bundle}),
                    "bundle_suffix_match_rejected")
    expect_rejected(lambda: select({**auth, GROUPS: ["group.other"]}), "wrong_app_group_rejected")
    expect_rejected(lambda: ios_entitlements(profile, bundle, group, False, "OTHERTEAM1"),
                    "extension_on_different_team_rejected")
    profile["ExpirationDate"] = (now - timedelta(days=1)).replace(tzinfo=None)
    expect_rejected(select, "expired_profile_rejected")


def check_build_paths():
    portable = runpy.run_path(str(SCRIPT.with_name("verify-packages.py")))["portable_paths"]
    release = runpy.run_path(str(SCRIPT.with_name("release-build.py")))
    options = release["build_options"]
    sources = release["check_sources"]
    with TemporaryDirectory(prefix="tap2v source ") as tmp:
        root = Path(tmp)
        target = root / "shared target"
        platform = target / "aarch64-apple-ios/mobile"
        platform.mkdir(parents=True)
        args = ["-p", "tap2v", "-p", "tap2v-extensions", "--profile", "mobile",
                "--target", "aarch64-apple-ios"]
        env = {"CARGO_TARGET_DIR": str(target)}
        def source(path):
            return str(root / "crates" / path).replace(" ", "\\ ")
        core = source("core/src/store.rs")
        wrong = source("../old/crates/core/src/store.rs")
        app = f"tap2v: {core} {source('sync/src/lib.rs')} {source('tap2v/src/launch.rs')}\n"
        ext = f"libtap2v_extensions.a: {core} {source('extensions/src/lib.rs')}\n"
        main = platform / "tap2v.d"
        plugin = platform / "libtap2v_extensions.d"
        main.write_text(app)
        plugin.write_text(ext)
        check(sources(args, env, root) is None, "shared_target_accepts_current_sources_with_spaces")
        main.write_text(app.replace(core, wrong))
        expect_rejected(lambda: sources(args, env, root), "stale_app_core_rejected")
        main.write_text(app)
        plugin.write_text(ext.replace(core, wrong))
        expect_rejected(lambda: sources(args, env, root), "stale_extension_core_rejected")
    folder = str(Path.home() / ".cargo/registry/src/example/src/lib.rs")
    check(not portable(folder.encode()) and not portable(folder.encode("utf-16le"))
          and not portable(b"/home/builder/.cargo/registry/src/demo/src/lib.rs"),
          "local_rust_locations_rejected")
    check(portable(b"/cargo/registry/src/demo/src/lib.rs"), "mapped_registry_is_portable")
    cargo = Path("/Build Tools/Cargo")
    flags = options([], {}, cargo, "darwin")
    check(flags[0] == "--config" and "--remap-path-prefix=/Build Tools/Cargo=/cargo" in flags[1]
          and "reproducible" in flags[1], "macos_build_paths_with_spaces")
    env = {"CARGO_ENCODED_RUSTFLAGS":"-Clink-arg=path with spaces", "RUSTFLAGS":"ignored"}
    args = ["--target", "aarch64-linux-android"]
    check(not options(args, env, cargo, "darwin") and env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")[:2]
          == ["-Clink-arg=path with spaces", "--remap-path-prefix=/Build Tools/Cargo=/cargo"]
          and "max-page-size=16384" in env["CARGO_ENCODED_RUSTFLAGS"]
          and "reproducible" not in env["CARGO_ENCODED_RUSTFLAGS"], "android_link_flags_preserved")
    env = {"RUSTFLAGS":"-C opt-level=2"}
    check(not options(["--target", "x86_64-pc-windows-gnullvm"], env, cargo, "darwin")
          and env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")[:2] == ["-C", "opt-level=2"]
          and "reproducible" not in env["CARGO_ENCODED_RUSTFLAGS"], "windows_rustflags_preserved")
    import struct
    aligned = runpy.run_path(str(SCRIPT.with_name("verify-packages.py")))["aligned_loads"]
    lib = bytearray(64 + 2 * 56)
    lib[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<Q", lib, 32, 64)
    struct.pack_into("<HH", lib, 54, 56, 2)
    struct.pack_into("<II6Q", lib, 64, 1, 4, 0, 0, 0, 128, 128, 16384)
    struct.pack_into("<II6Q", lib, 120, 1, 5, 128, 16512, 0, 48, 64, 16384)
    check(aligned(lib) and not aligned(lib[:-1]), "android_load_headers_complete")
    struct.pack_into("<Q", lib, 168, 4096)
    check(not aligned(lib), "android_small_second_segment_rejected")
    struct.pack_into("<Q", lib, 168, 16384)
    struct.pack_into("<Q", lib, 136, 16384)
    check(not aligned(lib), "android_inconsistent_mapping_rejected")


def check_checkpoint():
    from unittest.mock import patch
    with TemporaryDirectory() as folder:
        path = Path(folder) / "paired.json"
        first = [{"name": "一万条", "over": 1}]
        second = first + [{"name": "十万条", "over": 0}]
        save_checkpoint(path, first)
        with patch.object(Path, "replace", side_effect=KeyboardInterrupt):
            try:
                save_checkpoint(path, second)
            except KeyboardInterrupt:
                pass
            else:
                raise RuntimeError("interruption was not propagated")
        check(load(path) == first and list(path.parent.iterdir()) == [path],
              "interruption_preserves_peer_samples_and_cleans_staging_file")
        expect_rejected(lambda: save_checkpoint(path, [first, float("nan")]),
                        "checkpoint_rejects_non_finite_sample")
        check(load(path) == first and list(path.parent.iterdir()) == [path],
              "serialization_failure_keeps_previous_complete_pair")
        save_checkpoint(path, second, indent=2)
        check(load(path) == second, "second_checkpoint_keeps_both_scales")


def main():
    check_checkpoint()
    check_lan_pair()
    check_android_selection()
    check_apple_profiles()
    check_build_paths()
    check_evidence_archive()
    check_metal()
    check_service()
    check_evidence()
    with TemporaryDirectory(prefix="tap2v-timing-test-") as tmp:
        check_keyboard(Path(tmp))
        check_metal_report(Path(tmp))
        check_presented_frames(Path(tmp))
        check_prepared_probes(Path(tmp))
        check_acknowledgement(Path(tmp))
        check_appkit_peer()
        check_mac_capture(Path(tmp))
        check_android_frames(Path(tmp))
        src, dst = Path(tmp) / "fixture", Path(tmp) / "report"
        src.mkdir()
        fixture(src, False)
        run = f"test={src}"
        report["measurements"](dst, [run])
        recheck(dst, 0, "inclusive_budget_and_read_only_recheck")
        fixture(src, True)
        packaged = runpy.run_path(str(SCRIPT.with_name("package-evidence.py")))["check_timings"]
        additional = dst / "revision-local"
        report["measurements"](additional, [run])
        check(packaged(dst) == 1, "additional_budget_miss_fails_delivery")
        report["measurements"](dst, [run])
        recheck(dst, 1, "sub_microsecond_overrun_fails_before_rounding")
        save(additional / "timing-summary.json", {})
        expect_rejected(lambda: packaged(dst), "main_overrun_does_not_hide_invalid_supplement")
        outliers = dst / "over-budget.csv"
        with outliers.open(encoding="utf-8-sig", newline="") as stream:
            table = list(csv.DictReader(stream))
        check(len(table) == 1 and table[0]["index_zero_based"] == "143" and
              float(table[0]["milliseconds"]) == 30.0001, "exact_outlier_preserved")
        for name in ("over-budget.csv", "capture-trace.csv"):
            f = dst / name
            original = f.read_bytes()
            f.write_bytes(original.splitlines(True)[0])
            recheck(dst, 2, "missing_rows_rejected_in_" + name)
            f.write_bytes(original)
        display = dst / "measurements/test/timings.json"
        changed = load(display)
        changed[0]["metrics"]["Max"] = 0
        save(display, changed)
        recheck(dst, 2, "mismatched_per_run_summary_rejected")
        expect_rejected(lambda: report["measurements"](dst, [run, f"duplicate={src}"]),
                        "same_directory_cannot_count_twice")
        rows = load(src / "iOS-10000.json")
        expected = len(rows)
        for field, value in [("p99", float("nan")), ("over", False)]:
            broken = [dict(rows[0], **{field:value}), *rows[1:]]
            expect_rejected(lambda: validate(broken, expected), "invalid_" + field + "_rejected")
        rows[1]["capture_offsets_ms"]["read"][0] = 0
        expect_rejected(lambda: validate(rows, expected), "out_of_order_stages_rejected")
        rows[0]["samples"].pop()
        expect_rejected(lambda: validate(rows, expected), "short_series_rejected")
    print("Timing report checks complete")


if __name__ == "__main__":
    main()
