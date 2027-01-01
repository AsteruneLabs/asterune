#!/usr/bin/env python3
"""Compares huge_bench runs (files written with HUGE_OUT=<file>).

    huge_cmp.py before.txt after.txt [more.txt ...]

One row per measurement: the single value (ms, mb) or the mean and p95 of a
sampled one, each run side by side, and the change from the first run to the
last. Rows whose last value moved by under 5% are dimmed with '·'.
"""

import sys


def parse(path):
    rows = {}
    for line in open(path):
        if not line.startswith("LARGE_PLACE "):
            continue
        words = line[len("LARGE_PLACE "):].split()
        values = {}
        while words and "=" in words[-1]:
            key, value = words.pop().split("=", 1)
            try:
                values[key] = float(value)
            except ValueError:
                pass
        rows[" ".join(words)] = values
    return rows


def headline(values):
    if "mean" in values:
        return values["mean"], values.get("p95")
    for key in ("ms", "mb"):
        if key in values:
            return values[key], None
    return None, None


def main():
    runs = [parse(path) for path in sys.argv[1:]]
    names = []
    for run in runs:
        for name in run:
            if name not in names:
                names.append(name)
    width = max(len(name) for name in names)
    for name in names:
        cells = []
        firsts = []
        for run in runs:
            value, p95 = headline(run.get(name, {}))
            firsts.append(value)
            if value is None:
                cells.append(f"{'-':>16}")
            elif p95 is None:
                cells.append(f"{value:>16.1f}")
            else:
                cells.append(f"{value:>8.1f}/{p95:<7.1f}")
        change = ""
        mark = " "
        if firsts[0] and firsts[-1] is not None and len(runs) > 1:
            ratio = firsts[-1] / firsts[0]
            change = f"{(ratio - 1) * 100:+6.0f}%"
            mark = "·" if abs(ratio - 1) < 0.05 else ("+" if ratio < 1 else "!")
        print(f"{mark} {name:<{width}} {' '.join(cells)} {change}")


if __name__ == "__main__":
    main()
