#!/usr/bin/env python3
"""Measure GPUI's selected Metal drawable in an isolated Apple Silicon build."""
import argparse
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import runpy
import shutil
import subprocess as sp
import sys
import tempfile
from benchmark import BUDGET, ROOT, SAMPLES, SIZES, duration, validate

apple = runpy.run_path(str(Path(__file__).with_name("ios-metal.py")))
replace, lock = apple["replace"], apple["lock"]
STAGES = ("armed", "requested", "got_drawable")
FIELDS = ["encoded_ms", "completed_ms", "gpu_start_ms", "gpu_end_ms", "status",
          "presented_ms", "notification_ms"]
CADENCES = ("present", "burst", "follow")


def inputs(root=ROOT):
    paths = [root / name for name in (
        "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml",
        "scripts/mac-present.py", "scripts/mac-present.m", "scripts/ios-metal.py",
        "scripts/benchmark.py", "scripts/compile-intents.sh", "scripts/release-build.py")]
    for folder in ("crates", "packaging"):
        paths.extend(p for p in (root / folder).rglob("*")
                     if p.is_file() and p.suffix in (".rs", ".toml", ".h", ".m", ".swift"))
    return {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(paths)}


def prepare(directory):
    # Run compilation separately so the display only needs to stay active
    # for actual rendering. Never overwrite a previously measured set.
    directory.mkdir(parents=True, exist_ok=False)
    manifest = {"inputs": inputs(), "executables": {}}
    for cadence in CADENCES:
        binary = build(follow=cadence == "follow", burst=cadence == "burst")
        dest = directory / cadence
        shutil.copy(binary, dest)
        manifest["executables"][cadence] = hashlib.sha256(dest.read_bytes()).hexdigest()
    if inputs() != manifest["inputs"]:
        raise ValueError("sources changed while building the Metal probes")
    (directory / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")


def prepared(directory, cadence):
    manifest = json.loads((directory / "manifest.json").read_text())
    if cadence not in CADENCES or manifest["inputs"] != inputs():
        raise ValueError("wrong Metal probe mode or outdated sources")
    binary = directory / cadence
    if (not binary.is_file() or binary.is_symlink() or not os.access(binary, os.X_OK)
            or hashlib.sha256(binary.read_bytes()).hexdigest() != manifest["executables"][cadence]):
        raise ValueError("prepared Metal probe differs from the build manifest")
    return binary


def build(follow=False, burst=False):
    if follow and burst:
        raise ValueError("follow-up draws require a gap before the next operation")
    metadata = ["cargo", "metadata", "--format-version", "1", "--offline",
                "--filter-platform", "aarch64-apple-darwin"]
    deps = json.loads(sp.check_output(metadata + ["--locked"], cwd=ROOT))
    source, = [Path(p["manifest_path"]).parent for p in deps["packages"]
               if p["name"] == "gpui-fast-apple" and p["version"] == "0.1.24"]
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    cache = target / "mac-present-cache"
    work = Path(tempfile.mkdtemp(prefix="mac-present-run-", dir=target))
    print(f"Isolated presentation probe at {work}", file=sys.stderr, flush=True)
    for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
        shutil.copyfile(ROOT / name, work / name)
    for folder in (".cargo", "crates", "packaging", "scripts"):
        # A previous probe can still exist alongside this one. Give each copy
        # fresh mtimes so the shared QA target recompiles local Rust sources.
        shutil.copytree(ROOT / folder, work / folder, copy_function=shutil.copy,
                        ignore=shutil.ignore_patterns("__pycache__"))
    renderer = work / "renderer"
    shutil.copytree(source, renderer)
    with (work / "Cargo.toml").open("a") as cargo:
        print('\n[patch.crates-io]\ngpui-fast-apple = { path = "renderer" }', file=cargo)
    path = renderer / "src/metal_renderer.rs"
    # Keep the draw and nextDrawable boundaries separate. This also
    # distinguishes waiting for a display link from acquiring the texture.
    mark = "        let Some(drawable) = layer.nextDrawable() else {"
    replace(path, mark, """        unsafe extern "C" { fn tv_present_stage(stage: u32); }
        unsafe { tv_present_stage(1); }
""" + mark)
    mark = "        crate::fast::missed_present::got_drawable(&self.fast_missed_present);"
    replace(path, mark, "        unsafe { tv_present_stage(2); }\n" + mark)
    anchor = "        if self.presents_with_transaction {\n            command_buffer.commit();"
    replace(path, anchor, """        unsafe extern "C" {
            fn tv_present_observe(commands: *const std::ffi::c_void, surface: *const std::ffi::c_void);
        }
        unsafe {
            tv_present_observe(Retained::as_ptr(&command_buffer).cast(), Retained::as_ptr(&drawable).cast());
        }
""" + anchor)
    with (work / "scripts/mac-consumer.m").open("a") as out:
        if follow:
            print('\n#define TV_FOLLOW_DRAWS 1', file=out)
        print('\n#import "mac-present.m"', file=out)
    ui = work / "crates/tap2v/src/ui"
    marker = "        self.paint = true;"
    replace(ui / "bench.rs", marker, marker + """
        unsafe extern "C" { fn tv_timing_begin(token: u32, elapsed: f64); }
        unsafe { tv_timing_begin(self.id as u32, self.started.elapsed().as_secs_f64()); }
""")
    marker = "                        // Arm the observer in the actual GPUI paint pass."
    replace(ui / "view.rs", marker, marker + """
                        unsafe extern "C" { fn tv_timing_arm(token: u32); }
                        unsafe extern "C" { fn tv_present_stage(index: u32); }
                        unsafe { tv_timing_arm(token as u32); tv_present_stage(0); }
""")
    marker = "        let id = sample.id;"
    # For a stable observation interval keep the same content visible until
    # the callback arrives. Burst mode instead matches the ordinary window
    # cadence, so the next event can supersede a pending drawable.
    if not burst:
        replace(ui / "bench.rs", marker, marker + """
        if !sample.pending && (1..=3*N).contains(&id) {
            unsafe extern "C" { fn tv_present_ready(token: u32) -> i32; }
            if unsafe { tv_present_ready((id - 1) as u32) } == 0 {
                if sample.started.elapsed() < Duration::from_millis(500) {
                    return Ok(());
                }
                if id == 3 {
                    ensure!((0..3).any(|token| unsafe { tv_present_ready(token) != 0 }),
                            "no Metal presentation callbacks for visible window");
                }
            }
        }
""")
    cadence = "follow" if follow else "burst" if burst else "present"
    marker = '                let mut row = summarize(i, t, " → GPUI 帧提交");'
    replace(ui / "bench.rs", marker, marker + """
                if i < 3 {
                    row["mac_cadence"] = json!(""" + json.dumps(cadence) + """);
                    unsafe extern "C" { fn tv_present_value(token: u32, channel: u32) -> f64; }
                    let names = """ + json.dumps(FIELDS) + """;
                    for (k, name) in names.iter().enumerate() {
                        let v = (0..t.len()).map(|j| unsafe {
                            tv_present_value((i*N+j) as u32, k as u32)
                        }).collect::<Vec<_>>();
                        row["mac_present"][*name] = json!(v);
                    }
                    for (k, name) in """ + json.dumps(STAGES) + """.iter().enumerate() {
                        let v = (0..t.len()).map(|j| unsafe {
                            tv_present_value((i*N+j) as u32, (7+k) as u32)
                        }).collect::<Vec<_>>();
                        row["render_offsets_ms"][*name] = json!(v);
                    }
                }
""")
    if follow:
        # The new FFI reader can report overflow. Propagate that failure from
        # the per-row iterator through Sample::output before publishing JSON.
        replace(ui / "bench.rs", """                row
            })
            .collect();""", """                Ok(row)
            })
            .collect::<Result<Vec<_>>>()?;""")
        anchor = '            unsafe extern "C" { fn tv_present_ready(token: u32) -> i32; }'
        replace(ui / "bench.rs", anchor, anchor + """
            unsafe extern "C" { fn tv_visible_done(token: u32, expired: i32) -> i32; }
            let expired = sample.started.elapsed() >= Duration::from_millis(500);
            if unsafe { tv_visible_done((id - 1) as u32, expired as i32) } == 0 {
                return Ok(());
            }
""")
        anchor = '                    unsafe extern "C" { fn tv_present_value(token: u32, channel: u32) -> f64; }'
        replace(ui / "bench.rs", anchor, anchor + """
                    unsafe extern "C" {
                        fn tv_visible_read(token: u32, n: u32, values: *mut f64) -> i32;
                    }
                    let mut extra = Vec::with_capacity(t.len());
                    for j in 0..t.len() {
                        let mut frames = Vec::new();
                        loop {
                            let mut v = [0.0_f64; 3];
                            let ok = unsafe {
                                tv_visible_read((i*N+j) as u32, frames.len() as u32, v.as_mut_ptr())
                            };
                            ensure!(ok >= 0, "too many replacement drawables");
                            if ok == 0 { break; }
                            frames.push(v);
                        }
                        extra.push(frames);
                    }
                    row["mac_follow"] = json!(extra);
""")
    env = dict(os.environ, CARGO_NET_OFFLINE="true", CARGO_TARGET_DIR=str(cache))
    sp.run(metadata, cwd=work, check=True, env=env, stdout=sp.DEVNULL)
    if lock(work) != lock(ROOT):
        raise ValueError("dependency change in the macOS presentation experiment")
    args = ["--locked", "--offline", "--release", "-p", "tap2v", "--bin", "tap2v", "--features", "qa"]
    sp.run(["cargo", "build", *args], cwd=work, check=True, env=env, stdout=sys.stderr)
    runpy.run_path(str(ROOT / "scripts/release-build.py"))["check_sources"](args, env, work)
    return cache / "release/tap2v"


def observe(row):
    trace = row["mac_present"]
    if set(trace) != set(FIELDS) or any(len(trace[f]) != SAMPLES for f in FIELDS):
        raise ValueError("missing drawable observations")
    stages = row.get("render_offsets_ms")
    if "render_offsets_ms" in row and (
            not isinstance(stages, dict) or set(stages) != set(STAGES)
            or any(not isinstance(stages[f], list) or len(stages[f]) != SAMPLES for f in STAGES)):
        raise ValueError("partial rendering stages")
    for i, values in enumerate(zip(*(trace[f] for f in FIELDS))):
        encoded, completed, start, end, status, displayed, notified = values
        if (not all(type(v) in (int, float) and math.isfinite(v) for v in values)
                or not all(duration(v) for v in (encoded, completed, notified, status))
                or status not in range(6)):
            raise ValueError("invalid drawable observation")
        command_ok = encoded > 0 and status == 4 and completed >= encoded
        gpu = command_ok and encoded <= start <= end <= completed
        visible = command_ok and displayed >= encoded and notified > 0
        offsets = {}
        if stages:
            times = [stages[key][i] for key in STAGES]
            # An absent drawable also lacks later offsets and fails the
            # presentation requirement. An impossible order invalidates the data.
            previous = row["before_frame_ms"][i] if "before_frame_ms" in row else 0
            stopped = False
            for value in [*times, encoded]:
                if not duration(value) or (value > 0 and (stopped or value < previous)):
                    raise ValueError("inconsistent rendering stages")
                previous = value
                stopped = value == 0
            offsets = {f"{name}_ms": t for name, t in zip(STAGES, times)}
        yield dict(index=i, app_ms=row["samples"][i], **offsets, **dict(zip(FIELDS, values)),
                   gpu_observed=gpu, presented=visible, dropped=notified > 0 and displayed == 0)


def visibility(frame, extras):
    """Earliest system timestamp, keeping unobserved and dropped attempts distinct."""
    if not isinstance(extras, list) or len(extras) > 64:
        raise ValueError("invalid number of follow-up drawables")
    first = frame["presented_ms"] if frame["presented"] else None
    earliest = first
    position = 0 if first is not None else None
    previous = frame["encoded_ms"]
    dropped = unobserved = 0
    for offset, item in enumerate(extras, start=1):
        if not isinstance(item, list) or len(item) != 3 or not all(map(duration, item)):
            raise ValueError("invalid replacement drawable")
        encoded, displayed, notified = item
        if (previous <= 0 or encoded < previous or (displayed and (displayed < encoded or not notified))
                or (notified and notified < encoded)):
            raise ValueError("inconsistent follow-up timestamps")
        if not notified:
            unobserved += 1
        elif not displayed:
            dropped += 1
        elif earliest is None or displayed < earliest:
            earliest, position = displayed, offset
        previous = encoded
    return dict(index=frame["index"], first_ms=first, first_dropped=frame["dropped"],
                more=len(extras), more_dropped=dropped, more_missing=unobserved,
                visible_ms=earliest, visible_index=position,
                recovered=first is None and earliest is not None,
                over=earliest is not None and earliest > BUDGET)


def write_visibility(directory, rows):
    with (directory / "visible.csv").open("w", encoding="utf-8-sig", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)
    summary = []
    metrics = []
    for scale, op in dict.fromkeys((row["size"], row["operation"]) for row in rows):
        cohort = [r for r in rows if r["size"] == scale and r["operation"] == op]
        n = len(cohort)
        if n != SAMPLES:
            raise ValueError("incomplete visible-frame cohort")
        measured = sorted(r["visible_ms"] for r in cohort if r["visible_ms"] is not None)
        late = sum(r["over"] for r in cohort)
        label = f"{scale} · {op}"
        summary.append(dict(name=label, n=n, visible=len(measured), over=late, missing=n-len(measured),
                            first_dropped=sum(r["first_dropped"] for r in cohort),
                            recovered=sum(r["recovered"] for r in cohort),
                            additional=sum(r["more"] for r in cohort),
                            additional_dropped=sum(r["more_dropped"] for r in cohort),
                            additional_missing=sum(r["more_missing"] for r in cohort)))
        if len(measured) == n:
            stats = {f"P{p}":round(measured[math.ceil(p*n/100)-1], 3) for p in (50,95,99)}
            stats["Max"] = round(measured[-1], 3)
            metrics.append(dict(name=label, metrics=stats, status="failed" if late else "passed",
                                context=f"{late}/{n} > {BUDGET:g} ms"))
    for name, result in (("visible-summary", summary), ("visible-times", metrics)):
        (directory / (name + ".json")).write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")


def inspect(root, output=None):
    directory = output or root
    directory.mkdir(parents=True, exist_ok=True)
    frames, anomalies, groups = [], [], []
    summary = dict(frames=0, gpu_observed=0, gpu_over=0, presented=0, presented_over=0,
                   dropped=0, missing=0, notification_before_display=0)
    detailed = follow = None
    visible = []
    for size in SIZES:
        rows = json.loads((root / f"window-{size}.json").read_text())
        validate(rows, 4)
        if detailed is None:
            detailed = "render_offsets_ms" in rows[0]
            follow = "mac_follow" in rows[0]
            # Older measurements did not record this detail. Leave their
            # summaries unchanged. New files must agree across both scales.
            if "mac_cadence" in rows[0]:
                cadence = rows[0]["mac_cadence"]
                if cadence not in ("present", "burst", "follow") or follow != (cadence == "follow"):
                    raise ValueError("invalid macOS presentation cadence")
                summary["cadence"] = cadence
        for pos, row in enumerate(rows):
            if (("mac_cadence" in row) != ("cadence" in summary and pos < 3)
                    or (pos < 3 and row.get("mac_cadence") != summary.get("cadence"))):
                raise ValueError("inconsistent macOS presentation cadence")
            if ("mac_follow" in row) != (follow and pos < 3):
                raise ValueError("missing or misplaced follow-up records")
            if ("render_offsets_ms" in row) != (detailed and pos < 3):
                raise ValueError("missing or misplaced rendering stages")
            scale, _, name = row["name"].partition(" · ")
            if (scale != str(size) or row.get("mode") != "window"
                    or ("mac_present" in row) != (pos < 3)):
                raise ValueError("missing or misplaced presentation records")
            if pos == 3:
                continue
            operation = name.removesuffix(" → GPUI 帧提交")
            records = list(observe(row))
            if follow:
                extra = row["mac_follow"]
                if not isinstance(extra, list) or len(extra) != len(records):
                    raise ValueError("incomplete follow-up records")
                visible.extend(dict(size=size, operation=operation, **visibility(f, draws))
                               for f, draws in zip(records, extra))
            frames.extend(dict(size=size, operation=operation, **f) for f in records)
            summary["frames"] += len(records)
            summary["dropped"] += sum(f["dropped"] for f in records)
            summary["missing"] += sum(not f["presented"] and not f["dropped"] for f in records)
            summary["notification_before_display"] += sum(
                f["presented"] and f["notification_ms"] < f["presented_ms"] for f in records)
            for flag, field, label, counter in (
                ("gpu_observed", "gpu_end_ms", "GPU 完成", "gpu_over"),
                ("presented", "presented_ms", "系统呈现", "presented_over"),
            ):
                observed = [f for f in records if f[flag]]
                late = sum(f[field] > BUDGET for f in observed)
                summary[flag] += len(observed)
                summary[counter] += late
                for f in records:
                    if not f[flag] or f[field] > BUDGET:
                        anomalies.append(dict(size=size, operation=operation, field=field, index=f["index"],
                                              reason="budget" if f[flag] else "dropped" if flag == "presented"
                                              and f["dropped"] else "unobserved", ms=f[field] if f[flag] else None))
                if len(observed) == SAMPLES:
                    values = sorted(f[field] for f in observed)
                    stats = {f"P{p}":round(values[math.ceil(p*SAMPLES/100)-1], 3) for p in (50,95,99)}
                    stats["Max"] = round(values[-1], 3)
                    groups.append(dict(name=f"{size} · {operation} · {label}", metrics=stats,
                                       status="failed" if late else "passed",
                                       context=f"{late}/{SAMPLES} > {BUDGET:g} ms"))
    with (directory / "frames.csv").open("w", encoding="utf-8-sig", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=list(frames[0]))
        writer.writeheader()
        writer.writerows(frames)
    for name, value in [("observations", summary), ("exceptions", anomalies), ("endpoints", groups)]:
        (directory / (name + ".json")).write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")
    if follow:
        write_visibility(directory, visible)
    if output is None:
        print(json.dumps(summary))
    if min(summary["presented"], summary["gpu_observed"]) < summary["frames"]:
        return 2
    return int(bool(anomalies))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--prepare", type=Path, help="build three probe variants in a new directory")
    mode.add_argument("--inspect", type=Path, help="check and report an existing --mac-present benchmark")
    args = parser.parse_args()
    if args.prepare:
        prepare(args.prepare)
    else:
        raise SystemExit(inspect(args.inspect))
