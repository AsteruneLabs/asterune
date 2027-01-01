#!/usr/bin/env python3
"""Fetches the CC0 scans the place is made of from Poly Haven (polyhaven.com).

scans.py <folder>

Makes tex/, model/ and sky.hdr in it. What is there already is kept.
"""
import json
import sys
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

here = Path(__file__).resolve().parent
root = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(here / "models"))
from textures import WORN

GROUND = json.loads((here / "materials/ground.json").read_text())
SURFACES = {look["from"] for look in GROUND.values()} | {worn[0] for worn in WORN.values()}
MODELS = [
    "celandine_01", "dead_tree_trunk_02", "dry_branches_medium_01", "fern_02", "grass_medium_02", "nettle_plant",
    "rock_moss_set_01", "rock_moss_set_02", "shrub_sorrel_01", "stone_fire_pit", "tree_stump_01",
    "Lantern_01", "wooden_barrels_01", "wooden_bucket_01", "wooden_crate_01", "wooden_lantern_01",
]
SKY = "scythian_tombs_puresky"
PICTURES = {"Diffuse": "color", "nor_gl": "normal", "Rough": "rough", "AO": "ao", "Displacement": "height"}


def read(url):
    if not url.startswith(("https://api.polyhaven.com/", "https://dl.polyhaven.org/")):
        raise ValueError(f"not from Poly Haven: {url}")
    return urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "asset-fetch/1.0"}), timeout=90).read()


def files(kind, name):
    listed = json.loads(read(f"https://api.polyhaven.com/files/{name}"))
    if kind == "sky":
        yield listed["hdri"]["4k"]["hdr"]["url"], root / "sky.hdr"
    elif kind == "tex":
        for given, called in PICTURES.items():
            kinds = listed.get(given, {}).get("2k", {})
            if kinds:
                url = (kinds.get("jpg") or kinds["png"])["url"]
                yield url, root / "tex" / name / f"{called}{Path(url).suffix}"
    else:
        folder = root / "model" / name
        whole = listed["gltf"]["2k"]["gltf"]
        yield whole["url"], folder / f"{name}.gltf"
        for path, part in whole["include"].items():
            yield part["url"], folder / path
        if "Alpha" in listed:
            url = listed["Alpha"]["1k"]["png"]["url"]
            yield url, folder / "textures" / url.rsplit("/", 1)[1]


def keep(job):
    url, out = job
    if root not in out.resolve().parents:
        raise ValueError(f"outside {root}: {out}")
    if out.exists():
        return
    out.parent.mkdir(parents=True, exist_ok=True)
    partial = out.with_name(out.name + ".part")
    partial.write_bytes(read(url))
    partial.rename(out)


if __name__ == "__main__":
    wanted = [("tex", name) for name in sorted(SURFACES)] + [("model", name) for name in MODELS] + [("sky", SKY)]
    with ThreadPoolExecutor(8) as pool:
        jobs = [job for found in pool.map(lambda one: list(files(*one)), wanted) for job in found]
        list(pool.map(keep, jobs))
    print(f"{len(jobs)} files of {len(wanted)} scans in {root}")
