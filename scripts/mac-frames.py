#!/usr/bin/env python3
"""Check Tap2V's own demo renderings without reading any desktop pixels."""
import argparse
import os
from pathlib import Path
import struct
import subprocess as sp
import tempfile

ROOT = Path(__file__).resolve().parents[1]
VIEWS = {
    "mac-list": ("home", []),
    "mac-grid": ("home", ["--grid", "--dark"]),
    "mac-english": ("home", ["--english", "--dark"]),
    "mac-search": ("search", []),
    "mac-editor": ("editor", []),
    "mac-draft": ("unsaved", []),
    "mac-tools": ("tools", []),
    "mac-rules": ("rules", []),
    "mac-settings": ("settings", []),
    "mac-access": ("permissions", []),
    "mac-access-en": ("permissions", ["--english", "--dark"]),
    "mac-preview": ("preview", ["--dark"]),
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--reports", type=Path, default=ROOT / "target" / "reports")
    parser.add_argument("--release", action="store_true")
    parser.add_argument("--wine", type=Path, help="Wine launcher for the separate D3D11 probe")
    parser.add_argument("--background", action="store_true", help="Keep the AppKit panel hidden during readback")
    args = parser.parse_args()
    if args.background and args.wine:
        parser.error("--background applies only to AppKit")
    args.reports.mkdir(parents=True, exist_ok=True)
    platform = "wine" if args.wine else "mac"
    backend = "d3d11" if args.wine else "metal"
    folder = Path(tempfile.mkdtemp(prefix=f"{platform}-frames-", dir=args.reports.resolve()))
    print(folder, flush=True)
    env = dict(os.environ)
    target = Path(env.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    env["CARGO_TARGET_DIR"] = str(target)
    cmd = ["cargo", "build", "--locked", "-p", "tap2v", "--bin", "tap2v", "--features", "metal-qa"]
    if args.wine:
        executable = [args.wine.resolve(strict=True),
                      (ROOT / "target/wine-smoke/qa-frames.exe").resolve(strict=True)]
    else:
        sp.run(cmd + (["--release"] if args.release else []), cwd=ROOT, check=True, env=env)
        executable = [target / ("release" if args.release else "debug") / "tap2v"]
    seen = set()
    for label, (view, flags) in VIEWS.items():
        if args.wine:
            if view in ("tools", "permissions"):  # AppKit services
                continue
            label = label.replace("mac-", "wine-")
        path = folder / (label + ".png")
        destination = ("Z:" if args.wine else "") + str(path)
        command = [*executable, "--smoke-ui", *flags]
        if args.background:
            command.append("--background")
        result = sp.run(command, timeout=45, stdout=sp.PIPE,
                        env={**env, "TAP2V_QA_SCREEN": destination, "TAP2V_QA_VIEW": view},
                        check=True)
        if args.background and b"test background_panel_stays_hidden ... ok" not in result.stdout:
            raise ValueError(f"Missing hidden panel check for {label}")
        data = path.read_bytes()
        if not data.startswith(b"\x89PNG\r\n\x1a\n") or data in seen:
            raise ValueError(f"Empty or repeated frame {view}")
        width, height = struct.unpack(">II", data[16:24])
        if width < 360 or height < 336 or b"test gpu_offscreen_demo_pixels ... ok" not in result.stdout:
            raise ValueError(f"Invalid GPU readback {view}")
        if view == "home":
            if b"test visible_demo_tile_content ... ok" not in result.stdout:
                raise ValueError(f"Missing tile content check for {label}")
            print(f"test {label}_{backend}_visible_tiles ... ok", flush=True)
        seen.add(data)
        print(f"test {label}_{backend}_readback ... ok", flush=True)
    print("D3D11 fixture suite complete" if args.wine else "Metal fixture suite complete")


if __name__ == "__main__":
    main()
