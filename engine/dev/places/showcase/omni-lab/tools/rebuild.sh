#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
root="$(cd "$here/../../../../.." && pwd)"
scene="$(mktemp --suffix=.astra)"
trap 'rm -f "$scene"' EXIT
cat "$here/tools/build.astra" "$here/../tools/Metres.astra" > "$scene"
cd "$root"
cargo run --quiet -p asterune-game-core --features examples --example materialize_astra_place -- \
	"$scene" "$here" --base="$here" --keep-scripts --instruction-budget=100000000000

cargo run --quiet -p asterune-studio -- bake "$here" \
	|| echo "rebuild: the lighting was not baked; the place quick-bakes at play time"
