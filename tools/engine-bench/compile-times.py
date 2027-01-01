#!/usr/bin/env python3
"""Cold and warm compile times of a Rust game.

For a new game (`bench_game`), per profile (dev, shipping): a cold build of
a role in an empty target directory (the engine compiles once for that
configuration), then warm rebuilds after a body-only edit to the game. Prints each and
writes JSON with --output.

    python3 tools/engine-bench/compile-times.py [--profiles dev,shipping] [--role offline] [--runs 3]
"""

import argparse
import json
import os
import pathlib
import platform
import shutil
import statistics
import subprocess
import tempfile
import time

import bench_game

ROOT = pathlib.Path(__file__).resolve().parents[2]
CLI = ROOT / "target" / "debug" / "asterune"


def build(game, role, profile, target_dir):
    env = dict(os.environ, ASTERUNE_TARGET_DIR=str(target_dir))
    extra = ["--shipping"] if profile == "shipping" else []
    started = time.perf_counter()
    bench_game.build(CLI, game, role, extra, env=env, cwd=ROOT)
    return time.perf_counter() - started


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--profiles", default="dev,shipping")
    parser.add_argument("--role", default="offline")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--output")
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "-q", "-p", "asterune-cli"], check=True, cwd=ROOT)
    work = pathlib.Path(tempfile.mkdtemp(prefix="asterune-compile-game-"))
    game = bench_game.make(CLI, work)
    path, needle, replacement = bench_game.EDIT
    edited = game / path
    original = edited.read_text()
    results = {
        "os": platform.system(),
        "machine": platform.machine(),
        "cpus": os.cpu_count(),
        "role": args.role,
        "profiles": {},
    }
    try:
        for profile in args.profiles.split(","):
            target = pathlib.Path(tempfile.mkdtemp(prefix=f"asterune-compile-{profile}-"))
            cold = build(game, args.role, profile, target)
            print(f"{profile}: cold {cold:.1f} s")
            warm = []
            for index in range(args.runs):
                edited.write_text(original.replace(needle, replacement.format(n=5 + index % 4)))
                warm.append(build(game, args.role, profile, target))
                print(f"{profile}: warm {warm[-1]:.2f} s")
            results["profiles"][profile] = {
                "cold_s": round(cold, 1),
                "warm_s": [round(value, 2) for value in warm],
                "warm_median_s": round(statistics.median(warm), 2),
            }
            edited.write_text(original)
            shutil.rmtree(target, ignore_errors=True)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(json.dumps(results, indent=2))
    if args.output:
        pathlib.Path(args.output).write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
