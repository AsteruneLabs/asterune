#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
root="$(cd "$here/../../../../.." && pwd)"
scans="${2:+$(realpath -m "$2")}"
cd "$root"

run() {
	local package="$1"
	shift
	cargo run --quiet --release -p "$package" --features examples --example "$@"
}

if [ "${1:-}" = "--models" ]; then
	made="$(mktemp -d)"
	trap 'rm -rf "$made"' EXIT
	scans="${scans:-$made/scans}"
	models="$here/tools/models"
	mkdir -p "$made/baked" "$made/wear" "$scans"
	blend() {
		blender -b --factory-startup --python-exit-code 1 --python "$models/$1.py" -- "${@:2}"
	}

	python3 "$here/tools/scans.py" "$scans"
	python3 "$here/tools/materials.py" "$scans/tex" "$here"
	python3 "$here/tools/highclouds.py" "$scans/sky.hdr" "$here/assets/Images/high-clouds.jpg"
	python3 "$models/textures.py" "$scans/tex" "$made/wear"
	blend sprays "$made/baked"
	python3 "$models/dilate.py" "$made/baked" "$made/wear"
	blend models "$made/wear" "$made/plants.glb"
	blend nature "$scans/model" "$made/nature.glb"
	blend homestead "$made/wear" "$scans/model" "$made/homestead.glb"
	for kit in homestead nature plants; do
		run asterune-studio import_model -- "$made/$kit.glb" "$made/$kit" \
			--no-lights --no-environment --no-emissive-lights
	done
	python3 "$here/tools/props.py" "$here" "$made/homestead" "$made/nature" "$made/plants"
fi

run asterune-game-core materialize_astra_place -- "$here/tools/build.astra" "$here" --base="$here" \
	--keep-scripts --frames=6 --instruction-budget=100000000000
run asterune-game-core grow_foliage -- "$here" "$here/tools/plants.json"
