#!/usr/bin/env python3
"""Profile the Omni Lab (every engine system at once) from each hall's
viewpoint. The client holds the camera at `world:GetAttribute("OmniView")`
(see engine/dev/places/showcase/omni-lab/Client/Omni.script.astra)."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import time

REPO = Path(__file__).resolve().parents[2]
PLACE = REPO / 'engine/dev/places/showcase/omni-lab'
VIEWS = ('Overview', 'Hub', 'Materials', 'Lights', 'Physics', 'Characters', 'VFX', 'Sound', 'Terrain', 'Scripting')


def sample(binary, place, view, stem, args):
    report = stem.with_suffix('.json')
    report.unlink(missing_ok=True)
    boot = f'''world:SetAttribute("OmniView", "{view}")
    task.delay(1, function() print("OMNI_BENCH_VIEW", "{view}") end)'''
    env = {k: v for k, v in os.environ.items() if not k.startswith('ASTERUNE_')}
    env.update(ASTERUNE_SETTINGS_PATH='', ASTERUNE_RESOLUTION=args.resolution,
               ASTERUNE_BOOT_LUA=boot, ASTERUNE_PERF_WARMUP_FRAMES=str(args.warmup),
               ASTERUNE_PERF_SECONDS=str(args.seconds), ASTERUNE_PERF_PATH=str(report))
    if args.windowed:
        env['ASTERUNE_PRESENT_MODE'] = 'mailbox'
    else:
        env['ASTERUNE_HEADLESS'] = '1'
    env.update(dict(item.split('=', 1) for item in args.env))
    with stem.with_suffix('.log').open('w') as log:
        process = subprocess.Popen([str(binary), str(place), 'Omni Lab'],
                                   cwd=REPO / 'engine', env=env, stdout=log, stderr=log)
        data = None
        try:
            deadline = time.monotonic() + args.timeout
            while time.monotonic() < deadline:
                if report.exists():
                    try:
                        data = json.loads(report.read_text())
                        break
                    except json.JSONDecodeError:
                        pass
                if process.poll() is not None:
                    break
                time.sleep(0.2)
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
    log = stem.with_suffix('.log').read_text(errors='replace')
    if data is None:
        raise RuntimeError(f'No complete report: {stem}.log')
    if 'script error' in log.lower():
        print(f'warning: script errors in {stem}.log')
    if 'OMNI_BENCH_VIEW' not in log:
        raise RuntimeError(f'View boot did not run: {stem}.log')
    print(f'{stem.name}: {data["fps_mean"]:.1f} FPS, 1% low {data["fps_p1_low"]:.1f}, '
          f'p99 {data["frame_interval_ms_p99"]:.2f} ms, parts {data.get("parts")}', flush=True)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path, help='the play_place example, with pack_game_project beside it')
    parser.add_argument('--place', type=Path, default=PLACE, help='a project, or a packed .astg')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--views', nargs='+', choices=VIEWS, default=VIEWS)
    parser.add_argument('--repeats', type=int, default=1)
    parser.add_argument('--seconds', type=int, default=6)
    parser.add_argument('--warmup', type=int, default=600)
    parser.add_argument('--timeout', type=int, default=180)
    parser.add_argument('--resolution', default='1920x1080')
    parser.add_argument('--windowed', action='store_true')
    parser.add_argument('--env', nargs='*', default=[], help='extra KEY=VALUE for the engine')
    args = parser.parse_args()
    match = re.fullmatch(r'(\d+)[xX](\d+)', args.resolution)
    if not match:
        parser.error('resolution must be WIDTHxHEIGHT')
    binary, source = args.binary.resolve(strict=True), args.place.resolve(strict=True)
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    place = output / 'fixture.astg'
    if source.is_dir():
        subprocess.run([str(binary.with_name('pack_game_project')), str(source), str(place), '--force'], check=True)
    else:
        place.write_bytes(source.read_bytes())
    digest = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()
    result = dict(binary_sha256=digest(binary), place_sha256=digest(place),
                  resolution=args.resolution, headless=not args.windowed,
                  quality='default (settings file disabled)',
                  warmup_frames=args.warmup, seconds=args.seconds, samples=[])
    for repeat in range(args.repeats):
        for view in args.views:
            data = sample(binary, place, view, output / f'{view}-{repeat}', args)
            result['samples'].append(dict(view=view, repeat=repeat, report=data))
            (output / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
    result['medians'] = {view: {metric: statistics.median(
        sample['report'][metric] for sample in result['samples'] if sample['view'] == view
    ) for metric in ('fps_mean', 'fps_p1_low', 'frame_interval_ms_p99')}
        for view in args.views}
    (output / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result['medians'], indent=2))


if __name__ == '__main__':
    main()
