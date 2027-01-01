#!/usr/bin/env bash
set -euo pipefail
bin=$1; what=$2; out=$3
mkdir -p "$out"
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../../crates/studio"
HUGE_LOOP=$what HUGE_LOOP_SECS=${HUGE_LOOP_SECS:-14} "$bin" --ignored --nocapture --exact \
  host::tests::huge_project::huge_loop > "$out/$what.log" 2>&1 &
runner=$!
until grep -q 'HUGE_LOOP ready' "$out/$what.log" 2>/dev/null; do
  kill -0 $runner 2>/dev/null || { tail -20 "$out/$what.log"; exit 1; }
  sleep 0.5
done
pid=$(pgrep -f "^$bin .*huge_loop" | head -1)
tid=$(grep -l '^host::tests' /proc/"$pid"/task/*/comm | head -1 | cut -d/ -f5)
target=(-t "$tid")
[[ -n "${ALL:-}" ]] && target=(-p "$pid")
perf record -e cpu-clock:u -F "${FREQ:-499}" --call-graph "${CG:-fp}" --user-callchains \
  "${target[@]}" -o "$out/$what.perf" -- sleep "${SECS:-8}" > /dev/null 2>&1
wait $runner || true
{
  grep 'LARGE_PLACE loop' "$out/$what.log" || true
  echo "== inclusive"
  perf report -i "$out/$what.perf" --children --sort sym --stdio -g none --percent-limit 1.5 2>/dev/null \
    | grep -v '^#' | grep -v '^$' | cut -c1-200 | head -${TOP:-70}
  echo "== self"
  perf report -i "$out/$what.perf" --no-children --sort sym --stdio -g none --percent-limit 0.7 2>/dev/null \
    | grep -v '^#' | grep -v '^$' | cut -c1-200 | head -40
} > "$out/$what.txt"
cat "$out/$what.txt"
