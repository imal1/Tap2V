#!/usr/bin/env python3
"""Record uncompressed install size, including signatures and extensions."""
import json
from pathlib import Path
import sys

root, archive, output = map(Path, sys.argv[1:4])
files = sorted(p for p in root.rglob("*") if p.is_file() and not p.is_symlink())
assert files, f"Missing application in {root}"
sizes = [{"path": str(p.relative_to(root)), "size": p.stat().st_size} for p in files]
total = sum(entry["size"] for entry in sizes)
limit = 10_000_000
report = {"package": root.name, "bytes": total, "limit": limit, "pass": total <= limit,
          "download": archive.stat().st_size, "files": sizes}
output.write_text(json.dumps(report, indent=2) + "\n")
print(f"{root}  {total:,} bytes  ({archive.stat().st_size:,} compressed)")
sys.exit(0 if total <= limit else 1)
