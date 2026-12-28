#!/usr/bin/env python3
"""Count APK entries after inflation, plus all zip and signing overhead."""
import json
from pathlib import Path
import sys
import zipfile

apk, output = map(Path, sys.argv[1:])
with zipfile.ZipFile(apk) as z:
    files = [{"path": item.filename, "size": item.file_size} for item in z.infolist()]
    overhead = apk.stat().st_size - sum(item.compress_size for item in z.infolist())
files.append({"path":"Signature and zip metadata","size":overhead})
total = sum(item["size"] for item in files)
result = {"package":apk.name,"bytes":total,"download":apk.stat().st_size,
          "limit":10_000_000,"pass":total<=10_000_000,"files":files}
output.write_text(json.dumps(result,indent=2)+"\n")
print(f"{apk}  {total:,} bytes  ({apk.stat().st_size:,} APK)")
sys.exit(0 if result["pass"] else 1)
