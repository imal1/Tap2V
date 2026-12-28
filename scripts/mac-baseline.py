#!/usr/bin/env python3
"""Size a separately signed single-window sample with the locked workspace profile."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess as sp
import tempfile
import sys

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/reports/minimal-mac.json")
    args = parser.parse_args()
    if platform.system() != "Darwin":
        parser.error("run on macOS")
    lock = (ROOT / "Cargo.lock").read_bytes()
    version, = re.findall(r'(?m)^name = "gpui-fast"\nversion = "([^"]+)"$', lock.decode())
    meta = sp.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
                           cwd=ROOT)
    target = Path(json.loads(meta)["target_directory"])
    sp.run([sys.executable, "scripts/release-build.py", "--locked", "--release", "-p", "tap2v",
            "--example", "baseline_panel"], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(dir=target, prefix="panel-size-") as folder:
        app = Path(folder) / "Probe.app"
        exe = app / "Contents/MacOS/Probe"
        exe.parent.mkdir(parents=True)
        shutil.copy(target / "release/examples/baseline_panel", exe)
        info = dict(CFBundleExecutable="Probe", CFBundleDevelopmentRegion="en",
                    CFBundleIdentifier="app.tap2v.probe", CFBundlePackageType="APPL",
                    CFBundleVersion="1", NSHighResolutionCapable=True, LSUIElement=True,
                    LSMinimumSystemVersion="14.6")
        (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
        for command in (["xcrun", "strip", "-x", exe], ["codesign", "--force", "--sign", "-", app],
                        ["codesign", "--verify", "--strict", "--deep", app]):
            sp.run(command, check=True)
        arch = sp.check_output(["lipo", "-archs", exe], text=True).strip()
        if arch not in ("arm64", "x86_64"):
            raise ValueError(f"expected single architecture, found {arch}")
        process = sp.run([exe], check=True, text=True, timeout=30, stdout=sp.PIPE)
        if "layout completed" not in process.stdout:
            raise RuntimeError("sample did not finish drawing")
        files = [{"path": p.relative_to(app).as_posix(), "size": p.stat().st_size}
                 for p in sorted(app.rglob("*")) if p.is_file() and not p.is_symlink()]
    size = sum(v["size"] for v in files)
    result = dict(name="gpui-fast · 单窗文字样例", arch=arch, version=version, signed="ad hoc",
                  layout=True, bytes=size, files=files, lock_sha256=hashlib.sha256(lock).hexdigest())
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
    print(f"gpui-fast {version} {arch} · {size:,} bytes · layout verified")
    return int(size > 10_000_000)


if __name__ == "__main__":
    raise SystemExit(main())
