#!/usr/bin/env python3
"""Pair the local observations for the same delayed transmission, without summing different clocks."""
from collections import defaultdict
import argparse
import json
import math
from pathlib import Path
import re

from benchmark import BUDGET, SAMPLES, SIZES, duration, validate


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def observations(rows):
    validate(rows, 4)
    for pos, sender in enumerate(rows):
        receiver = rows[pos ^ 1]
        scale, arrow, state, mode = sender["name"].split(" · ")
        opposite = " → ".join(reversed(arrow.split(" → ")))
        if receiver["name"] != " · ".join([scale, opposite, state, mode]):
            raise ValueError("Different operations in peer trace")
        stages = defaultdict(lambda: defaultdict(list))
        for side, record in (("sender", sender), ("receiver", receiver)):
            for tag, index, phase, duration in record["phase_over_3ms"]:
                if not (tag in {"h", "g"} and type(index) is int and 0 <= index < sender["n"]
                        and isinstance(phase, str) and phase and math.isfinite(duration) and duration > 3):
                    raise ValueError("Invalid peer phase event")
                if tag == "hg"[pos % 2]:
                    stages[index][side, phase].append(duration)
        for index, total in enumerate(sender["samples"]):
            if total <= BUDGET:
                continue
            phases = [dict(side=side, phase=phase, count=len(values), max_ms=max(values))
                      for (side, phase), values in stages[index].items()]
            yield dict(name=sender["name"], index=index, total_ms=total,
                       phases=sorted(phases, key=lambda item: -item["max_ms"]))


def build(report):
    details = []
    expected = 0
    samples = 0
    for label in read(report / "measurement-order.json"):
        if not re.fullmatch(r"[\w-]+", label):
            raise ValueError("Invalid run label")
        folder = report / "measurements" / label
        files = sorted({r["source"] for r in read(folder / "summary.json") if r["source"].startswith("service-")})
        for file in files:
            if not re.fullmatch(r"service-[\w-]+\.json", file):
                raise ValueError("Invalid service file")
            rows = read(folder / file)
            details.extend(dict(run=label, file=file, **row) for row in observations(rows))
            expected += sum(row["over"] for row in rows)
            samples += sum(row["n"] for row in rows)
    if len(details) != expected or not samples:
        raise ValueError("Missing service observations")
    return dict(samples=samples, over=expected, delayed=sorted(details, key=lambda item: -item["total_ms"]))


def receive_observations(rows):
    """Correlate receiver delays within each numbered 1,000-message block."""
    validate(rows, len(SIZES) * 12)
    order = ("receive_begin", "receive_store", "receive_commit")
    for pos, record in enumerate(rows):
        size, block = SIZES[pos // 12], pos % 12
        if record["name"] != f"{size} · 持续落库 · 第 {block + 1} 千条":
            raise ValueError("Invalid receive block")
        events = defaultdict(dict)
        previous = (-1, -1)
        entries = record.get("phase_over_1ms")
        if not isinstance(entries, list):
            raise ValueError("Missing receive trace")
        for event in entries:
            if not isinstance(event, list) or len(event) != 3:
                raise ValueError("Invalid receive event")
            index, phase, ms = event
            if (type(index) is not int or not 0 <= index < SAMPLES or phase not in order
                    or not duration(ms) or ms <= 1 or (index, order.index(phase)) <= previous):
                raise ValueError("Invalid or unordered receive phase")
            previous = index, order.index(phase)
            events[index][phase] = ms
        for index, total in enumerate(record["samples"]):
            if total > BUDGET:
                phases = events.get(index, {})
                yield dict(size=size, block=block + 1, index=index, sequence=block*SAMPLES + index,
                           total_ms=total, phases=phases, longest=max(phases, key=phases.get, default=None))


def receive(report):
    delayed = []
    total = 0
    for label in read(report / "measurement-order.json"):
        if not re.fullmatch(r"[\w-]+", label):
            raise ValueError("Invalid run label")
        folder = report / "measurements" / label
        if any(r["source"] == "receive.json" for r in read(folder / "summary.json")):
            rows = read(folder / "receive.json")
            delayed.extend(dict(run=label, **row) for row in receive_observations(rows))
            total += sum(r["n"] for r in rows)
    return dict(samples=total, over=len(delayed), delayed=sorted(delayed, key=lambda r: -r["total_ms"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    results = build(args.report)
    output = args.report / "service-phases.json"
    output.write_text(json.dumps(results, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"{results['over']} delayed background deliveries in {results['samples']} service samples")
    incoming = receive(args.report)
    output = args.report / "receive-phases.json"
    output.write_text(json.dumps(incoming, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"{incoming['over']} delayed local commits in {incoming['samples']} continuous receive samples")


if __name__ == "__main__":
    main()
