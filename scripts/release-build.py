#!/usr/bin/env python3
"""Run Cargo for distributable binaries without embedding the local Rust registry path."""
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys


def build_options(args, env, cargo_home, host):
    # file!() and panic locations survive "strip". Map only Cargo's source
    # directory, leaving filesystem paths used by build scripts unchanged.
    cargo = Path(cargo_home).absolute()
    flags = [f"--remap-path-prefix={p}=/cargo"
             for p in dict.fromkeys((cargo, cargo.resolve()))]
    target = args[args.index("--target") + 1] if "--target" in args else None
    if (target is None and host == "darwin") or (target and "-apple-" in target):
        flags.append("-Clink-arg=-Wl,-reproducible")
    if target == "aarch64-linux-android":
        flags.append("-Clink-arg=-Wl,-z,max-page-size=16384")
    # Respect higher-priority flag sources and preserve flags containing spaces.
    # Otherwise merge at the target level, leaving other Cargo target settings in effect.
    if "CARGO_ENCODED_RUSTFLAGS" in env:
        existing = env["CARGO_ENCODED_RUSTFLAGS"]
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(([existing] if existing else []) + flags)
    elif "RUSTFLAGS" in env:
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(env["RUSTFLAGS"].split() + flags)
    else:
        if "CARGO_BUILD_RUSTFLAGS" in env:
            flags = env["CARGO_BUILD_RUSTFLAGS"].split() + flags
        return ["--config", "target.'cfg(all())'.rustflags=" + json.dumps(flags, ensure_ascii=False)]
    return []


def check_sources(args, env, root):
    """Reject a cached executable that still depends on a different source checkout."""
    if "tap2v" not in args or "--example" in args:
        return
    target = Path(env.get("CARGO_TARGET_DIR") or root / "target")
    if "--target" in args:
        target /= args[args.index("--target") + 1]
    profile = args[args.index("--profile") + 1] if "--profile" in args else (
        "release" if "--release" in args else "debug")
    entry = "libtap2v" if "--lib" in args else "tap2v"
    expected = {entry: ["core/src/store.rs", "sync/src/lib.rs", "tap2v/src/launch.rs"]}
    if "tap2v-extensions" in args:
        expected["libtap2v_extensions"] = ["core/src/store.rs", "extensions/src/lib.rs"]
    for artifact, modules in expected.items():
        depfile = target / profile / (artifact + ".d")
        files = {Path(value.replace("\\ ", " ")).resolve()
                 for value in re.split(r"(?<!\\)\s+", depfile.read_text()) if value.endswith(".rs")}
        for module in modules:
            if (root / "crates" / module).resolve() not in files:
                raise ValueError(f"{artifact} does not reference the current {module}. "
                                 "Use a separate Cargo target directory for each source checkout.")


def main():
    env = os.environ.copy()
    args = sys.argv[1:]
    opts = build_options(args, env, env.get("CARGO_HOME") or Path.home() / ".cargo", sys.platform)
    result = sp.call(["cargo", "build", *opts, *args], env=env)
    if result == 0:
        check_sources(args, env, Path.cwd())
    return result


if __name__ == "__main__":
    raise SystemExit(main())
