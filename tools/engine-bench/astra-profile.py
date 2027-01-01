#!/usr/bin/env python3
"""Reads `astra_engine_bench --profile`: self and inclusive time by Rust symbol,
and the hottest call paths. Each sample line is a stack, leaf first.

    astra-profile.py <bench binary> <profile> [--top N] [--paths N] [--focus SYMBOL]
"""
import bisect, collections, re, subprocess, sys

binary, prof = sys.argv[1], sys.argv[2]
def opt(name, default):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else default
top, paths, focus = int(opt("--top", 30)), int(opt("--paths", 12)), opt("--focus", None)

maps, stacks = [], []
for line in open(prof):
    if line.startswith("map "):
        parts = line.split()
        lo, hi = (int(x, 16) for x in parts[1].split("-"))
        maps.append((lo, hi, int(parts[3], 16), parts[6] if len(parts) > 6 else ""))
    elif line.strip():
        stacks.append([int(x, 16) for x in line.split()])

syms = []
out = subprocess.run(["nm", "-nC", "--no-recurse-limit", binary], capture_output=True, text=True).stdout
for line in out.splitlines():
    parts = line.split(None, 2)
    if len(parts) == 3 and parts[1] in "tTwW":
        syms.append((int(parts[0], 16), parts[2]))
addrs = [a for a, _ in syms]
segments = []
for line in subprocess.run(["readelf", "-lW", binary], capture_output=True, text=True).stdout.splitlines():
    parts = line.split()
    if parts[:1] == ["LOAD"]:
        segments.append((int(parts[1], 16), int(parts[2], 16), int(parts[4], 16)))

def clean(name):
    name = re.sub(r"::h[0-9a-f]{16}$", "", name)
    name = re.sub(r"<impl [^>]*>", "<impl>", name)
    return name

cache = {}
def locate(pc, leaf):
    key = (pc, leaf)
    if key in cache:
        return cache[key]
    q = pc if leaf else pc - 1
    name = "?"
    for lo, hi, off, path in maps:
        if lo <= q < hi:
            if path and binary.rsplit("/", 1)[-1] in path:
                v = q - lo + off
                for file_off, virt, size in segments:
                    if file_off <= v < file_off + size:
                        v = v - file_off + virt
                        break
                i = bisect.bisect_right(addrs, v) - 1
                name = clean(syms[i][1]) if i >= 0 else "?"
            elif path.startswith("/"):
                name = path.rsplit("/", 1)[-1]
            else:
                name = "[jit]"
            break
    cache[key] = name
    return name

named = [[locate(pc, i == 0) for i, pc in enumerate(s)] for s in stacks]
if focus:
    named = [s for s in named if any(focus in f for f in s)]
n = len(named)
print(f"{n} samples")
selfc, incl = collections.Counter(), collections.Counter()
for s in named:
    selfc[s[0]] += 1
    for f in set(s):
        incl[f] += 1
print("\n-- self")
for name, c in selfc.most_common(top):
    print(f"{100*c/n:6.1f}% {name[:150]}")
print("\n-- inclusive")
for name, c in incl.most_common(top):
    print(f"{100*c/n:6.1f}% {name[:150]}")
print("\n-- hottest leaf paths (leaf <- callers)")
pathc = collections.Counter()
for s in named:
    chain = []
    for f in s[:8]:
        if not chain or chain[-1] != f:
            chain.append(f)
    pathc[" <- ".join(x[:70] for x in chain[:6])] += 1
for p, c in pathc.most_common(paths):
    print(f"{100*c/n:6.1f}% {p}")

if "--sym" in sys.argv:
    wanted = sys.argv[sys.argv.index("--sym") + 1]
    hits = collections.Counter()
    for s in stacks:
        pc = s[0]
        for lo, hi, off, path in maps:
            if lo <= pc < hi and path and binary.rsplit("/", 1)[-1] in path:
                v = pc - lo + off
                for file_off, virt, size in segments:
                    if file_off <= v < file_off + size:
                        v = v - file_off + virt
                        break
                i = bisect.bisect_right(addrs, v) - 1
                if i >= 0 and wanted in syms[i][1]:
                    hits[v] += 1
                break
    if hits:
        start, stop = min(hits), max(hits) + 16
        dump = subprocess.run(
            ["objdump", "-d", "-C", "--no-show-raw-insn", "-Mintel", f"--start-address={start:#x}", f"--stop-address={stop:#x}", binary],
            capture_output=True, text=True,
        ).stdout
        total = sum(hits.values())
        print(f"\n--- {wanted}: {total} samples")
        lines = [l for l in dump.splitlines() if re.match(r"\s*[0-9a-f]+:", l)]
        for idx, line in enumerate(lines):
            at = int(line.split(":")[0], 16)
            near = any(hits.get(int(l.split(":")[0], 16), 0) >= max(2, total // 100) for l in lines[max(0, idx - 1):idx + 2])
            if near:
                print(f"{hits.get(at, 0):6d} {line.strip()[:110]}")
