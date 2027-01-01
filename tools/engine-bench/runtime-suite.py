#!/usr/bin/env python3
"""Alternate fixed-step CPU/heap runs of frozen runtime_bench binaries."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import subprocess

REPO = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('before', type=Path)
    parser.add_argument('after', type=Path)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--repeats', type=int, default=3)
    parser.add_argument('--frames', type=int, default=480)
    parser.add_argument('--warmup', type=int, default=240)
    parser.add_argument('--scenes', nargs='+', default=['mixed-metropolis', 'mixed-foundry', 'moving-parts', 'physics-yard', 'avatar-crowd', 'gui-wall'])
    args = parser.parse_args()
    if min(args.frames, args.warmup, args.repeats) <= 0:
        parser.error('frames, warmup and repeats must be positive')
    args.output.mkdir(parents=True, exist_ok=True)
    binaries = dict(before=args.before.resolve(strict=True), after=args.after.resolve(strict=True))
    scenes = {name: REPO / f'engine/dev/places/performance/{name}.astra' for name in args.scenes}
    sha = lambda path: hashlib.sha256(path.read_bytes()).hexdigest()
    results = dict(host=platform.platform(), binary_sha256={k: sha(p) for k,p in binaries.items()},
                   scene_sha256={k: sha(p) for k,p in scenes.items()}, frames=args.frames, warmup=args.warmup,
                   repeats=args.repeats, samples=[])
    for name, path in scenes.items():
        for repeat in range(args.repeats):
            for version in (['before', 'after'] if repeat % 2 == 0 else ['after', 'before']):
                sample = subprocess.run([str(binaries[version]), str(path), str(args.frames), str(args.warmup)],
                                        cwd=REPO, text=True, capture_output=True, timeout=180, check=True)
                stem = args.output / f'{name}-{repeat}-{version}'
                stem.with_suffix('.log').write_text(sample.stdout + sample.stderr)
                data = json.loads(sample.stdout[sample.stdout.index('{'):])
                stem.with_suffix('.json').write_text(json.dumps(data, indent=2) + '\n')
                results['samples'].append(dict(scene=name, repeat=repeat, version=version, report=data))
                (args.output / 'results.json').write_text(json.dumps(results, indent=2) + '\n')
                print(f'{stem.name}: {data["mean_ms"]:.3f} ms; {data["allocations_per_frame"]:.0f} allocations/frame; '
                      f'{data["live_heap_bytes"] / 1048576:.1f} MiB live Rust heap', flush=True)
    for name in scenes:
        samples = [s['report'] for s in results['samples'] if s['scene'] == name]
        if len({(d['parts'], d['instances']) for d in samples}) != 1:
            raise RuntimeError(f'{name}: unequal populations')


if __name__ == '__main__':
    main()
