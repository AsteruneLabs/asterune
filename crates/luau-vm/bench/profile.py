#!/usr/bin/env python3
"""Reads `luau_bench --profile`: where the samples fell, by Rust symbol, and the
hottest compiled code. Run the bench with LUAU_NATIVE_CODELOG=code.log too.

    profile.py <bench binary> <profile> [code.log] [--asm N]
"""
import bisect, collections, re, subprocess, sys, tempfile

binary, prof = sys.argv[1], sys.argv[2]
code_log = sys.argv[3] if len(sys.argv) > 3 and not sys.argv[3].startswith("--") else None
asm_lines = int(sys.argv[sys.argv.index("--asm") + 1]) if "--asm" in sys.argv else 40

maps, samples = [], []
for line in open(prof):
    if line.startswith("map "):
        parts = line.split()
        lo, hi = (int(x, 16) for x in parts[1].split("-"))
        maps.append((lo, hi, int(parts[3], 16), parts[6] if len(parts) > 6 else ""))
    else:
        samples.append(int(line, 16))

syms = []
for line in subprocess.run(["nm", "-nC", binary], capture_output=True, text=True).stdout.splitlines():
    parts = line.split(None, 2)
    if len(parts) == 3 and parts[1] in "tTwW":
        syms.append((int(parts[0], 16), parts[2]))
addrs = [a for a, _ in syms]

segments = []
for line in subprocess.run(["readelf", "-lW", binary], capture_output=True, text=True).stdout.splitlines():
    parts = line.split()
    if parts[:1] == ["LOAD"]:
        segments.append((int(parts[1], 16), int(parts[2], 16), int(parts[4], 16)))

def vaddr(offset):
    for file_off, virt, size in segments:
        if file_off <= offset < file_off + size:
            return offset - file_off + virt
    return offset

blobs = []
if code_log:
    for line in open(code_log):
        at, hexes = line.split()
        blobs.append((int(at, 16), bytes.fromhex(hexes)))

lib_syms = {}
def lib_symbol(path, offset):
    if path not in lib_syms:
        out = subprocess.run(["nm", "-nD", path], capture_output=True, text=True).stdout
        rows = []
        for line in out.splitlines():
            parts = line.split()
            if len(parts) == 3 and parts[1] in "tTwWi":
                rows.append((int(parts[0], 16), parts[2]))
        rows.sort()
        lib_syms[path] = rows
    rows = lib_syms[path]
    i = bisect.bisect_right([a for a, _ in rows], offset) - 1
    return path.rsplit("/", 1)[-1] + ":" + (rows[i][1] if i >= 0 else "?")

def locate(pc):
    for at, code in reversed(blobs):
        if at <= pc < at + len(code):
            return "native", at
    for lo, hi, off, name in maps:
        if lo <= pc < hi:
            if name and "luau_bench" in name:
                i = bisect.bisect_right(addrs, vaddr(pc - lo + off)) - 1
                return (re.sub(r"::h[0-9a-f]{16}$", "", syms[i][1]) if i >= 0 else "?"), None
            if name.startswith("/"):
                return lib_symbol(name, pc - lo + off), None
            return (name.rsplit("/", 1)[-1] or "anon"), None
    return "?", None

totals, native = collections.Counter(), collections.Counter()
for pc in samples:
    name, at = locate(pc)
    totals[name] += 1
    if at is not None:
        native[pc] += 1
print(f"{len(samples)} samples")
for name, n in totals.most_common(16):
    print(f"{100 * n / len(samples):6.1f}% {name[:110]}")

if blobs and native:
    by_blob = collections.Counter()
    for pc, n in native.items():
        by_blob[locate(pc)[1]] += n
    for at, n in by_blob.most_common(3):
        print(f"\n--- native code at {at:x}: {100 * n / len(samples):.1f}% of samples")
        code = next(c for a, c in reversed(blobs) if a == at)
        with tempfile.NamedTemporaryFile(suffix=".bin") as f:
            f.write(code)
            f.flush()
            dump = subprocess.run(
                ["objdump", "-D", "-b", "binary", "-mi386:x86-64", "-Mintel", f"--adjust-vma={at:#x}", f.name],
                capture_output=True, text=True,
            ).stdout
        rows = []
        for line in dump.splitlines():
            m = re.match(r"\s*([0-9a-f]+):\s+(?:[0-9a-f]{2} )+\s*(.*)", line)
            if m:
                rows.append((int(m[1], 16), m[2]))
        counts = [native.get(pc, 0) for pc, _ in rows]
        hot = sorted(range(len(rows)), key=lambda i: -counts[i])[:asm_lines]
        keep = sorted({j for i in hot for j in range(max(0, i - 2), min(len(rows), i + 3))})
        last = None
        for i in keep:
            if last is not None and i != last + 1:
                print("   ...")
            print(f"{counts[i]:6d} {rows[i][0]:x}: {rows[i][1]}")
            last = i

if "--sym" in sys.argv:
    wanted = sys.argv[sys.argv.index("--sym") + 1]
    hits = collections.Counter()
    for pc in samples:
        for lo, hi, off, name in maps:
            if lo <= pc < hi and name and "luau_bench" in name:
                at = vaddr(pc - lo + off)
                i = bisect.bisect_right(addrs, at) - 1
                if i >= 0 and wanted in syms[i][1]:
                    hits[at] += 1
    if hits:
        start, stop = min(hits), max(hits) + 16
        dump = subprocess.run(
            ["objdump", "-d", "-Mintel", f"--start-address={start:#x}", f"--stop-address={stop:#x}", binary],
            capture_output=True, text=True,
        ).stdout
        print(f"--- {wanted}: {sum(hits.values())} samples")
        for line in dump.splitlines():
            m = re.match(r"\s*([0-9a-f]+):\s+(.*)", line)
            if m and hits.get(int(m[1], 16), 0) >= max(2, sum(hits.values()) // 200):
                print(f"{hits[int(m[1], 16)]:6d} {line.strip()[:90]}")
