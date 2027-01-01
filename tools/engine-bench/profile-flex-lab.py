#!/usr/bin/env python3
"""Profile Flex Lab at the hub and at its active demonstration stations."""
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
PLACE = REPO / 'engine/dev/places/showcase/flex-lab'
STATIONS = ('Hub', 'Gallery', 'Gym', 'Physics', 'Garage')


def sample(binary, place, station, stem, args):
    report = stem.with_suffix('.json')
    report.unlink(missing_ok=True)
    boot = f'''task.delay(1, function()
        local stations = require(game.Shared.FlexLab.Stations)
        for _, station in stations do
            if station.Id == "{station}" then
                local player = game.Players:GetPlayers()[1]
                while not player.Controlled do task.wait() end
                player.Controlled:GetComponent(Movement):StandAt(station.Arrive)
                if station.Id == "Garage" then
                    player:Control(world.FlexLab.Garage.Strider)
                end
                print("FLEX_BENCH_STATION", station.Id)
                return
            end
        end
        error("benchmark station missing")
    end)'''
    env = {k: v for k, v in os.environ.items() if not k.startswith('ASTERUNE_')}
    env.update(ASTERUNE_SETTINGS_PATH='', ASTERUNE_RESOLUTION=args.resolution,
               ASTERUNE_BOOT_LUA=boot, ASTERUNE_PERF_WARMUP_FRAMES=str(args.warmup),
               ASTERUNE_PERF_SECONDS=str(args.seconds), ASTERUNE_PERF_PATH=str(report))
    if args.windowed:
        env['ASTERUNE_PRESENT_MODE'] = 'mailbox'
    else:
        env['ASTERUNE_HEADLESS'] = '1'
    with stem.with_suffix('.log').open('w') as log:
        process = subprocess.Popen([str(binary), str(place), 'Flex Lab'],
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
    log = stem.with_suffix('.log').read_text()
    if data is None:
        raise RuntimeError(f'No complete report: {stem}.log')
    if 'script error' in log.lower() or '[astra error]' in log.lower():
        raise RuntimeError(f'Script error: {stem}.log')
    if f'FLEX_BENCH_STATION\t{station}' not in log and f'FLEX_BENCH_STATION {station}' not in log:
        raise RuntimeError(f'Station warp did not run: {stem}.log')
    if data['parts'] < 420 or data['counters']['particles'] < 3000:
        raise RuntimeError(f'Incomplete demonstration workload: {stem}')
    if data['frames'] < 30 or data['sample_seconds'] < args.seconds:
        raise RuntimeError(f'Incomplete sample: {stem}')
    if args.windowed and not re.search(r'surface presents in \[[^\n]*\bMailbox\b', log):
        raise RuntimeError(f'Uncapped presentation unavailable: {stem}.log')
    print(f'{stem.name}: {data["fps_mean"]:.1f} FPS, p99 {data["frame_interval_ms_p99"]:.2f} ms', flush=True)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path, help='the play_place example, with pack_game_project beside it')
    parser.add_argument('--place', type=Path, default=PLACE, help='a project, or a packed .astg')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--stations', nargs='+', choices=STATIONS, default=STATIONS[:4])
    parser.add_argument('--repeats', type=int, default=3)
    parser.add_argument('--seconds', type=int, default=10)
    parser.add_argument('--warmup', type=int, default=1500)
    parser.add_argument('--timeout', type=int, default=180)
    parser.add_argument('--resolution', default='1920x1080')
    parser.add_argument('--windowed', action='store_true')
    args = parser.parse_args()
    if args.repeats < 1 or args.seconds < 3 or args.warmup < 1 or args.timeout <= args.seconds:
        parser.error('use positive repeats/warmup, at least three seconds, and a longer timeout')
    match = re.fullmatch(r'(\d+)[xX](\d+)', args.resolution)
    if not match or any(not 16 <= int(v) <= 16384 for v in match.groups()):
        parser.error('resolution must be WIDTHxHEIGHT between 16 and 16384')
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
                  quality='Ultra (default; settings file disabled)',
                  warmup_frames=args.warmup, seconds=args.seconds, samples=[])
    for repeat in range(args.repeats):
        for station in args.stations:
            data = sample(binary, place, station, output / f'{station}-{repeat}', args)
            result['samples'].append(dict(station=station, repeat=repeat, report=data))
            (output / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
    result['medians'] = {station: {metric: statistics.median(
        sample['report'][metric] for sample in result['samples'] if sample['station'] == station
    ) for metric in ('fps_mean', 'fps_p1_low', 'frame_interval_ms_p99')}
        for station in args.stations}
    (output / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result['medians'], indent=2))


if __name__ == '__main__':
    main()
