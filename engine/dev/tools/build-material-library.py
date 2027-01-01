#!/usr/bin/env python3
"""Build the engine's material library, `content/materials/*.astmat`.

`dev/materials/materials.json` names, per material, one texture in a
public-domain (CC0) library: ambientCG (`acg:<asset>`) or Poly Haven
(`ph:<slug>`). This downloads each at 2K, repacks its channels into the maps
the engine samples, resamples them to the library's layer size, encodes each
into a block-compressed mip chain with the engine's own encoder
(`encode_material_map`), and writes the library one file per category
(`wood.astmat`, `metal.astmat`, …), each well under a git host's file size
limit. The engine reads them as one library.

    dev/tools/build-material-library.py
    dev/tools/build-material-library.py --fetch-only

Downloads are cached under `~/.cache/asterune/material-sources`, so a re-run
after retuning a tiling costs the conversion only. Nothing here ships: `dev/`
is excluded from the client, and the library it writes is the artifact.

Maps:

* `color`: base colour, BC1, mips averaged as light.
* `normal`: tangent-space normal with X in alpha and Y in green (the DXT5nm
  layout; Z is rebuilt in the shader), BC3, mips averaged as vectors.
* `surface`: ambient occlusion, roughness and metalness in red, green and
  blue, BC1. Its smaller levels are rougher by the bumps the normal map's
  lose, so a far lawn of glossy blades does not shine like a wet sheet.
* `height`: the source's displacement map at half the layer size, BC4, for
  parallax.

A material's `roughness_range` stretches the source's roughness over those two
values, for a scan glossier than what it stands in for (a polished slab for
raw stone, wet-looking blades for a lawn).

`grey` keeps only how bright a scan's colours are. The engine divides a
picture by its mean colour before tinting it, which turns what is bare grey
under a coat of blue paint orange, like rust.
"""

from __future__ import annotations

import argparse
import io
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
import zipfile
from dataclasses import dataclass
from pathlib import Path

import numpy as np
from PIL import Image

TOOL_DIR = Path(__file__).resolve().parent
CORE_DIR = TOOL_DIR.parent.parent
REPOSITORY = CORE_DIR.parent
DEFINITION = CORE_DIR / "dev" / "materials" / "materials.json"
OUTPUT = CORE_DIR / "content" / "materials"
CACHE_DIR = Path(
    os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")
) / "asterune" / "material-sources"

MAGIC = b"ASTMAT\0\0"
VERSION = 2
HEADER_BYTES = 16
PAYLOAD_ALIGNMENT = 16

USER_AGENT = "asterune-material-import/1 (+https://asterune.com)"

MAP_FORMATS = {"color": "bc1", "normal": "bc3", "surface": "bc1", "height": "bc4"}


def block_bytes(fmt: str) -> int:
    return 16 if fmt == "bc3" else 8


def mip_chain_bytes(fmt: str, layer_size: int, mip_levels: int) -> int:
    total = 0
    for level in range(mip_levels):
        size = max(1, layer_size >> level)
        blocks = max(1, (size + 3) // 4)
        total += blocks * blocks * block_bytes(fmt)
    return total




def fetch(url: str, destination: Path) -> Path:
    """Downloads `url` to `destination` unless it is already there."""
    if destination.exists() and destination.stat().st_size > 0:
        return destination
    destination.parent.mkdir(parents=True, exist_ok=True)
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    partial = destination.with_suffix(destination.suffix + ".part")
    with urllib.request.urlopen(request, timeout=300) as response, open(
        partial, "wb"
    ) as out:
        shutil.copyfileobj(response, out)
    partial.replace(destination)
    return destination


@dataclass
class SourceMaps:
    """The maps one source texture supplies, as PIL images."""

    color: Image.Image
    normal: Image.Image | None
    occlusion: Image.Image | None
    roughness: Image.Image | None
    metalness: Image.Image | None
    height: Image.Image | None


def load_ambientcg(asset_id: str, resolution: str = "2K") -> SourceMaps:
    """ambientCG publishes one zip per resolution with each map as a file."""
    name = f"{asset_id}_{resolution}-JPG.zip"
    archive = fetch(f"https://ambientcg.com/get?file={name}", CACHE_DIR / "acg" / name)
    with zipfile.ZipFile(archive) as zf:
        members = {Path(n).name: n for n in zf.namelist()}

        def read(suffix: str) -> Image.Image | None:
            for base, member in members.items():
                if base.endswith(f"_{suffix}.jpg") or base.endswith(f"_{suffix}.png"):
                    with zf.open(member) as handle:
                        return Image.open(io.BytesIO(handle.read())).copy()
            return None

        color = read("Color")
        if color is None:
            raise SystemExit(f"{asset_id}: archive has no Color map")
        return SourceMaps(
            color=color,
            normal=read("NormalGL"),
            occlusion=read("AmbientOcclusion"),
            roughness=read("Roughness"),
            metalness=read("Metalness"),
            height=read("Displacement"),
        )


def load_polyhaven(slug: str, resolution: str = "2k") -> SourceMaps:
    """Poly Haven serves maps individually, and often an `arm` already packed
    the way we want it — occlusion, roughness, metalness in R, G, B."""
    index_path = CACHE_DIR / "ph" / f"{slug}.json"
    if not index_path.exists():
        fetch(f"https://api.polyhaven.com/files/{slug}", index_path)
    index = json.loads(index_path.read_text())

    def grab(key: str) -> Image.Image | None:
        formats = index.get(key, {}).get(resolution, {})
        entry = formats.get("jpg") or formats.get("png")
        if not entry:
            return None
        url = entry["url"]
        target = CACHE_DIR / "ph" / f"{slug}_{key}_{resolution}{Path(url).suffix}"
        return Image.open(fetch(url, target)).copy()

    color = grab("Diffuse") or grab("diffuse") or grab("Color")
    if color is None:
        raise SystemExit(f"{slug}: no diffuse map")
    arm = grab("arm")
    if arm is not None:
        arm = arm.convert("RGB")
        channels = arm.split()
        occlusion, roughness, metalness = channels[0], channels[1], channels[2]
    else:
        occlusion, roughness, metalness = grab("AO"), grab("Rough"), grab("Metal")
    return SourceMaps(
        color=color,
        normal=grab("nor_gl"),
        occlusion=occlusion,
        roughness=roughness,
        metalness=metalness,
        height=grab("Displacement"),
    )


def load_source(source: str) -> SourceMaps:
    scheme, _, identifier = source.partition(":")
    if scheme == "acg":
        return load_ambientcg(identifier)
    if scheme == "ph":
        return load_polyhaven(identifier)
    raise SystemExit(f"unknown source scheme {scheme!r} in {source!r}")




def square(image: Image.Image, size: int, mode: str) -> np.ndarray:
    return np.asarray(image.convert(mode).resize((size, size), Image.LANCZOS))


def stretched(roughness: np.ndarray, low: float, high: float) -> np.ndarray:
    """The map with its 1st to 99th percentiles moved to `low` and `high`."""
    first, last = np.percentile(roughness, (1, 99))
    share = (roughness - first) / max(last - first, 1.0)
    return (np.clip(low + (high - low) * share, 0, 1) * 255).round().astype(np.uint8)


def build_map_images(
    maps: SourceMaps,
    size: int,
    roughness_range: list[float] | None = None,
    grey: bool = False,
) -> dict[str, Image.Image]:
    """Turns a library's maps into the four the engine samples."""
    built: dict[str, Image.Image] = {}

    color = square(maps.color, size, "RGB")
    if grey:
        color = np.repeat(color.max(axis=2, keepdims=True), 3, axis=2)
    built["color"] = Image.fromarray(color, "RGB")

    if maps.normal is not None:
        normal = square(maps.normal, size, "RGB")
        y = normal[:, :, 1]
        built["normal"] = Image.fromarray(
            np.dstack([y, y, y, normal[:, :, 0]]), "RGBA"
        )

    if any(m is not None for m in (maps.occlusion, maps.roughness, maps.metalness)):
        white = np.full((size, size), 255, dtype=np.uint8)
        black = np.zeros((size, size), dtype=np.uint8)
        occlusion = square(maps.occlusion, size, "L") if maps.occlusion else white
        roughness = square(maps.roughness, size, "L") if maps.roughness else white
        if roughness_range:
            roughness = stretched(roughness.astype(np.float32), *roughness_range)
        metalness = square(maps.metalness, size, "L") if maps.metalness else black
        built["surface"] = Image.fromarray(
            np.dstack([occlusion, roughness, metalness]), "RGB"
        )

    if maps.height is not None:
        edge = size // 2
        height = np.asarray(
            maps.height.convert("F").resize((edge, edge), Image.LANCZOS), dtype=np.float32
        )
        low, high = float(height.min()), float(height.max())
        span = max(high - low, 1e-6)
        height = np.clip((height - low) / span * 255.0, 0, 255).astype(np.uint8)
        built["height"] = Image.fromarray(height, "L")

    return built


_ENGINE_ENCODER: Path | None = None


def engine_encoder() -> Path:
    """The engine's map encoder (`encode_material_map`), built once."""
    global _ENGINE_ENCODER
    if _ENGINE_ENCODER is None:
        subprocess.run(
            [
                "cargo",
                "build",
                "--quiet",
                "--release",
                "-p",
                "asterune-project-assets",
                "--example",
                "encode_material_map",
            ],
            cwd=REPOSITORY,
            check=True,
        )
        target = Path(os.environ.get("CARGO_TARGET_DIR", REPOSITORY / "target"))
        _ENGINE_ENCODER = target / "release" / "examples" / "encode_material_map"
    return _ENGINE_ENCODER


def compress(
    image: Image.Image, name: str, work: Path, bumps: list[str] | None = None
) -> bytes:
    """Encodes one map into its raw mip chain, down to 1x1. `bumps`, for a
    surface map: the material's normal map, normal strength and roughness."""
    fmt = MAP_FORMATS[name]
    levels = image.width.bit_length()
    png = work / f"{name}.png"
    chain = work / f"{name}.bin"
    image.save(png)
    subprocess.run(
        [str(engine_encoder()), str(png), name, str(levels), str(chain), *(bumps or [])],
        check=True,
    )
    payload = chain.read_bytes()
    expected = mip_chain_bytes(fmt, image.width, levels)
    if len(payload) != expected:
        raise SystemExit(
            f"{name}: the engine encoder wrote {len(payload)} bytes, expected {expected}"
        )
    return payload


def build_library(definition: dict, items: list[dict]) -> bytes:
    from concurrent.futures import ThreadPoolExecutor

    layer_size = int(definition["layer_size"])
    mip_levels = int(definition["mip_levels"])

    def encode(item: dict) -> dict[str, bytes]:
        source = item.get("source")
        if not source:
            return {}
        built = build_map_images(
            load_source(source),
            layer_size,
            item.get("roughness_range"),
            item.get("grey", False),
        )
        params = item.get("params", {})
        chains = {}
        with tempfile.TemporaryDirectory() as raw:
            for name in ("color", "normal", "surface", "height"):
                image = built.get(name)
                if image is None:
                    continue
                bumps = None
                if name == "surface" and "normal" in chains:
                    bumps = [
                        str(Path(raw) / "normal.png"),
                        str(params.get("normal_strength", 1.0)),
                        str(params.get("roughness", 1.0)),
                    ]
                chains[name] = compress(image, name, Path(raw), bumps)
        print(f"  {item['material']} <- {source}", flush=True)
        return chains

    with ThreadPoolExecutor(max_workers=os.cpu_count() or 4) as pool:
        encoded = list(pool.map(encode, items))

    payload = bytearray()
    entries = []
    for item, chains in zip(items, encoded):
        entry = {
            "material": item["material"],
            "maps": [],
            "params": item.get("params", {}),
            "chunks": [],
        }
        if item.get("channels"):
            entry["channels"] = item["channels"]
        for name, chain in chains.items():
            chunk = {
                "map": name,
                "offset": len(payload),
                "length": len(chain),
                "format": MAP_FORMATS[name],
            }
            if name == "height":
                chunk["size"] = layer_size // 2
            entry["maps"].append(name)
            entry["chunks"].append(chunk)
            payload.extend(chain)
        entries.append(entry)

    manifest = {
        "id": definition["id"],
        "name": items[0]["category"],
        "description": definition.get("description", ""),
        "attribution": definition.get("attribution", {}),
        "shading": definition.get("shading", "metal-rough"),
        "layer_size": layer_size,
        "mip_levels": mip_levels,
        "format": "bc3",
        "materials": entries,
    }
    encoded_manifest = json.dumps(manifest, separators=(",", ":")).encode("utf-8")
    start = align(HEADER_BYTES + len(encoded_manifest))
    out = bytearray()
    out += MAGIC
    out += struct.pack("<II", VERSION, len(encoded_manifest))
    out += encoded_manifest
    out += b"\0" * (start - len(out))
    out += payload
    return bytes(out)


def align(offset: int) -> int:
    remainder = offset % PAYLOAD_ALIGNMENT
    return offset if remainder == 0 else offset + PAYLOAD_ALIGNMENT - remainder


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--definition", type=Path, default=DEFINITION)
    parser.add_argument("--output", type=Path, default=OUTPUT)
    parser.add_argument(
        "--fetch-only", action="store_true", help="download the sources and stop"
    )
    args = parser.parse_args()

    definition = json.loads(args.definition.read_text())
    sources = [item["source"] for item in definition["materials"] if item.get("source")]
    print(f"{definition['id']}: {len(definition['materials'])} materials, {len(sources)} sourced")
    if args.fetch_only:
        from concurrent.futures import ThreadPoolExecutor

        with ThreadPoolExecutor(max_workers=6) as pool:
            for source, _ in zip(sources, pool.map(load_source, sources)):
                print(f"  fetched {source}", flush=True)
        return 0

    args.output.mkdir(parents=True, exist_ok=True)
    for stale in args.output.glob("*.astmat"):
        stale.unlink()
    categories: dict[str, list[dict]] = {}
    for item in definition["materials"]:
        categories.setdefault(item["category"], []).append(item)
    for category, items in categories.items():
        library = build_library(definition, items)
        target = args.output / f"{category.lower()}.astmat"
        target.write_bytes(library)
        print(f"  wrote {target} ({len(library) / 1_048_576:.1f} MiB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
