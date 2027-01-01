#!/usr/bin/env python3
"""Warm edit-to-restart timing for a Rust game.

A body-only edit to a new game (`bench_game`), then `asterune build --role
offline`, then the rebuilt game restarting from the last build's snapshot
(`--headless --restore`). Prints each run and the median and p95 of the
whole loop; the first build, which makes it warm, is not measured.

    python3 tools/engine-bench/restart-timing.py [--runs 5]
"""

import argparse
import pathlib
import shutil
import statistics
import subprocess
import tempfile
import time

import bench_game

ROOT = pathlib.Path(__file__).resolve().parents[2]
CLI = ROOT / "target" / "debug" / "asterune"


def run(command):
    subprocess.run(command, check=True, cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    run(["cargo", "build", "-q", "-p", "asterune-cli"])
    work = pathlib.Path(tempfile.mkdtemp(prefix="asterune-restart-timing-"))
    game = bench_game.make(CLI, work)
    path, needle, replacement = bench_game.EDIT
    edited = game / path
    original = edited.read_text()
    executable = bench_game.build(CLI, game, cwd=ROOT)
    snapshot = work / "spin.json"
    run([str(executable), "--headless", "--ticks", "120", "--snapshot", str(snapshot)])
    totals, builds, restarts = [], [], []
    try:
        for index in range(args.runs):
            edited.write_text(original.replace(needle, replacement.format(n=5 + index % 4)))
            started = time.perf_counter()
            executable = bench_game.build(CLI, game, cwd=ROOT)
            built = time.perf_counter()
            run([str(executable), "--headless", "--ticks", "1", "--restore", str(snapshot)])
            done = time.perf_counter()
            builds.append(built - started)
            restarts.append(done - built)
            totals.append(done - started)
            print(f"run {index + 1}: build {builds[-1]:.2f} s, restart {restarts[-1] * 1000:.0f} ms, total {totals[-1]:.2f} s")
    finally:
        shutil.rmtree(work, ignore_errors=True)
    totals.sort()
    p95 = totals[min(len(totals) - 1, round(0.95 * (len(totals) - 1)))]
    print(f"median {statistics.median(totals):.2f} s, p95 {p95:.2f} s "
          f"(build median {statistics.median(builds):.2f} s, restart median {statistics.median(restarts) * 1000:.0f} ms)")


if __name__ == "__main__":
    main()
