#!/usr/bin/env python3
"""Profile real client stress places, optionally comparing two release sandboxes."""
import argparse
from collections import deque
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess
import time

REPO = Path(__file__).resolve().parents[2]
CORE = REPO / "engine"
PLACES = CORE / "dev/places/performance"
MINIMUM_PARTS = {"static-city": 6401, "read-city": 1601, "moving-parts": 577,
                 "physics-yard": 513, "light-storm": 1025, "particle-storm": 97,
                 "water-glass": 577, "avatar-crowd": 449,
                 "mixed-metropolis": 2953, "mixed-foundry": 2145}
ENTITY_SCENES = {"entities-cubes": ("dev/places/entities/cubes.astra", 1_000_000),
                 "foliage-forest": ("dev/places/foliage/forest.astx", 900_000),
                 "entities-barrage": ("dev/places/entities/barrage.astra", 150_000),
                 "entities-boids": ("dev/places/entities/boids.astra", 100_000),
                 "entities-crowd": ("dev/places/entities/crowd.astra", 20_000)}
ENTITY_PLACES = {(CORE / path).resolve(): (name, wanted) for name, (path, wanted) in ENTITY_SCENES.items()}


def process_snapshot(pid):
    """Linux process totals (all threads), without spawning a monitoring process."""
    try:
        stat = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
        status = dict(line.split(':', 1) for line in Path(f'/proc/{pid}/status').read_text().splitlines() if ':' in line)
        return (time.monotonic(), (int(stat[11]) + int(stat[12])) / os.sysconf('SC_CLK_TCK'),
                int(status['VmRSS'].split()[0]) / 1024)
    except (OSError, KeyError, ValueError):
        return None


def sample(binary, output, scene, args):
    report = output.with_suffix(".json")
    report.unlink(missing_ok=True)
    warmup = max(args.warmup, 5000) if scene.stem == 'particle-storm' or scene.stem.startswith('mixed-') else args.warmup
    env = {k: v for k, v in os.environ.items() if not k.startswith("ASTERUNE_")}
    env.update(ASTERUNE_SETTINGS_PATH="", ASTERUNE_ENGINE_SCRIPT=str(scene),
               ASTERUNE_CAPTURE_DISABLE_FORCEFIELD="1",
               ASTERUNE_RESOLUTION=args.resolution, ASTERUNE_BENCH_CAMERA=args.camera,
               ASTERUNE_PERF_WARMUP_FRAMES=str(warmup),
               ASTERUNE_PERF_SECONDS=str(args.seconds), ASTERUNE_PERF_PATH=str(report))
    if args.windowed:
        env['ASTERUNE_PRESENT_MODE'] = args.present_mode
    else:
        env['ASTERUNE_HEADLESS'] = '1'
    with output.with_suffix(".log").open("w") as log:
        process = subprocess.Popen([str(binary), scene.stem], cwd=CORE, env=env,
                                   stdout=log, stderr=log)
        resources = deque()
        try:
            deadline = time.monotonic() + args.timeout
            data = None
            while time.monotonic() < deadline:
                snapshot = process_snapshot(process.pid)
                if snapshot:
                    resources.append(snapshot)
                    while resources and snapshot[0] - resources[0][0] > args.seconds + 0.1:
                        resources.popleft()
                if report.exists():
                    try:
                        data = json.loads(report.read_text())
                        break
                    except json.JSONDecodeError:
                        pass
                if process.poll() is not None:
                    break
                time.sleep(0.1)
            if data is None:
                raise RuntimeError(f"No complete report: {output}.log")
        finally:
            if process.poll() is None:
                process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
    data['benchmark_warmup_frames'] = warmup
    if len(resources) >= 2:
        start, end = resources[0], resources[-1]
        duration = end[0] - start[0]
        data['process_resources'] = dict(
            method='Linux /proc, 100 ms polling over the trailing sample window; RSS includes shared and driver mappings',
            window_seconds=duration,
            cpu_cores_mean=(end[1] - start[1]) / duration,
            cpu_ms_per_frame=(end[1] - start[1]) / duration / data['fps_mean'] * 1000,
            rss_mib_median=statistics.median(row[2] for row in resources),
            rss_mib_peak=max(row[2] for row in resources))
    log_text = output.with_suffix(".log").read_text()
    requested_mode = args.present_mode.capitalize()
    if args.windowed and not re.search(r'surface presents in \[[^\n]*\b' + requested_mode + r'\b', log_text):
        raise RuntimeError(f"Uncapped presentation unavailable; windowed comparison would be capped: {output}")
    if 'script error' in log_text.lower() or '[astra Error]' in log_text:
        raise RuntimeError(f"Script error: {output}.log")
    if data['parts'] < MINIMUM_PARTS.get(scene.stem, 1):
        raise RuntimeError(f"Incomplete scene population: {output}")
    if scene.stem in ('gui-wall', 'rounded-clips') and data['counters']['gui_elements'] < 1200:
        raise RuntimeError(f"Missing stress HUD: {output}")
    if scene.stem == 'particle-storm' and data['counters']['particles'] < 22000:
        raise RuntimeError(f"Particle workload below equilibrium; increase --warmup: {output}")
    if scene.stem.startswith('mixed-'):
        emitters, labels, lights = (64, 512, 64) if scene.stem == 'mixed-metropolis' else (128, 768, 96)
        if ('MIXED_READY' not in log_text or data['counters']['particles'] < emitters * 230
                or data['counters']['gui_elements'] < labels or data['counters']['local_lights'] < lights):
            raise RuntimeError(f"Incomplete mixed workload: {output}")
    if scene.resolve() in ENTITY_PLACES:
        wanted = ENTITY_PLACES[scene.resolve()][1]
        ready = scene.suffix == '.astx' or 'ENTITIES_READY' in log_text
        if not ready or data['counters'].get('entities', 0) < wanted * 0.95:
            raise RuntimeError(f"Entity population below {wanted}: {output}")
    if data['frames'] < 30 or data['sample_seconds'] < args.seconds:
        raise RuntimeError(f"Insufficient sample: {output}")
    print(f"{output.name}: {data['fps_mean']:.1f} FPS, "
          f"p99 {data['frame_interval_ms_p99']:.2f} ms, "
          f"1% low {data['fps_p1_low']:.1f} FPS", flush=True)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path, nargs="?")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--scenes", nargs="+", help="Place stems; default all stress places")
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--seconds", type=float, default=10)
    parser.add_argument("--warmup", type=int, default=2000)
    parser.add_argument("--timeout", type=float, default=180)
    parser.add_argument("--resolution", default="1280x720")
    parser.add_argument("--camera", default="overview")
    parser.add_argument("--windowed", action="store_true",
                        help="Show a real window instead of an offscreen target")
    parser.add_argument("--present-mode", choices=("mailbox", "immediate"), default="mailbox",
                        help="Uncapped surface mode for --windowed (default: mailbox)")
    args = parser.parse_args()
    if not math.isfinite(args.seconds) or args.seconds <= 0 or args.repeats < 1 or args.warmup < 1:
        parser.error("seconds, repeats and warmup must be positive")
    if not math.isfinite(args.timeout) or args.timeout <= args.seconds:
        parser.error("timeout must exceed sample duration")
    resolution = re.fullmatch(r"([0-9]+)[xX]([0-9]+)", args.resolution)
    if not resolution or any(not 16 <= int(v) <= 16384 for v in resolution.groups()):
        parser.error("resolution must be WIDTHxHEIGHT, each between 16 and 16384")
    camera = args.camera.split(":")
    if camera[0] not in ("overview", "orbit", "ground") or len(camera) > 2:
        parser.error("camera must be overview, orbit[:seconds], or ground[:seconds]")
    if len(camera) == 2:
        try:
            period = float(camera[1])
        except ValueError:
            parser.error("camera period must be a finite number >= 0.5")
        if camera[0] == "overview" or not math.isfinite(period) or period < 0.5:
            parser.error("only orbit/ground accept a finite period >= 0.5")
    binaries = {"before": args.before.resolve(strict=True)}
    if args.after:
        binaries["after"] = args.after.resolve(strict=True)
    catalog = {path.stem: path for path in PLACES.glob("*.astra")}
    catalog.update({"aurora-terraces": CORE / "dev/places/demos/aurora-terraces.astra",
                    "scenic-demo": CORE / "dev/places/demos/scenic-demo.astra",
                    "fps-mega-stress": REPO / "tests/places/fps-mega-stress.astra"})
    catalog.update({name: CORE / path for name, (path, _) in ENTITY_SCENES.items()})
    if args.scenes and any(name not in catalog for name in args.scenes):
        parser.error("unknown scene; choose from " + ', '.join(sorted(catalog)))
    scenes = [catalog[name] for name in args.scenes] if args.scenes else sorted(PLACES.glob("*.astra"))
    if not scenes or any(not scene.is_file() for scene in scenes):
        parser.error("no scenes found or unknown scene requested")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    results = {"host": platform.platform(), "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
               "settings": vars(args).copy(), "quality": "Ultra (default)", "headless": not args.windowed,
               "spawn_protection": "temporary local-avatar force field disabled in both builds",
               "binary_sha256": {k: hashlib.sha256(v.read_bytes()).hexdigest() for k, v in binaries.items()},
               "scene_sha256": {s.stem: hashlib.sha256(s.read_bytes()).hexdigest() for s in scenes}, "samples": []}
    for scene in scenes:
        for repeat in range(args.repeats):
            order = list(binaries) if repeat % 2 == 0 else list(reversed(binaries))
            for version in order:
                data = sample(binaries[version], output / f"{scene.stem}-{repeat}-{version}", scene, args)
                results["samples"].append(dict(scene=scene.stem, repeat=repeat, version=version, report=data))
                (output / "results.json").write_text(json.dumps(results, indent=2, default=str) + "\n")
    rows = ["| Scene | Build | FPS | 1% low FPS | p95 ms | p99 ms | stddev ms |", "| --- | --- | ---: | ---: | ---: | ---: | ---: |"]
    for scene in scenes:
        for version in binaries:
            samples = [s['report'] for s in results['samples'] if s['scene'] == scene.stem and s['version'] == version]
            values = [statistics.median(s[key] for s in samples) for key in
                      ('fps_mean', 'fps_p1_low', 'frame_interval_ms_p95', 'frame_interval_ms_p99', 'frame_interval_ms_stddev')]
            rows.append(f"| {scene.stem} | {version} | " + ' | '.join(f'{v:.2f}' for v in values) + ' |')
    entity_scenes = [scene for scene in scenes if scene.resolve() in ENTITY_PLACES]
    if entity_scenes:
        rows += ["", "| Scene | Build | entities | entity systems ms p50 | p99 | upload ms p99 | MB uploaded/frame | chunks uploaded | RSS MiB |",
                 "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"]
        def stage(report, name, key):
            return next((s[key] for s in report['stages'] if s['name'].strip() == name), 0.0)
        for scene in entity_scenes:
            for version in binaries:
                samples = [s['report'] for s in results['samples'] if s['scene'] == scene.stem and s['version'] == version]
                med = lambda f: statistics.median(f(s) for s in samples)
                rows.append(f"| {ENTITY_PLACES[scene.resolve()][0]} | {version} | {med(lambda s: s['counters']['entities']):.0f} | "
                            f"{med(lambda s: stage(s, 'script.entities', 'p50_ms')):.3f} | "
                            f"{med(lambda s: stage(s, 'script.entities', 'p99_ms')):.3f} | "
                            f"{med(lambda s: stage(s, 'entities', 'p99_ms')):.3f} | "
                            f"{med(lambda s: s['counters']['entity_bytes_uploaded']) / 1e6:.2f} | "
                            f"{med(lambda s: s['counters']['entity_chunks_uploaded']):.0f} | "
                            f"{med(lambda s: s.get('process_resources', {}).get('rss_mib_median', 0)):.0f} |")
    (output / "summary.md").write_text('\n'.join(rows) + '\n')


if __name__ == "__main__":
    main()
