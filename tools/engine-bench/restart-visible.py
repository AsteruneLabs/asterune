#!/usr/bin/env python3
"""Edit to visible restored result, for a Rust game.

The loop Studio's Play runs on a code change, timed from the moment the edit
is saved: a body-only edit, `asterune build --role offline`, the new
executable staged as a copy, the running game asked for a snapshot (it writes
it and leaves), and the staged copy started from it. The clock stops when the
restarted game has drawn its first frames (its performance report, written
two frames after the first, appears): so the times are slightly high, never
low. The game renders offscreen (ASTERUNE_HEADLESS=1), so no window is
needed; a GPU is.

    python3 tools/engine-bench/restart-visible.py [--runs 5] [--output results.json]

The game is a new one (`bench_game`); its first build is not part of the
measurement.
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


def stage(executable, work, generation):
    staged = work / f"game-{generation}"
    shutil.copy2(executable, staged)
    return staged


def launch(executable, place, snapshot, report, restore, log):
    env = {key: value for key, value in os.environ.items() if not key.startswith("ASTERUNE_")}
    env.update(ASTERUNE_HEADLESS="1", ASTERUNE_RESOLUTION="1280x720", ASTERUNE_SETTINGS_PATH="",
               ASTERUNE_PERF_PATH=str(report), ASTERUNE_PERF_SECONDS="0.001",
               ASTERUNE_PERF_WARMUP_FRAMES="1")
    command = [str(executable), "--game", str(place), "--snapshot-request", str(snapshot)]
    if restore:
        command += ["--restore", str(restore)]
    return subprocess.Popen(command, cwd=ROOT, env=env, stdout=log, stderr=log)


def wait_for(path, process, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists():
            return time.perf_counter()
        if process.poll() is not None:
            raise SystemExit(f"the game left before {path.name} appeared (exit {process.returncode})")
        time.sleep(0.002)
    raise SystemExit(f"no {path.name} within {timeout} s")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--output")
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "-q", "-p", "asterune-cli"], check=True, cwd=ROOT)
    work = pathlib.Path(tempfile.mkdtemp(prefix="asterune-restart-"))
    game_root = bench_game.make(CLI, work)
    edited_path, needle, replacement = bench_game.EDIT
    edited = game_root / edited_path
    original = edited.read_text()
    place = game_root / ".asterune" / "run" / "place.astx"
    subprocess.run([str(CLI), "run", str(game_root), "--", "--headless", "--ticks", "1"], check=True, cwd=ROOT,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    runs = []
    log = (work / "game.log").open("w")
    try:
        executable = bench_game.build(CLI, game_root, cwd=ROOT)
        snapshot = work / "snapshot.bin"
        report = work / "report-0.json"
        game = launch(stage(executable, work, 0), place, snapshot, report, None, log)
        wait_for(report, game, 120)
        time.sleep(1.0)
        for index in range(args.runs):
            started = time.perf_counter()
            edited.write_text(original.replace(needle, replacement.format(n=5 + index % 4)))
            executable = bench_game.build(CLI, game_root, cwd=ROOT)
            built = time.perf_counter()
            staged = stage(executable, work, index + 1)
            snapshot.unlink(missing_ok=True)
            snapshot.with_suffix(".request").write_text("")
            game.wait(timeout=60)
            captured = time.perf_counter()
            report = work / f"report-{index + 1}.json"
            game = launch(staged, place, snapshot, report, snapshot, log)
            visible = wait_for(report, game, 120)
            first_frame = json.loads(report.read_text()).get("first_frame_seconds")
            run = {
                "total_s": round(visible - started, 3),
                "rebuild_s": round(built - started, 3),
                "snapshot_s": round(captured - built, 3),
                "restart_to_frame_s": round(visible - captured, 3),
                "engine_first_frame_s": round(first_frame, 3) if first_frame is not None else None,
            }
            runs.append(run)
            print(f"run {index + 1}: {run}")
            time.sleep(0.5)
        game.terminate()
        game.wait(timeout=30)
    finally:
        log.close()
        shutil.rmtree(work, ignore_errors=True)
    totals = sorted(run["total_s"] for run in runs)
    p95 = totals[min(len(totals) - 1, round(0.95 * (len(totals) - 1)))]
    results = {
        "os": platform.system(),
        "machine": platform.machine(),
        "cpus": os.cpu_count(),
        "runs": runs,
        "total_median_s": round(statistics.median(totals), 3),
        "total_p95_s": p95,
        "rebuild_median_s": round(statistics.median(run["rebuild_s"] for run in runs), 3),
        "restart_to_frame_median_s": round(statistics.median(run["restart_to_frame_s"] for run in runs), 3),
    }
    print(json.dumps(results, indent=2))
    if args.output:
        pathlib.Path(args.output).write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
