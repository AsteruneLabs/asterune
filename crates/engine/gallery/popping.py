#!/usr/bin/env python3
"""    python3 crates/engine/gallery/popping.py [views] [--bin gallery ...]
    python3 crates/engine/gallery/popping.py shore,meadow --bin before after

How much levels of detail and shadows show as they change. Every view of the
terrain showcase is drawn twice with the camera still: once as it is, and
once while the levels are chosen for an eye that walks on
(`ASTERUNE_LOD_WALK`). Wind, water and clouds are the same in both, so what
differs between the two runs is levels of detail alone, and how it differs
from one moment to the next is what pops. Needs numpy and Pillow, and a
release build of the gallery example.

Per view, over blocks of 8x8 pixels, in 8-bit steps of luma:

- pop: the change a block makes in a tenth of a second, at the 99.9th
  percentile of all blocks and moments, and the worst single moment's.
- seen: how many blocks a second change by more than 3 steps in that time.
- drift: how far the last picture is from the first, on average: what a
  gradual change adds up to, which no blending removes.

Captures go to target/popping/<build>/<view>/, with `worst.png`: the moment
that pops the most, before, after and the change between them.
"""

import argparse
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor

import numpy as np
from PIL import Image

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
OUT = os.environ.get("POPPING_OUT", os.path.join(ROOT, "target/popping"))
SETTINGS = os.path.join(OUT, "settings.json")
PLACE = "engine/dev/places/showcase/terrain-showcase"
WIDTH, HEIGHT, BLOCK = 1280, 720, 8
START, LENGTH, STEP = 900, 240, 6
SEEN = 3.0

VIEWS = {
    "shore": ("26,2.6,14", "40,4,-20", "1.9,0,-4.6"),
    "valley": ("90,20,40", "-50,50,-280", "-2,0,-4.6"),
    "meadow": ("52,12.5,-50", "20,11,-84", "-3.4,0,-3.6"),
    "bridge": ("-50,11.5,-80", "-72,14,-140", "-1.7,0,-4.7"),
    "falls": ("-64,19,-196", "-54,38,-276", "0.6,0,-4.9"),
    "woods": ("-70,17,-120", "-120,30,-190", "-2.9,0,-4.1"),
}


def capture(binary, view, walking, directory):
    os.makedirs(directory, exist_ok=True)
    eye, target, walk = VIEWS[view]
    environment = {k: v for k, v in os.environ.items() if not k.startswith("ASTERUNE_")}
    environment.update(
        ASTERUNE_GALLERY_SCENE=PLACE,
        ASTERUNE_HEADLESS="1",
        ASTERUNE_RESOLUTION=f"{WIDTH}x{HEIGHT}",
        ASTERUNE_FIXED_TIMESTEP="0.016666668",
        ASTERUNE_SETTINGS_PATH=SETTINGS,
        ASTERUNE_ANTI_ALIASING="taa",
        ASTERUNE_WORLD_VARIANTS="sync",
        ASTERUNE_CAPTURE_PATH=os.path.join(directory, "f.png"),
        ASTERUNE_CAPTURE_FRAMES=f"{START}-{START + LENGTH}/{STEP}",
        ASTERUNE_CAPTURE_VIEW=f"{eye}:{target}",
        ASTERUNE_CAPTURE_HIDE_UI="1",
        ASTERUNE_CAPTURE_HIDE_AVATAR="1",
        ASTERUNE_MATERIAL_LIBRARY=os.path.join(ROOT, "engine/content/materials"),
    )
    if walking:
        environment["ASTERUNE_LOD_WALK"] = f"{walk}:{START / 60}"
    with open(os.path.join(directory, "log.txt"), "w") as log:
        subprocess.run([binary], cwd=ROOT, env=environment, stdout=log, stderr=log, check=True)
    names = sorted(n for n in os.listdir(directory) if n.startswith("f.0"))
    return [os.path.join(directory, name) for name in names]


def luma(path):
    colour = np.asarray(Image.open(path).convert("RGB"), dtype=np.float32)
    return colour @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)


def blocks(image):
    h, w = image.shape
    return image.reshape(h // BLOCK, BLOCK, w // BLOCK, BLOCK).mean(axis=(1, 3))


def measure(binary, view, directory):
    with ThreadPoolExecutor(2) as runs:
        still = runs.submit(capture, binary, view, False, os.path.join(directory, "still"))
        walk = runs.submit(capture, binary, view, True, os.path.join(directory, "walk"))
        still, walk = still.result(), walk.result()
    apart = np.array([blocks(luma(b) - luma(a)) for a, b in zip(still, walk)])
    change = np.abs(np.diff(apart, axis=0))
    worst = int(np.argmax((change > SEEN).sum(axis=(1, 2)) + change.max(axis=(1, 2)) / 1000))
    before, after = (Image.open(walk[at]).convert("RGB") for at in (worst, worst + 1))
    map_ = np.clip(change[worst] * 20, 0, 255).astype(np.uint8)
    map_ = Image.fromarray(map_).resize((WIDTH, HEIGHT), Image.NEAREST).convert("RGB")
    sheet = Image.new("RGB", (WIDTH * 2, HEIGHT * 2))
    whole = np.clip(np.abs(change).max(axis=0) * 20, 0, 255).astype(np.uint8)
    whole = Image.fromarray(whole).resize((WIDTH, HEIGHT), Image.NEAREST).convert("RGB")
    for picture, at in ((before, (0, 0)), (after, (WIDTH, 0)), (map_, (0, HEIGHT)), (whole, (WIDTH, HEIGHT))):
        sheet.paste(picture, at)
    sheet.save(os.path.join(directory, "worst.png"))
    np.save(os.path.join(directory, "apart.npy"), apart.astype(np.float16))
    return (
        np.percentile(change, 99.9),
        change.max(),
        (change > SEEN).sum() / (LENGTH / 60),
        np.abs(apart[-1] - apart[0]).mean(),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[1])
    parser.add_argument("views", nargs="?", default=",".join(VIEWS))
    parser.add_argument("--bin", nargs="+", default=[os.path.join(ROOT, "target/release/examples/gallery")])
    arguments = parser.parse_args()
    if len({os.path.basename(binary) for binary in arguments.bin}) < len(arguments.bin):
        parser.error("builds are told apart by file name: give each its own")
    print(f"{'view':8} {'build':12} {'pop':>7} {'worst':>7} {'seen/s':>8} {'drift':>7}")
    os.makedirs(OUT, exist_ok=True)
    with open(SETTINGS, "w") as file:
        file.write('{"quality":"%s"}' % os.environ.get("POPPING_QUALITY", "ultra"))
    jobs = [(view, binary) for view in arguments.views.split(",") for binary in arguments.bin]

    def run(job):
        view, binary = job
        return measure(os.path.abspath(binary), view, os.path.join(OUT, os.path.basename(binary), view))

    with ThreadPoolExecutor(int(os.environ.get("POPPING_JOBS", "2"))) as pool:
        for (view, binary), row in zip(jobs, pool.map(run, jobs)):
            build = os.path.basename(binary)
            print(f"{view:8} {build:12} {row[0]:7.2f} {row[1]:7.1f} {row[2]:8.0f} {row[3]:7.2f}", flush=True)


if __name__ == "__main__":
    main()
