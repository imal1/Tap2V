#!/usr/bin/env python3
"""Recheck private-interface or loopback runs from the standalone performance example."""
import argparse
import json
from pathlib import Path
import sys

from benchmark import BUDGET, SIZES, validate

DIRECTIONS = ("主机 → 客机", "客机 → 主机")


def collect(runs):
    if len(runs) != len(SIZES) or sorted(r["history"] for r in runs) != sorted(SIZES):
        raise ValueError("need one complete run at each history size")
    route, reopen = runs[0]["route"], runs[0]["reopen"]
    if route not in ("loopback", "private-ipv4") or type(reopen) is not bool:
        raise ValueError("invalid route or store state")
    label = "回环" if route == "loopback" else "私网接口"
    metrics, exceptions = [], []
    counts = {"samples": 0, "over": 0, "over_including_cursor": 0}
    for batch in sorted(runs, key=lambda r: r["history"]):
        if (batch["format"] != "tap2v-lan-v1" or batch["bytes"] != 1024
                or batch["route"] != route or batch["reopen"] is not reopen):
            raise ValueError("incompatible session settings")
        pairs = batch["directions"]
        if len(pairs) != len(DIRECTIONS):
            raise ValueError("incomplete delivery")
        for name, pair in zip(DIRECTIONS, pairs):
            expected = f'{batch["history"]} · {name}'
            for k, title in (("ack", "收到保存回执"), ("cursor", "含本机进度写入")):
                row = pair[k]
                if row["name"] != expected:
                    raise ValueError("wrong direction or scale")
                validate([row], 1)
                metrics.append({"name": f"{label} · {expected} · {title}",
                                "metrics": {p: row[p.lower()] for p in ("P50", "P95", "P99", "Max")},
                                "context": f'{row["over"]}/{row["n"]} > {BUDGET:g} ms',
                                "status": "failed" if row["over"] else "passed"})
            counts["samples"] += pair["ack"]["n"]
            counts["over"] += pair["ack"]["over"]
            counts["over_including_cursor"] += pair["cursor"]["over"]
            for i, (a, c) in enumerate(zip(pair["ack"]["samples"], pair["cursor"]["samples"])):
                if a <= 0 or a > c:
                    raise ValueError("invalid receipt ordering")
                if c > BUDGET:
                    exceptions.append(dict(name=expected, index=i, ack_ms=a, cursor_ms=c))
    return dict(route=route, reopen=reopen, **counts), metrics, exceptions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", type=Path, nargs=2,
                        help="one JSON per scale, from either endpoint")
    parser.add_argument("--out", type=Path, required=True, help="new result directory")
    args = parser.parse_args()
    runs = [json.loads(f.read_text(encoding="utf-8-sig")) for f in args.inputs]
    summary, metrics, exceptions = collect(runs)
    args.out.mkdir(parents=True, exist_ok=False)
    for key, data in (("summary", summary), ("timings", metrics), ("over-budget", exceptions)):
        (args.out / (key + ".json")).write_text(
            json.dumps(data, indent=2, ensure_ascii=False, allow_nan=False) + "\n", encoding="utf-8")
    print(json.dumps(summary))
    if summary["route"] == "loopback":
        print("This measures local processes only. No physical LAN was tested.", file=sys.stderr)
    return int(bool(exceptions))


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, TypeError, IndexError) as e:
        print(f"LAN report rejected: {e}", file=sys.stderr)
        sys.exit(2)
