#!/usr/bin/env python3
"""Count effective lines of first-party production sources in this workspace."""
from collections import Counter
import json
from pathlib import Path
import argparse
import re

LANGS = {".rs": "Rust", ".h": "Objective-C", ".m": "Objective-C",
         ".swift": "Swift", ".java": "Java", ".kt": "Kotlin", ".mm": "Objective-C++",
         ".cpp": "C++", ".c": "C"}
BASE = Path(__file__).resolve().parents[1]
EXCLUDE = {"build.rs", "Icon.swift", "bench.rs", "exercise.rs"}
QA = re.compile(r'^\s*(?:#\[cfg\((?:test|feature = "qa"|any\(test, feature = "qa"\)|all\([^\]]*feature = "(?:metal-)?qa"[^\]]*\))\)\]|'
                r'(?:let smoke = |if (?:hidden && )?smoke(?: && | \{))|'
                r'pub(?:\(crate\))? fn (?:samples|smoke)\(|'
                r'if \(\[op isEqual:@"(?:test-[^"]+|title-test|note-visible)"\] && testing\))')
# Preserve line numbers. Quoted strings shield comment markers in URLs, patterns
# and Objective-C literals. No dependency or generated build directories are read.
TOKEN = re.compile(r'''(?s)(?:b?r(?P<h>\#*)"(?:(?!"(?P=h)).)*"(?P=h)|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])')|(?P<comment>//[^\n]*|/\*.*?\*/)''')


def effective(path):
    source = path.read_text()
    # Both arms of the desktop readback gate are QA-only. Fold this
    # multi-line attribute before scanning statements and balancing braces.
    if path.suffix == ".rs":
        source = re.sub(
            r'#\[cfg\(any\(\s*all\(target_os = "macos", feature = "metal-qa"\),'
            r'\s*all\(target_os = "windows", feature = "d3d-qa"\)\s*\)\)\]',
            '#[cfg(feature = "qa")]', source)
    def strip(match):
        nl = "\n" * match.group().count("\n")
        return nl if match.group("comment") is not None else "V" + nl
    masked = TOKEN.sub(strip, source)
    original = source.split("\n")
    skip = False
    level = 0
    lines = 0
    for i, line in enumerate(masked.split("\n")):
        line = line.strip()
        if not line:
            continue
        if not skip and QA.match(original[i]):
            skip = True
            if line.startswith("#[cfg("):
                continue
        if skip:
            opened = "{" in line
            level += sum(line.count(c) for c in "({[") - sum(line.count(c) for c in ")}]")
            if level <= 0 and (opened or line.endswith(("}", ";", ","))):
                skip = False
                level = 0
            continue
        lines += 1
    if skip:
        raise RuntimeError(f"Unclosed test section in {path}")
    return lines


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    per_file = {}
    counts = Counter()
    for root in ("crates", "packaging"):
        for path in sorted((BASE / root).rglob("*")):
            if path.suffix not in LANGS or path.name in EXCLUDE:
                continue
            if root == "crates" and not {"src", "native"}.intersection(path.relative_to(BASE).parts):
                continue
            n = effective(path)
            counts[LANGS[path.suffix]] += n
            per_file[str(path.relative_to(BASE))] = n
    total = sum(counts.values())
    result = {"total": total, "rust": counts["Rust"], "languages": counts,
              "rust_percent": round(counts["Rust"] / total * 100, 3),
              "pass": counts["Rust"] * 100 >= total * 60, "files": per_file}
    text = json.dumps(result, indent=2) + "\n"
    if args.output:
        args.output.write_text(text)
    else:
        print(text, end="")
    return 0 if result["pass"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
