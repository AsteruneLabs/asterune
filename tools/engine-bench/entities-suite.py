#!/usr/bin/env python3
"""The entity world's benchmark suite: one command, every level.

    python3 tools/engine-bench/entities-suite.py --output <dir>

builds release binaries, runs levels 1 to 6, checks the rules and writes
<dir>/report.json and <dir>/report.md, with the raw JSON beside them.

    python3 tools/engine-bench/entities-suite.py --instructions --check

counts instructions of the deterministic level-1 workloads under callgrind and
compares them with tools/engine-bench/entities/instructions.json (within 3%). That is the
CI gate: counts, not times. --write-baseline rewrites the file. Counts come
from the `dist` profile (Cargo's release settings): the workspace's `release`
profile is tuned for build speed, and its code generation moves with it.

Method: release builds with the workspace's flags, nothing else running, at least 5 repeats in alternating library order,
medians and p99s, raw samples kept, variation reported. Unmet rules are
reported as unmet.
"""
import argparse
import datetime
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import sys

REPO = Path(__file__).resolve().parents[2]
BENCH = REPO / 'tools/engine-bench/entities'
TARGET = Path(os.environ.get('CARGO_TARGET_DIR') or REPO / 'target')
OURS = TARGET / 'release/examples/entities_bench'
COUNTED_BENCH = TARGET / 'dist/examples/entities_bench'
COMPARE_TARGET = TARGET / 'compare'
COMPARE = COMPARE_TARGET / 'release/entities-compare'
LIBRARIES = ['asterune', 'hecs', 'bevy', 'flecs']

ITERATION = ['simple_iter', 'fragmented_iter', 'heavy_compute', 'schedule', 'serialize', 'changed_scan', 'motion']
STRUCTURAL = ['simple_insert', 'add_remove', 'spawn_batch', 'despawn_batch', 'command_apply']
OURS_ONLY = ['cell_move']
ITERATION_RULE = 1.10
STRUCTURAL_RULE = 1.25
BANDWIDTH_RULE = 0.70
EFFICIENCY_RULE = 0.70
ABSOLUTE = {
    'spawn_batch': ('spawn 100k', 2.0e6),
    'motion': ('1M Transform+Velocity integrate on 8 threads', 1.0e6),
}
COUNTED = ['simple_insert', 'simple_iter', 'fragmented_iter', 'add_remove', 'serialize', 'spawn_batch',
           'despawn_batch', 'cell_move', 'changed_scan', 'command_apply']
COUNT_RUNS = 5
COUNT_TOLERANCE = 0.03
INSTRUCTIONS = BENCH / 'instructions.json'


def run(cmd, **kw):
    print('+', ' '.join(str(c) for c in cmd), flush=True)
    return subprocess.run([str(c) for c in cmd], check=True, **kw)


def git(*args):
    return subprocess.run(['git', *args], cwd=REPO, text=True, capture_output=True, check=True).stdout.strip()


def build():
    run(['cargo', 'build', '--release', '-p', 'asterune-entities', '--example', 'entities_bench'], cwd=REPO)
    run(['cargo', 'build', '--release', '-p', 'asterune-game-core', '--features', 'examples', '--example',
         'entities_language_bench', '--example', 'entities_network_bench'], cwd=REPO)
    run(['cargo', 'build', '--release', '-p', 'asterune-engine', '--features', 'examples', '--example', 'sandbox'],
        cwd=REPO)
    forest = REPO / 'engine/dev/places/foliage/forest.astx'
    if not forest.exists():
        run(['cargo', 'run', '--release', '-p', 'asterune-game-core', '--features', 'examples',
             '--example', 'build_foliage_forest', '--', str(forest)], cwd=REPO)
    env = dict(os.environ, CARGO_TARGET_DIR=str(COMPARE_TARGET))
    run(['cargo', 'build', '--release'], cwd=BENCH / 'compare', env=env)


def build_counted():
    run(['cargo', 'build', '--profile', 'dist', '-p', 'asterune-entities', '--example', 'entities_bench'], cwd=REPO)


def machine():
    cpu = 'unknown CPU'
    try:
        for line in Path('/proc/cpuinfo').read_text().splitlines():
            if line.startswith('model name'):
                cpu = line.split(':', 1)[1].strip()
                break
    except OSError:
        pass
    gpu = ''
    try:
        gpu = next((l.split(': ', 1)[1] for l in subprocess.run(['lspci'], text=True, capture_output=True).stdout
                    .splitlines() if 'VGA' in l), '')
    except (OSError, StopIteration):
        pass
    return dict(cpu=cpu, gpu=gpu, threads=os.cpu_count(), os=platform.platform())


def level_one(out, repeats, threads, samples):
    reports = {lib: [] for lib in LIBRARIES}
    for repeat in range(repeats):
        order = LIBRARIES[repeat % len(LIBRARIES):] + LIBRARIES[:repeat % len(LIBRARIES)]
        if repeat % 2:
            order.reverse()
        for lib in order:
            path = out / f'level1-{lib}-{repeat}.json'
            args = ['--threads', threads, '--samples', samples, '--output', path]
            if lib == 'asterune':
                run([OURS, *args])
            else:
                run([COMPARE, '--library', lib, *args])
            reports[lib].append(json.loads(path.read_text()))
    rows = {}
    for lib, runs in reports.items():
        for report in runs:
            for m in report['measurements']:
                row = rows.setdefault(m['workload'], {}).setdefault(lib, dict(medians=[], samples=[], entities=m['entities'],
                                                                              threads=m['threads']))
                row['medians'].append(m['median_ns'])
                row['samples'].extend(m['samples'])
            for s in report.get('skipped', []):
                rows.setdefault(s['workload'], {}).setdefault(lib, dict(skipped=s['reason']))
    allocations = reports['asterune'][-1].get('allocations_per_run', {})
    table = []
    for workload in ITERATION + STRUCTURAL + OURS_ONLY:
        libs = rows.get(workload, {})
        entry = dict(workload=workload, libraries={})
        for lib in LIBRARIES:
            data = libs.get(lib)
            if not data:
                continue
            if 'skipped' in data:
                entry['libraries'][lib] = dict(skipped=data['skipped'])
                continue
            samples = sorted(data['samples'])
            entry['libraries'][lib] = dict(
                median_ns=statistics.median(data['medians']),
                p99_ns=samples[min(len(samples) - 1, max(0, int(0.99 * len(samples) + 0.999) - 1))],
                repeat_medians=data['medians'],
                spread=(max(data['medians']) - min(data['medians'])) / statistics.median(data['medians']),
                entities=data['entities'], threads=data['threads'])
        ours = entry['libraries'].get('asterune', {}).get('median_ns')
        others = [(lib, v['median_ns']) for lib, v in entry['libraries'].items()
                  if lib != 'asterune' and 'median_ns' in v]
        if ours is not None and others:
            best_lib, best = min(others, key=lambda x: x[1])
            limit = ITERATION_RULE if workload in ITERATION else STRUCTURAL_RULE
            entry.update(fastest_other=best_lib, ratio=ours / best, rule=limit, met=ours / best <= limit)
        if workload in ABSOLUTE and ours is not None:
            name, target = ABSOLUTE[workload]
            entry['absolute'] = dict(target=name, target_ns=target, met=ours < target)
        if workload in allocations:
            entry['allocations_per_run'] = allocations[workload]
        table.append(entry)
    return table


def performance_cores():
    """One logical CPU per physical performance core, or None. The pool's
    threads otherwise share cores (hyperthreads) or land on efficiency cores
    as the OS likes, which measures the scheduler, not the storage."""
    try:
        rows = subprocess.run(['lscpu', '-e=CPU,CORE,MAXMHZ'], text=True, capture_output=True,
                              check=True).stdout.splitlines()[1:]
    except (OSError, subprocess.CalledProcessError):
        return None
    cpus = []
    for row in rows:
        parts = row.split()
        if len(parts) >= 3:
            cpus.append((int(parts[0]), int(parts[1]), float(parts[2])))
    if not cpus or not shutil.which('taskset'):
        return None
    fastest = max(mhz for _, _, mhz in cpus)
    chosen, seen = [], set()
    for cpu, core, mhz in cpus:
        if mhz >= 0.95 * fastest and core not in seen:
            seen.add(core)
            chosen.append(cpu)
    return chosen or None


def scaling_summary(scaling):
    counts = sorted({r['entities'] for r in scaling})
    single = {r['entities']: r['ns_per_entity'] for r in scaling if r['threads'] == 1}
    at8 = {r['entities']: r['parallel_efficiency'] for r in scaling if r['threads'] == 8}
    flat = max(single.values()) / min(single.values())
    return dict(rows=scaling, single_thread_ns_per_entity=single, efficiency_at_8=at8, flatness=flat,
                efficiency_met={c: at8[c] >= EFFICIENCY_RULE for c in counts})


def levels_two_three(out, threads, quick):
    path = out / 'levels-2-3.json'
    args = [OURS, '--bandwidth', '--scaling', '--threads', threads, '--output', path]
    if quick:
        args.append('--quick-scaling')
    run(args)
    report = json.loads(path.read_text())
    bandwidth = report['bandwidth']
    bandwidth['met'] = min(bandwidth['simple_iter_share'], bandwidth['motion_share']) >= BANDWIDTH_RULE
    unpinned = scaling_summary(report['scaling'])
    cores = performance_cores()
    if not cores:
        unpinned['pinned'] = None
        return bandwidth, unpinned
    path = out / 'level3-pinned.json'
    args = ['taskset', '-c', ','.join(map(str, cores)), OURS, '--scaling', '--threads', threads, '--output', path]
    if quick:
        args.append('--quick-scaling')
    run(args)
    pinned = scaling_summary(json.loads(path.read_text())['scaling'])
    pinned['cpus'] = cores
    pinned['unpinned'] = unpinned
    return bandwidth, pinned


def level_four(out):
    lang = TARGET / 'release/examples/entities_language_bench'
    if not lang.exists():
        return dict(measured=False, reason='build the language-cost bench (cargo build --release -p '
                    'asterune-game-core --features examples --example entities_language_bench)')
    path = out / 'level4.json'
    run([lang, '--output', path])
    return dict(measured=True, **json.loads(path.read_text()))


PLACE_FILES = {'entities-cubes': 'dev/places/entities/cubes.astra',
               'foliage-forest': 'dev/places/foliage/forest.astx',
               'entities-barrage': 'dev/places/entities/barrage.astra',
               'entities-boids': 'dev/places/entities/boids.astra',
               'entities-crowd': 'dev/places/entities/crowd.astra'}


def level_five(out):
    scenes = ['entities-cubes', 'foliage-forest', 'entities-barrage', 'entities-boids', 'entities-crowd']
    sandbox = TARGET / 'release/examples/sandbox'
    if not sandbox.exists():
        return dict(measured=False, reason='build the sandbox (cargo build --release -p asterune-engine '
                    '--features examples --example sandbox) to run the whole-frame scenes', scenes=scenes)
    results = {}
    for scene in scenes:
        for camera in ('overview', 'orbit:12'):
            key = f'{scene} {camera}'
            dest = out / f"level5-{scene}-{camera.replace(':', '')}"
            try:
                run([sys.executable, REPO / 'tools/engine-bench/profile.py', sandbox, '--output', dest,
                     '--repeats', '5', '--seconds', '6', '--warmup', '600', '--resolution', '1920x1080',
                     '--camera', camera, '--scenes', scene])
                results[key] = summarize_frames(json.loads((dest / 'results.json').read_text()))
                place = REPO / 'engine' / PLACE_FILES[scene]
                results[key]['place_bytes'] = place.stat().st_size if place.exists() else 0
            except (subprocess.CalledProcessError, OSError, ValueError) as error:
                results[key] = dict(measured=False, reason=str(error))
    return dict(measured=True, scenes=results)


def summarize_frames(results):
    reports = [sample['report'] for sample in results['samples']]
    def stage(report, name, key):
        return next((s[key] for s in report['stages'] if s['name'].strip() == name), 0.0)
    def med(f):
        return statistics.median(f(r) for r in reports)
    return dict(
        measured=True,
        repeats=len(reports),
        entities=med(lambda r: r['counters'].get('entities', 0)),
        frame_ms_p50=med(lambda r: statistics.median(r['frame_intervals_ms'])),
        frame_ms_p99=med(lambda r: r['frame_interval_ms_p99']),
        frame_ms_max=med(lambda r: r['frame_interval_ms_max']),
        gpu_ms=med(lambda r: r.get('gpu_frame_ms_mean') or 0.0),
        entity_systems_ms_p50=med(lambda r: stage(r, 'script.entities', 'p50_ms')),
        entity_systems_ms_p99=med(lambda r: stage(r, 'script.entities', 'p99_ms')),
        entity_upload_ms_p50=med(lambda r: stage(r, 'entities', 'p50_ms')),
        entity_upload_ms_p99=med(lambda r: stage(r, 'entities', 'p99_ms')),
        entity_work_ms_p50=med(lambda r: stage(r, 'entities.work', 'p50_ms')),
        entity_work_ms_p99=med(lambda r: stage(r, 'entities.work', 'p99_ms')),
        bytes_uploaded_per_frame=med(lambda r: r['counters'].get('entity_bytes_uploaded', 0)),
        rss_mib=med(lambda r: r.get('process_resources', {}).get('rss_mib_median', 0)),
        entity_draws=med(lambda r: r['counters'].get('entity_meshes', 0)),
        load_s=med(lambda r: r.get('first_frame_seconds') or 0.0),
    )


def level_six(out):
    probe = TARGET / 'release/examples/entities_network_bench'
    if not probe.exists():
        return dict(measured=False, reason='build the network bench (cargo build --release -p '
                    'asterune-game-core --features examples --example entities_network_bench)')
    path = out / 'level6.json'
    run([probe, '--output', path])
    return dict(measured=True, **json.loads(path.read_text()))


def valgrind():
    tool = shutil.which('valgrind')
    local = Path.home() / '.local/opt/valgrind-rpm/usr/bin/valgrind'
    env = dict(os.environ)
    if not tool and local.exists():
        tool = str(local)
        env['VALGRIND_LIB'] = str(local.parents[1] / 'libexec/valgrind')
    if not tool:
        sys.exit('valgrind is needed for instruction counts')
    return tool, env


def count_instructions(out):
    tool, env = valgrind()
    counts = {}
    for workload in COUNTED:
        result = subprocess.run([tool, '--tool=callgrind', '--collect-atstart=no',
                                 '--toggle-collect=entities_bench_measured',
                                 f'--callgrind-out-file={out / f"callgrind-{workload}.out"}',
                                 str(COUNTED_BENCH), '--count', workload, '--runs', str(COUNT_RUNS)],
                                env=env, text=True, capture_output=True, check=True)
        line = next(l for l in result.stderr.splitlines() if 'Collected' in l)
        counts[workload] = int(line.split(':')[-1].strip()) // COUNT_RUNS
        print(f'{workload:<16} {counts[workload]:>12,} instructions per run', flush=True)
    return counts


def rustc():
    return subprocess.run(['rustc', '--version'], text=True, capture_output=True).stdout.strip()


def check_instructions(counts):
    recorded = json.loads(INSTRUCTIONS.read_text())
    baseline = recorded['instructions']
    compiler = rustc()
    same_compiler = recorded.get('rustc') == compiler
    if not same_compiler:
        print(f'note: the baseline was counted with {recorded.get("rustc")}; this is {compiler}. Code generation '
              'differs between compilers, so differences are reported, not failed. Refresh the baseline '
              '(--write-baseline) when the toolchain moves.')
    failed = []
    for workload, count in counts.items():
        base = baseline.get(workload)
        if base is None:
            failed.append(f'{workload}: no baseline')
            continue
        change = count / base - 1
        status = 'ok' if abs(change) <= COUNT_TOLERANCE else 'OUT OF RANGE'
        print(f'{workload:<16} {count:>12,} vs {base:>12,}  {change:+.2%}  {status}')
        if abs(change) > COUNT_TOLERANCE:
            failed.append(f'{workload}: {change:+.2%}')
    if failed and same_compiler:
        print('Instruction counts moved more than 3% from tools/engine-bench/entities/instructions.json:', *failed, sep='\n  ')
        print('If the change is intended, rerun with --write-baseline and commit the file with the reason.')
        sys.exit(1)


def fmt_ns(ns):
    if ns >= 1e6:
        return f'{ns / 1e6:.3f} ms'
    if ns >= 1e3:
        return f'{ns / 1e3:.2f} µs'
    return f'{ns:.0f} ns'


def markdown(report):
    lines = [f'# Entity world benchmarks, {report["date"]} ({report["commit"][:9]})', '',
             f'{report["machine"]["cpu"]}; {report["machine"]["gpu"]}; {report["machine"]["os"]}. '
             f'{report["threads"]} threads for parallel workloads, {report["repeats"]} repeats in alternating '
             f'library order, medians of the repeat medians. Spread is (max − min) / median of the repeats.', '',
             '## Level 1: against other ECS libraries', '',
             '| Workload | Asterune | hecs | bevy_ecs | flecs | Ratio to fastest | Rule | Met |',
             '|---|---|---|---|---|---|---|---|']
    for row in report['level1']:
        cells = []
        for lib in LIBRARIES:
            v = row['libraries'].get(lib)
            if v is None:
                cells.append('')
            elif 'skipped' in v:
                cells.append('n/a')
            else:
                cells.append(f'{fmt_ns(v["median_ns"])} (±{v["spread"] * 50:.0f}%)')
        ratio = f'{row["ratio"]:.2f}× {row["fastest_other"]}' if 'ratio' in row else 'ours only'
        rule = f'≤ {row["rule"]:.2f}×' if 'rule' in row else ''
        met = ('yes' if row['met'] else '**no**') if 'met' in row else ''
        lines.append(f'| {row["workload"]} | ' + ' | '.join(cells) + f' | {ratio} | {rule} | {met} |')
    lines += ['', 'Skipped: ' + '; '.join(sorted({f'{lib} {row["workload"]}: {v["skipped"]}'
                                                   for row in report['level1']
                                                   for lib, v in row['libraries'].items() if 'skipped' in v})), '']
    absolute = [row for row in report['level1'] if 'absolute' in row]
    if absolute:
        lines += ['### Absolute targets', '']
        for row in absolute:
            a = row['absolute']
            ours = row['libraries']['asterune']['median_ns']
            lines.append(f'- {a["target"]}: target < {fmt_ns(a["target_ns"])}, measured {fmt_ns(ours)}: '
                         + ('met' if a['met'] else '**unmet**'))
        lines.append('')
    allocs = [(row['workload'], row['allocations_per_run']) for row in report['level1'] if 'allocations_per_run' in row]
    if allocs:
        lines += ['Allocations per run after warm-up: ' + ', '.join(f'{w} {n}' for w, n in allocs) + '.', '']
    b = report['level2']
    lines += ['## Level 2: the memory ceiling', '',
              f'Stream copy: {b["copy_gb_per_s"]:.1f} GB/s on {b["threads"]} threads. Over {b["entities"]:,} entities, '
              f'simple_iter moves {b["simple_iter_gb_per_s"]:.1f} GB/s ({b["simple_iter_share"]:.0%}) and the motion '
              f'system {b["motion_gb_per_s"]:.1f} GB/s ({b["motion_share"]:.0%}). Rule: at least '
              f'{BANDWIDTH_RULE:.0%}: ' + ('met.' if b['met'] else '**unmet**.'), '',
              '## Level 3: scaling (motion system, ns per entity)', '',
              '| Entities | ' + ' | '.join(f'{t} t' for t in [1, 2, 4, 8, 16]) + ' | Efficiency at 8 t |',
              '|---|' + '---|' * 6]
    s = report['level3']
    if s.get('cpus'):
        lines[-2:-2] = [f'Pinned to one logical CPU per performance core ({",".join(map(str, s["cpus"]))}), which '
                        'the rule is judged on; the unpinned run is in the second table.', '']
    for count in sorted({r['entities'] for r in s['rows']}):
        cells = [next((f'{r["ns_per_entity"]:.2f}' for r in s['rows'] if r['entities'] == count and r['threads'] == t), '')
                 for t in [1, 2, 4, 8, 16]]
        eff = s['efficiency_at_8'].get(count, s['efficiency_at_8'].get(str(count), 0))
        lines.append(f'| {count:,} | ' + ' | '.join(cells) + f' | {eff:.0%}' + ('' if eff >= EFFICIENCY_RULE else ' (unmet)') + ' |')
    lines += ['', f'One thread, largest over smallest ns per entity: {s["flatness"]:.2f}.', '']
    if s.get('unpinned'):
        u = s['unpinned']
        lines += ['Unpinned (the OS places the threads):', '',
                  '| Entities | ' + ' | '.join(f'{t} t' for t in [1, 2, 4, 8, 16]) + ' | Efficiency at 8 t |',
                  '|---|' + '---|' * 6]
        for count in sorted({r['entities'] for r in u['rows']}):
            cells = [next((f'{r["ns_per_entity"]:.2f}' for r in u['rows'] if r['entities'] == count
                           and r['threads'] == t), '') for t in [1, 2, 4, 8, 16]]
            eff = u['efficiency_at_8'].get(count, 0)
            lines.append(f'| {count:,} | ' + ' | '.join(cells) + f' | {eff:.0%} |')
        lines.append('')
    five = report['level5']
    if five.get('measured'):
        lines += ['## Level 5: whole frames', '',
                  '1920x1080, Ultra, headless; medians of 5 repeats. Budget: frame p99 <= 16.7 ms, entity work '
                  '(systems, Astra systems included, + upload, summed per frame) p99 <= 4 ms.', '',
                  '| Scene | Camera | Entities | Frame p50 | Frame p99 | GPU | Systems p50 / p99 | Upload p50 / p99 '
                  '| Entity work p50 / p99 | Uploaded / frame | Entity draws | RSS | Load | Place |',
                  '|---|---|---|---|---|---|---|---|---|---|---|---|---|---|']
        for key, row in five['scenes'].items():
            scene, camera = key.split(' ')
            if not row.get('measured'):
                lines.append(f'| {scene} | {camera} | not measured: {row.get("reason")} |||||||||||')
                continue
            lines.append(f'| {scene} | {camera} | {row["entities"]:,.0f} | {row["frame_ms_p50"]:.2f} ms '
                         f'| {row["frame_ms_p99"]:.2f} ms | {row["gpu_ms"]:.2f} ms '
                         f'| {row["entity_systems_ms_p50"]:.2f} / {row["entity_systems_ms_p99"]:.2f} ms '
                         f'| {row["entity_upload_ms_p50"]:.2f} / {row["entity_upload_ms_p99"]:.2f} ms '
                         f'| {row.get("entity_work_ms_p50", 0):.2f} / {row.get("entity_work_ms_p99", 0):.2f} ms '
                         f'| {row["bytes_uploaded_per_frame"] / 1e6:.2f} MB | {row.get("entity_draws", 0):.0f} '
                         f'| {row["rss_mib"]:.0f} MiB | {row.get("load_s", 0):.2f} s '
                         f'| {row.get("place_bytes", 0) / 2**20:.1f} MiB |')
        lines.append('')
    four = report['level4']
    if four.get('measured'):
        lines += ['## Level 4: language cost', '',
                  f'One boids kernel ({four["kernel"]}), {four["frames"]} frames after {four["warmup"]} of '
                  'warm-up, median frame.', '',
                  '| Way | Entities | Threads | ns per entity | Note |', '|---|---|---|---|---|']
        for row in four['rows']:
            ns = f'{row["ns_per_entity"]:.1f}'
            lines.append(f'| {row["label"]} | {row["entities"]:,} | {row["threads"]} | {ns} | {row["note"]} |')
        lines.append('')
    six = report['level6']
    if six.get('measured'):
        lines += ['## Level 6: network', '',
                  f'{six["scene"]}; {six["harness"]}. Budget: {six["budget_bytes_per_second"] / 1024:.0f} KiB/s '
                  'per client.', '',
                  '| Clients | KiB/s per client (mean / max) | Within budget | Largest pass | Held near (share) '
                  '| Worst error | Server frame p50 / p99 | Publishing per pass p50 / p99 |',
                  '|---|---|---|---|---|---|---|---|']
        for row in six['rows']:
            lines.append(f'| {row["clients"]} | {row["bytes_per_second_mean"] / 1024:.1f} / '
                         f'{row["bytes_per_second_max"] / 1024:.1f} | {"yes" if row["within_budget"] else "**no**"} '
                         f'| {row["largest_pass_bytes"] / 1024:.1f} KiB '
                         f'| {row["mirrored_near"]:,} / {row["server_near"]:,} ({row["near_share"]:.0%}) '
                         f'| {row["max_error_m"] * 1000:.0f} mm '
                         f'| {row["server_frame_ms_p50"]:.2f} / {row["server_frame_ms_p99"]:.2f} ms '
                         f'| {row["publish_ms_per_pass_p50"]:.2f} / {row["publish_ms_per_pass_p99"]:.2f} ms |')
        lines.append('')
    for level, title in [('level4', 'Level 4: language cost'), ('level5', 'Level 5: whole frames'),
                         ('level6', 'Level 6: network')]:
        data = report[level]
        if data.get('measured'):
            continue
        lines += [f'## {title}', '']
        if not data.get('measured'):
            lines += [f'Not measured: {data.get("reason")}.', '']
        else:
            lines += ['```json', json.dumps({k: v for k, v in data.items() if k != 'measured'}, indent=1)[:4000], '```', '']
    return '\n'.join(lines) + '\n'


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--repeats', type=int, default=5)
    parser.add_argument('--samples', type=int, default=30)
    parser.add_argument('--threads', type=int, default=8)
    parser.add_argument('--quick', action='store_true', help='fewer scaling sizes, 2 repeats')
    parser.add_argument('--no-build', action='store_true')
    parser.add_argument('--instructions', action='store_true', help='count instructions under callgrind')
    parser.add_argument('--check', action='store_true', help='compare instruction counts with the baseline')
    parser.add_argument('--write-baseline', action='store_true')
    args = parser.parse_args()
    if not args.no_build:
        build_counted() if args.instructions else build()
    if args.instructions:
        out = args.output or (TARGET / 'entities-instructions')
        out.mkdir(parents=True, exist_ok=True)
        counts = count_instructions(out)
        if args.write_baseline:
            INSTRUCTIONS.write_text(json.dumps(dict(
                note='Instructions per run of each deterministic level-1 workload, counted by '
                     'tools/engine-bench/entities-suite.py --instructions. CI fails past 3%.',
                commit=git('rev-parse', 'HEAD'), rustc=rustc(), runs=COUNT_RUNS, instructions=counts),
                indent=2) + '\n')
            print(f'wrote {INSTRUCTIONS.relative_to(REPO)}')
        if args.check:
            check_instructions(counts)
        return
    if not args.output:
        parser.error('--output is needed for a timing run')
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    repeats = 2 if args.quick else args.repeats
    report = dict(date=datetime.date.today().isoformat(), commit=git('rev-parse', 'HEAD'),
                  dirty=bool(git('status', '--porcelain', '--', 'crates', 'tools')),
                  machine=machine(), threads=args.threads, repeats=repeats,
                  flags='cargo build --release (workspace profile)')
    report['level1'] = level_one(out, repeats, args.threads, args.samples)
    report['level2'], report['level3'] = levels_two_three(out, args.threads, args.quick)
    report['level4'] = level_four(out)
    report['level5'] = level_five(out)
    report['level6'] = level_six(out)
    (out / 'report.json').write_text(json.dumps(report, indent=2) + '\n')
    (out / 'report.md').write_text(markdown(report))
    print((out / 'report.md').read_text())


if __name__ == '__main__':
    main()
