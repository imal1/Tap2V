#!/usr/bin/env python3
"""Archive this workspace's production/test sources and its validated local measurements."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import runpy
import subprocess as sp
import sys
import tempfile
import zipfile

from parity import CHECKLIST, join

RELEASE = runpy.run_path(str(Path(__file__).with_name("release-report.py")))
ROOT = RELEASE["ROOT"]
DIST = ROOT / "dist"
REPORT = DIST / "reports"
EXTENSIONS = {".rs", ".c", ".m", ".h", ".swift", ".java", ".py", ".md", ".toml", ".yml",
              ".xml", ".plist", ".lock", ".png", ".ico", ".icns", ".entitlements", ".sh",
              ".strings", ".rc"}
SOURCE = "Tap2V-source.zip"
EVIDENCE = "Tap2V-validation.zip"
MANIFEST = "SHA256SUMS"
INDEX = "validation-files.json"


def require(test, reason):
    if not test:
        raise ValueError(reason)


def digest(path):
    with path.open("rb") as stream:
        h = sha256()
        while data := stream.read(1024 * 1024):
            h.update(data)
        return h.hexdigest()


def source_files():
    roots = ["crates", "packaging", "scripts", "docs", ".cargo", ".gitignore",
             "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "README.md", "LICENSE"]
    names = sp.check_output(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard",
                             "--", *roots], cwd=ROOT)
    files = [ROOT / name for name in sorted(set(names.decode().rstrip("\0").split("\0")))]
    for path in files:
        require(path.suffix in EXTENSIONS or path.name in {".gitignore", "LICENSE"}, f"unexpected source: {path}")
    require(all(any(path.relative_to(ROOT).parts[0] == name for path in files) for name in roots),
            "missing source directory or manifest")
    return files


def evidence_files(report):
    files = []
    for path in sorted(report.rglob("*")):
        require(not path.is_symlink(), "links are not supported in evidence")
        if not path.is_file() or path.name == ".DS_Store" or path.relative_to(report).as_posix() in (MANIFEST, INDEX):
            continue
        require(path.suffix in (".png", ".json", ".md", ".csv"), f"unexpected evidence: {path}")
        data = path.read_bytes()
        if path.suffix == ".png":
            require(data.startswith(b"\x89PNG\r\n\x1a\n"), f"bad screenshot: {path}")
        else:
            # This is a final guard for local paths and key prefixes. Capture
            # and test generation must have used synthetic data throughout.
            for marker in (b"/Users/", b"/Volumes/", b"/private/tmp/", b"BEGIN PRIVATE KEY", b"tap2v1@"):
                require(marker not in data, f"review evidence for private data: {path}")
            if path.suffix == ".json":
                json.loads(data)
        files.append(path)
    return files


def inventory(root, files):
    result = []
    for path in files:
        require(path.is_file() and not path.is_symlink() and path.resolve().is_relative_to(root.resolve()),
                f"not a regular project file: {path}")
        result.append({"file": path.relative_to(root).as_posix(), "sha256": digest(path)})
    return result


def archive(path, root, files, prefix, create):
    members = [(f, prefix + "/" + f.relative_to(root).as_posix()) for f in files]
    if create:
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as bundle:
            for f, member in members:
                bundle.write(f, member)
    with zipfile.ZipFile(path) as bundle:
        require(bundle.namelist() == [m for _, m in members], f"archive entries differ: {path.name}")
        for f, member in members:
            require(bundle.read(member) == f.read_bytes(), f"archive mismatch: {member}")


def check_timings(report):
    failed = RELEASE["recheck_timings"](report)
    # A later, isolated run has its own populations and outliers. Verify it
    # even if the first run already missed the budget.
    additional = report / "revision-local"
    if additional.exists():
        require(additional.is_dir() and not additional.is_symlink(), "invalid additional timing report")
        print("Rechecking revision-local separately")
        failed = max(failed, RELEASE["recheck_timings"](additional))
    return failed


def check_reports(folder):
    read = lambda name: RELEASE["load"](REPORT / (name + ".json"))
    require(not read("test-gaps") and not read("sample-gaps"), "incomplete test or sample coverage")
    tests = read("tests")
    require(tests and all(row["status"] == "passed" for row in tests)
            and len(tests) == sum(row["total"] for row in read("test-counts")), "unsuccessful tests")
    require(join(CHECKLIST.read_text(encoding="utf-8"), tests) == read("parity")
            and all(row["subchecks"] == "passed" for row in read("parity")), "stale checklist")
    phases = runpy.run_path(str(Path(__file__).with_name("sync-phases.py")))
    require(phases["build"](REPORT) == read("service-phases"), "stale sync observations")
    require(phases["receive"](REPORT) == read("receive-phases"), "stale receive observations")
    RELEASE["bundles"](folder)
    for name in ("packages", "sizes"):
        require(RELEASE["load"](folder / (name + ".json")) == read(name), "stale packages")
    result = sp.check_output([sys.executable, ROOT / "scripts/source-share.py"], cwd=ROOT)
    require(json.loads(result) == read("source-share") and read("source-share")["pass"],
            "stale source counts")
    # A correctly measured miss is deliverable evidence. Preserve the failing
    # exit status after archiving and re-reading the actual bytes.
    return check_timings(REPORT)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true", help="create archives after validation")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=DIST, prefix=".verify-") as temp:
        folder = Path(temp)
        failed = check_reports(folder)
        stage = folder if args.write else DIST
        files = source_files()
        for name, base, selected in (
            ("source-files.json", ROOT, files),
            (INDEX, REPORT, None),
        ):
            paths = selected if selected is not None else evidence_files(REPORT)
            listing = inventory(base, paths)
            index = REPORT / name
            if args.write:
                RELEASE["save"](index, listing)
            require(RELEASE["load"](index) == listing, f"stale {name}")
            if base == ROOT:
                archive(stage / SOURCE, base, paths, "Tap2V", args.write)
            else:
                archive(stage / EVIDENCE, base, paths + [index], "Tap2V-validation", args.write)
            print(f"{name}: {len(paths)} matching files")
        sums = (folder / MANIFEST).read_text()
        for name in (SOURCE, EVIDENCE):
            sums += f"{digest(stage / name)}  {name}\n"
        if args.write:
            for name in (SOURCE, EVIDENCE):
                (stage / name).replace(DIST / name)
            (folder / MANIFEST).write_text(sums)
            (folder / MANIFEST).replace(REPORT / MANIFEST)
        require((REPORT / MANIFEST).read_text() == sums, "incorrect archive checksums")
        print("Archives match local packages, sources and evidence")
        if failed:
            print("Latency acceptance failed. See timing-summary.json and per-frame observations.")
        return failed


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, sp.CalledProcessError, ValueError, TypeError, KeyError, IndexError, zipfile.BadZipFile) as e:
        print(f"Delivery check failed: {e}", file=sys.stderr)
        sys.exit(2)
