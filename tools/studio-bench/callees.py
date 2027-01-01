#!/usr/bin/env python3
"""Where a function's time goes, from a perf recording with call stacks.

    callees.py <file.perf> <substring of a function> [depth]

Lists the functions it calls (directly, or `depth` levels down) by the share
of all samples spent under each, and how much of the total the function holds.
WITHIN=<substring> counts only stacks passing through that function as well
(the frames a loop times, say); LEAF=1 lists where the time was spent itself.
"""
import os
import collections, re, subprocess, sys

perf, needle = sys.argv[1], sys.argv[2]
depth = int(sys.argv[3]) if len(sys.argv) > 3 else 1
out = subprocess.run(["perf", "script", "-i", perf, "-F", "ip,sym"], capture_output=True,
                     text=True).stdout
samples, inside, below = 0, 0, collections.Counter()
def short(name):
    name = re.sub(r"<[^<>]*>", "", name)
    name = re.sub(r"<[^<>]*>", "", name)
    return name[:150]
for block in out.split("\n\n"):
    frames = [line.strip().split(" ", 1)[1] if " " in line.strip() else "?" for line in block.strip().splitlines()]
    if not frames:
        continue
    samples += 1
    within = os.environ.get("WITHIN")
    if within and not any(within in f for f in frames):
        continue
    hits = [i for i, f in enumerate(frames) if needle in f]
    if not hits:
        continue
    inside += 1
    at = hits[-1]
    if os.environ.get("LEAF"):
        below[short(frames[0])] += 1
        continue
    child = at - depth
    below[short(frames[child]) if child >= 0 else "(self)"] += 1
print(f"{needle}: {inside / max(samples, 1) * 100:.1f}% of {samples} samples")
for name, count in below.most_common(30):
    print(f"  {count / samples * 100:5.1f}%  {name}")
