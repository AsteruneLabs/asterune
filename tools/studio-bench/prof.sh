#!/usr/bin/env bash
set -euo pipefail
secs=${1:-5}; out=${2:-prof.perf}
pid=$(pgrep -f '^[^ ]*deps/asterune_studio-[0-9a-f]+ .*--exact' | head -1)
if [[ -n "${ALL:-}" ]]; then
  target=(-p "$pid")
else
  tid=$(grep -l '^host::tests' /proc/"$pid"/task/*/comm | head -1 | cut -d/ -f5)
  target=(-t "$tid")
fi
perf record -e cpu-clock:u -F "${FREQ:-249}" --call-graph dwarf,32768 --user-callchains \
  "${target[@]}" -o "$out" -- sleep "$secs" 2>&1 | tail -1
