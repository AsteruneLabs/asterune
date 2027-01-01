#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/../../.." && pwd)"
bin="${GALLERY_BIN:-$root/target/release/examples/gallery}"
out="$root/target/gallery-compare"
res="${RES:-1280x720}"
quality="${QUALITY:-ultra}"
filter="${1:-}"
shift || true
variants=("$@")
if [ ${#variants[@]} -eq 0 ]; then
	variants=("before=ASTERUNE_DYNAMIC_GI=0" "after=ASTERUNE_DYNAMIC_GI=1")
fi

shots=(
	"atrium-arcade|atrium.astra||-17.5,2.2,10:4,4.5,-12|180"
	"atrium-court|atrium.astra||6,1.7,8:-6,5,-19|180"
	"debug-atrium-corner|atrium.astra||-34,9,-34:-19,3,-19|180"
	"cornell|cornell-box.astra||0,3,11.5:0,3,0|180"
	"cornell-emissive|cornell-box.astra|emissive|0,3,11.5:0,3,0|180"
	"hall|hall.astra||-15,2.2,2.5:10,2.4,-2|180"
	"hall-baked|hall.astra|baked|-15,2.2,2.5:10,2.4,-2|300"
	"neon-street|neon-street.astra||0.5,1.7,-34:0,3.5,10|180"
	"canyon|canyon.astra||-32,1.8,4:40,9,-2|180"
	"hangar|hangar.astra||-6,1.7,-18:2,3.5,10|180"
	"hangar-windows|hangar.astra||-9,5.8,-10:12,6,2|180"
	"hangar-door|hangar.astra||-30,3,48:0,4,22|180"
	"colonnade|colonnade.astra||0.5,1.7,26:-1,2.2,-10|180"
	"colonnade-spheres|colonnade.astra||-2.5,1.4,17:-1,1.4,4|180"
	"colonnade-court|colonnade.astra||26,8,30:2,2,6|180"
	"light-lab|light-lab.astra||0,2.4,7.5:0,1.6,-4|180"
	"light-lab-statue|light-lab.astra||7,3,6:-4,1.5,-4|180"
	"plinths-sun|plinths.astra||6.4,2.3,8.5:6.4,1.3,-1|180"
	"plinths-shade|plinths.astra||-6.4,2.3,8.5:-6.4,1.3,-1|180"
	"thin-room|thin-room.astra||2.8,1.6,3.2:-3,1.2,-3|180"
	"lens-flares|lens-flares.astra||-20,1.7,0:10,-1.5,9|180"
	"vista|vista.astra||0,30,40:200,0,-900|180"
	"translucency|translucency.astra||-2.6,1.2,0.2:3,0.9,0.2|180"
	"rain|rain.astra||-3,1.7,-24:-1,1.2,10|180"
	"vista-air|vista.astra||0,250,-300:100,0,-1700|180"
)

mkdir -p "$out"
settings="$out/settings-$quality.json"
echo "{\"quality\":\"$quality\"}" > "$settings"

for shot in "${shots[@]}"; do
	IFS='|' read -r name scene argument view frame <<< "$shot"
	if [ -n "$filter" ] && [[ "$name" != *"$filter"* ]]; then
		continue
	fi
	frames=()
	for variant in "${variants[@]}"; do
		label="${variant%%=*}"
		assignments="${variant#*=}"
		file="$out/$name-$label.png"
		envs=()
		IFS=',' read -ra pairs <<< "$assignments"
		for pair in "${pairs[@]}"; do
			[ -n "$pair" ] && envs+=("$pair")
		done
		echo "== $name ($label)"
		env "${envs[@]}" \
			ASTERUNE_GALLERY_SCENE="$root/crates/engine/gallery/scenes/$scene" \
			ASTERUNE_GALLERY_ARGUMENT="$argument" \
			ASTERUNE_HEADLESS=1 ASTERUNE_RESOLUTION="$res" \
			ASTERUNE_FIXED_TIMESTEP=0.016666668 \
			ASTERUNE_SETTINGS_PATH="$settings" ASTERUNE_ANTI_ALIASING=taa \
			ASTERUNE_CAPTURE_PATH="$file" ASTERUNE_CAPTURE_VIEW="$view" \
			ASTERUNE_CAPTURE_FRAME="$frame" ASTERUNE_CAPTURE_HIDE_UI=1 \
			ASTERUNE_WORLD_VARIANTS=sync \
			"$bin" > "$out/$name-$label.log" 2>&1 || {
				echo "   failed: see $out/$name-$label.log"
				continue
			}
		magick "$file" -gravity NorthWest -fill white -undercolor '#0008' \
			-pointsize 28 -annotate +12+10 " $label " "$out/$name-$label-labelled.png"
		frames+=("$out/$name-$label-labelled.png")
	done
	if [ ${#frames[@]} -gt 0 ]; then
		magick "${frames[@]}" +append "$out/$name.png"
		echo "   -> $out/$name.png"
	fi
done
