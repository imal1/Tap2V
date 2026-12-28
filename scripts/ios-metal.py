#!/usr/bin/env python3
"""Instrument a separate iOS simulator QA build, leaving the workspace and registry sources intact."""
import argparse
import csv
import math
import json
from pathlib import Path
import os
import shutil
import subprocess as sp
import sys
import tempfile
from benchmark import BUDGET, ROOT, SAMPLES, SIZES, duration, validate

TRIPLE = "aarch64-apple-ios-sim"


def replace(file, old, new):
    data = file.read_text()
    if data.count(old) != 1:
        raise ValueError(f"Expected a single instrumentation site in {file.name}")
    file.write_text(data.replace(old, new))


def lock(path):
    import tomllib
    # Only the Apple renderer is switched from the registry to the same
    # version in the isolated copy. No implicit upgrades in this study.
    return sorted((p["name"], p["version"], "" if p["name"] == "gpui-fast-apple" else p.get("checksum", ""))
                  for p in tomllib.loads((path / "Cargo.lock").read_text())["package"])


def build():
    meta = ["cargo", "metadata", "--format-version", "1", "--offline", "--filter-platform", TRIPLE]
    deps = json.loads(sp.check_output(meta + ["--locked"], cwd=ROOT))
    source, = [Path(p["manifest_path"]).parent for p in deps["packages"]
               if p["name"] == "gpui-fast-apple" and p["version"] == "0.1.24"]
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="ios-metal-run-", dir=target))
    print(f"Isolated build at {work}", file=sys.stderr, flush=True)
    for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
        shutil.copyfile(ROOT / name, work / name)
    for folder in (".cargo", "crates", "packaging", "scripts"):
        shutil.copytree(ROOT / folder, work / folder, copy_function=shutil.copy,
                        ignore=shutil.ignore_patterns("__pycache__"))
    # Reuse only QA build products. The distribution build never resolves
    # a patched package. Do not mutate the files from Cargo's global cache.
    cache = target / "ios-metal-cache"
    cache.mkdir(exist_ok=True)
    (work / "target").symlink_to(cache, target_is_directory=True)
    apple = work / "renderer"
    shutil.copytree(source, apple)
    with (work / "Cargo.toml").open("a") as out:
        print('\n[patch.crates-io]\ngpui-fast-apple = { path = "renderer" }', file=out)
    renderer, = (apple / "src").rglob("metal_renderer.rs")
    hook = """        unsafe extern "C" {
            fn tv_timing_observe(commands: *const std::ffi::c_void);
        }
        // Register on the exact drawable and buffer selected for this scene.
        unsafe {
            tv_timing_observe(Retained::as_ptr(&command_buffer).cast());
        }
"""
    anchor = "        if self.presents_with_transaction {\n            command_buffer.commit();"
    replace(renderer, anchor, hook + anchor)
    ui = work / "crates/tap2v/src/ui"
    marker = "        self.paint = true;"
    replace(ui / "bench.rs", marker, marker + """
        unsafe extern "C" { fn tv_timing_begin(token: u32, elapsed: f64); }
        unsafe { tv_timing_begin(self.id as u32, self.started.elapsed().as_secs_f64()); }
""")
    replaced = '                    row["cadence"] = json!(if self.focus_first { "focused" } else { "burst" });'
    replace(ui / "bench.rs", replaced, replaced + """
                    if i < 3 {
                        unsafe extern "C" { fn tv_timing_value(token: u32, channel: u32) -> f64; }
                        let names = ["encoded_ms", "completed_ms", "gpu_start_ms", "gpu_end_ms", "status"];
                        for (k,name) in names.iter().enumerate() {
                            let values = (0..t.len()).map(|j| unsafe {
                                tv_timing_value((i*N+j) as u32, k as u32)
                            }).collect::<Vec<_>>();
                            row["metal"][*name] = json!(values);
                        }
                    }
""")
    anchor = "                        // Arm the observer in the actual GPUI paint pass."
    replace(ui / "view.rs", anchor, anchor + """
                        unsafe extern "C" { fn tv_timing_arm(token: u32); }
                        unsafe { tv_timing_arm(token as u32); }
""")
    with (work / "crates/tap2v/native/ios.m").open("a") as out:
        print("\n" + Path(__file__).with_name("ios-metal.m").read_text(), file=out)
    env = dict(os.environ, TAP2V_IOS_QA="1", CARGO_NET_OFFLINE="true")
    env.pop("CARGO_TARGET_DIR", None)
    sp.run(meta, cwd=work, check=True, env=env, stdout=sp.DEVNULL)
    if lock(work) != lock(ROOT):
        raise ValueError("Unexpected dependency change while preparing the Metal experiment")
    sp.run([sys.executable, "scripts/package-ios.py", "simulator"], cwd=work, check=True,
           stdout=sys.stderr, env=env)
    print(work, flush=True)


def observe(row):
    fields = ("encoded_ms", "completed_ms", "gpu_start_ms", "gpu_end_ms", "status")
    measured = row["metal"]
    if set(measured) != set(fields) or any(len(measured[field]) != SAMPLES for field in fields):
        raise ValueError("Missing Metal observations")
    for i, (encoded, done, begin, end, status) in enumerate(zip(*(measured[f] for f in fields))):
        if not (all(duration(v) for v in (encoded, done)) and
                all(type(v) in (int, float) and math.isfinite(v) for v in (begin, end)) and
                duration(status) and status in range(6)):
            raise ValueError("Invalid Metal timing sample")
        completed = encoded > 0 and done >= encoded and status == 4
        gpu = completed and done >= end >= begin >= encoded
        yield dict(index=i, app_ms=row["samples"][i], encoded_ms=encoded,
                   completed_ms=done, status=int(status), gpu_start_ms=begin, gpu_end_ms=end,
                   completion_observed=completed, gpu_observed=gpu)


def inspect(root, output=None):
    standalone = output is None
    if standalone:
        output = root
    output.mkdir(parents=True, exist_ok=True)
    observations, delayed, groups = [], [], []
    summary = dict(frames=0, completion_observed=0, gpu_observed=0,
                   completion_over=0, gpu_over=0)
    for size in SIZES:
        payload = json.loads((root / f"iOS-{size}.json").read_text())
        validate(payload, 4, ios=True)
        for n, entry in enumerate(payload):
            if entry["name"].partition(" · ")[0] != str(size) or ("metal" in entry) != (n < 3):
                raise ValueError("Unexpected scale or misplaced frame observer")
            if n == 3:
                continue  # Copying text out has no corresponding rendered frame.
            name = entry["name"].removesuffix(" → GPUI 帧提交")
            frames = list(observe(entry))
            observations.extend(dict(name=name, **f) for f in frames)
            summary["frames"] += len(frames)
            for stage, field, title in (("completion", "completed_ms", "Metal 完成回调"),
                                        ("gpu", "gpu_end_ms", "GPU 结束时间")):
                observed = [f for f in frames if f[stage+"_observed"]]
                over = [f for f in observed if f[field] > BUDGET]
                delayed.extend(dict(name=name, endpoint=stage, index=f["index"], ms=f[field]) for f in over)
                summary[stage+"_observed"] += len(observed)
                summary[stage+"_over"] += len(over)
                if len(observed) == SAMPLES:
                    values = sorted(f[field] for f in observed)
                    stats = {f"P{p}":round(values[math.ceil(p*SAMPLES/100)-1], 3) for p in (50,95,99)}
                    stats["Max"] = round(values[-1], 3)
                    groups.append(dict(name=f"{name} · {title}", metrics=stats,
                                       status="failed" if over else "passed",
                                       context=f"{len(over)}/{SAMPLES} > {BUDGET:g} ms"))
    with (output / "metal-frames.csv").open("w", encoding="utf-8-sig", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(observations[0]))
        writer.writeheader()
        writer.writerows(observations)
    for filename, value in (("summary", summary), ("timings", groups), ("over-budget", delayed)):
        (output / ("metal-" + filename + ".json")).write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")
    if standalone:
        print(json.dumps(summary))
    if min(summary["completion_observed"], summary["gpu_observed"]) != summary["frames"]:
        if standalone:
            print("Missing completion callbacks or GPU timestamps. Incomplete groups have no percentiles.", file=sys.stderr)
        return 2
    return int(bool(delayed))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--build", action="store_true", help="Print the path of a separate simulator build tree")
    mode.add_argument("--inspect", type=Path, help="Recompute completion and GPU times from the QA directory")
    args = parser.parse_args()
    if args.build:
        build()
    else:
        raise SystemExit(inspect(args.inspect))


if __name__ == "__main__":
    main()
