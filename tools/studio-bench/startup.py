#!/usr/bin/env python3
"""How long Studio takes to start, step by step (Linux and macOS).

Studio runs as a person starts it, with settings and caches of its own: on
Linux in a KWin session that no screen shows, on macOS in a window that has to
stay in view (a covered one draws nothing). Each step comes from
`ASTERUNE_STARTUP_TRACE`; times are milliseconds from starting the program.

    python3 tools/studio-bench/startup.py <studio> --project <folder>
    python3 tools/studio-bench/startup.py <studio>              # the home page
    ... --project <folder> --from-home      chosen on the home page
    ... --cold     nothing cached: the first start after an install (Linux:
                   macOS keeps the compiled shaders where only it can drop them)
    ... --update   Studio's own caches gone, the driver's kept: a new build
    ... --runs 7 --no-splash --output results.json

A project is opened in place: give a copy.
"""

import argparse
import json
import os
import pathlib
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time

CHOSEN_AFTER = 1500
MACOS = sys.platform == "darwin"
LAST = {"home": "first frame", "project": "first scene frame"}


class Desktop:
    """A compositor drawing to nowhere."""

    def __init__(self, folder, size):
        self.socket = f"startup-bench-{os.getpid()}"
        width, height = size.split("x")
        env = {key: value for key, value in os.environ.items() if key not in ("WAYLAND_DISPLAY", "DISPLAY")}
        self.process = subprocess.Popen(
            ["kwin_wayland", "--virtual", "--width", width, "--height", height,
             "--socket", self.socket, "--no-lockscreen"],
            env=env, stdout=(folder / "kwin.log").open("w"), stderr=subprocess.STDOUT)
        path = pathlib.Path(os.environ["XDG_RUNTIME_DIR"]) / self.socket
        deadline = time.monotonic() + 20
        while not path.exists():
            if time.monotonic() > deadline or self.process.poll() is not None:
                raise SystemExit(f"kwin_wayland did not start; see {folder / 'kwin.log'}")
            time.sleep(0.05)
        time.sleep(1)

    def close(self):
        self.process.terminate()
        self.process.wait()


def forget(path):
    """Drops the file cache's pages of everything under `path`."""
    files = [path] if path.is_file() else [found for found in path.rglob("*") if found.is_file()]
    for file in files:
        with file.open("rb") as handle:
            os.posix_fadvise(handle.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)


def config_folder(state):
    return state / ("home/Library/Application Support/Asterune" if MACOS else "config/asterune")


def cache_folder(state):
    return state / ("home/Library/Caches" if MACOS else "cache")


def environment(state, desktop, args):
    env = {key: value for key, value in os.environ.items()
           if not key.startswith("ASTERUNE_") and key != "DISPLAY"}
    for name in ("CONFIG", "CACHE", "STATE", "DATA"):
        env[f"XDG_{name}_HOME"] = str(state / name.lower())
    if MACOS:
        env["HOME"] = str(state / "home")
    else:
        env.update(WAYLAND_DISPLAY=desktop.socket, MESA_SHADER_CACHE_DIR=str(state / "driver"))
    env.update(
        ASTERUNE_UPDATES="off",
        ASTERUNE_LOG_DIR=str(state / "logs"),
    )
    if args.no_splash:
        env["ASTERUNE_NO_SPLASH"] = "1"
    return env


def seed(state, args):
    folder = config_folder(state)
    folder.mkdir(parents=True, exist_ok=True)
    preferences = {"setup.version": 1000, "telemetry.level": 0, "mcp.enabled": True}
    if args.settings:
        preferences.update(json.loads(args.settings.read_text()))
    (folder / "studio.json").write_text(json.dumps(preferences))
    if args.player_settings:
        shutil.copy(args.player_settings, folder / "settings.json")


def steps_of(trace):
    if not trace.exists():
        return []
    lines = trace.read_text().splitlines()
    return [json.loads(line) for line in lines if line.endswith("}")]


def run(state, desktop, args, wanted, settle, from_home=False):
    trace = state / "trace.jsonl"
    trace.unlink(missing_ok=True)
    env = environment(state, desktop, args)
    env["ASTERUNE_STARTUP_TRACE"] = str(trace)
    if from_home:
        env["ASTERUNE_HOME_OPENS_AFTER"] = str(CHOSEN_AFTER)
    direct = args.project and not from_home
    command = [str(args.studio)] + (["open", str(args.project)] if direct else [])
    started = time.time()
    process = subprocess.Popen(command, env=env, stdout=(state / "studio.log").open("a"),
                               stderr=subprocess.STDOUT)
    deadline = time.monotonic() + args.timeout
    try:
        while True:
            own = [step for step in steps_of(trace) if step["pid"] == process.pid]
            if any(step["step"] == wanted for step in own):
                break
            if process.poll() is not None or time.monotonic() > deadline:
                raise SystemExit(f"Studio did not reach {wanted!r}; see {state / 'studio.log'}")
            time.sleep(0.01)
        time.sleep(settle)
    finally:
        process.send_signal(signal.SIGTERM)
        try:
            process.wait(20)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
    times = {}
    steps = steps_of(trace)
    if from_home:
        chosen = next(step["at"] for step in steps if step["step"] == "project chosen")
        steps, started = [step for step in steps if step["at"] >= chosen], chosen
    for step in steps:
        name = step["step"] if step["pid"] == process.pid else f"splash: {step['step']}"
        times.setdefault(name, (step["at"] - started) * 1000)
    return times


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("studio", type=pathlib.Path)
    parser.add_argument("--project", type=pathlib.Path)
    parser.add_argument("--from-home", action="store_true", help="time the project from being chosen on Home")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--cold", action="store_true")
    parser.add_argument("--update", action="store_true")
    parser.add_argument("--no-splash", action="store_true")
    parser.add_argument("--size", default="1920x1080")
    parser.add_argument("--settings", type=pathlib.Path, help="Studio settings (studio.json) to start from")
    parser.add_argument("--player-settings", type=pathlib.Path, help="graphics settings (settings.json) to use")
    parser.add_argument("--warm-up", type=float, default=4.0, help="seconds the first, unmeasured run stays open")
    parser.add_argument("--settle", type=float, default=0.3, help="seconds each measured run stays open after")
    parser.add_argument("--timeout", type=float, default=30, help="seconds a start may take (a project made for an "
                        "older SDK never opens: Home asks about it)")
    parser.add_argument("--state", type=pathlib.Path, help="keep settings, caches and logs here")
    parser.add_argument("--output", type=pathlib.Path)
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, lambda *_: exit(1))
    if args.from_home and not args.project:
        parser.error("--from-home needs a --project")
    if MACOS and args.cold:
        parser.error("--cold needs Linux; --update clears what Studio itself caches")
    args.studio = args.studio.resolve()
    if args.project:
        args.project = args.project.resolve()
    state = args.state or pathlib.Path(tempfile.mkdtemp(prefix="studio-startup-"))
    state.mkdir(parents=True, exist_ok=True)
    seed(state, args)
    wanted = LAST["project" if args.project else "home"]
    desktop = None if MACOS else Desktop(state, args.size)
    results = []
    try:
        fresh = args.cold or args.update
        if not args.cold or args.from_home:
            run(state, desktop, args, wanted, args.warm_up)
        for _ in range(args.runs):
            if fresh:
                shutil.rmtree(cache_folder(state), ignore_errors=True)
                shutil.rmtree(config_folder(state) / "pipeline-cache", ignore_errors=True)
            if args.cold:
                shutil.rmtree(state / "driver", ignore_errors=True)
                forget(args.studio)
                if args.project:
                    forget(args.project)
            results.append(run(state, desktop, args, wanted, args.settle, args.from_home))
    finally:
        if desktop:
            desktop.close()
    names = sorted({name for result in results for name in result},
                   key=lambda name: statistics.median(r[name] for r in results if name in r))
    previous = 0
    print(f"{'step':34}{'median':>9}{'min':>9}{'max':>9}{'since':>9}")
    for name in names:
        values = [result[name] for result in results if name in result]
        median = statistics.median(values)
        if name.startswith("splash: "):
            since = ""
        else:
            since, previous = f"{median - previous:9.0f}", median
        print(f"{name:34}{median:9.0f}{min(values):9.0f}{max(values):9.0f}{since}")
    if args.output:
        args.output.write_text(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
