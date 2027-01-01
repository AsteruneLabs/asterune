#!/usr/bin/env python3
"""Makes the pictures the homestead's models wear, of CC0 scans from Poly Haven.

textures.py <folder of scans> <out folder>
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

sys.path.insert(0, str(Path(__file__).parent.parent))
from materials import graded, picture

SIDE = 1024
WORN = {
    "timber": ("rough_wood", dict(saturation=0.95, tint=[1.2, 0.95, 0.7], level=0.07, contrast=1.05), 1.0),
    "driftwood": ("rough_wood", dict(saturation=0.45, tint=[1.0, 0.99, 0.96], level=0.2, contrast=1.0), 1.0),
    "painted": ("wood_planks_grey", dict(saturation=0.0, tint=[1.62, 0.56, 0.4], level=0.05, contrast=0.95), 0.85),
    "boards": ("wood_planks_grey", dict(saturation=0.35, tint=[1.06, 1.0, 0.92], level=0.17, contrast=0.95), 1.0),
    "masonry": ("mossy_rock", dict(saturation=0.5, tint=[0.98, 1.0, 1.0], level=0.17, contrast=1.05), 1.0),
    "iron": ("metal_plate_02", dict(saturation=0.55, tint=[1.0, 0.97, 0.95], level=0.045, contrast=1.1), 0.8),
    "birchbark": ("sakura_bark", dict(saturation=0.35, tint=[1.0, 0.98, 0.94], level=0.33, contrast=1.2), 1.0),
    "sod": ("forrest_ground_01", dict(saturation=0.85, tint=[0.86, 1.0, 0.74], level=0.12, contrast=1.05), 1.0),
}


def save(image, path, quality=88):
    image.save(path, quality=quality, subsampling=0)


def packed(ao, rough, metal):
    return Image.merge("RGB", (ao, rough, metal))


def noise(rng, cells, side):
    small = rng.random((cells, cells)).astype("f4")
    tiled = np.tile(small, (3, 3))
    big = Image.fromarray(tiled).resize((side * 3, side * 3), Image.BICUBIC)
    return np.asarray(big)[side : 2 * side, side : 2 * side]


def normals(height, strength):
    dx = (np.roll(height, -1, 1) - np.roll(height, 1, 1)) * strength
    dy = (np.roll(height, -1, 0) - np.roll(height, 1, 0)) * strength
    out = np.dstack([-dx, dy, np.ones_like(height)])
    out /= np.linalg.norm(out, axis=2, keepdims=True)
    return Image.fromarray(((out * 0.5 + 0.5) * 255).astype("u1"))


def end_grain(out):
    """The sawn end of a log: rings, checks run in from the bark, and weather."""
    side = 512
    rng = np.random.default_rng(4)
    y, x = np.mgrid[0:side, 0:side] / side * 2 - 1
    far, turn = np.hypot(x + 0.05, y - 0.03), np.arctan2(y, x)
    wander = (noise(rng, 5, side) - 0.5) * 0.12 + (noise(rng, 11, side) - 0.5) * 0.04
    rings = 0.5 + 0.5 * np.sin(np.maximum(far + wander, 0) ** 0.85 * 120)
    checks = np.zeros_like(far)
    for _ in range(9):
        at, reach, wide = rng.uniform(-np.pi, np.pi), rng.uniform(0.1, 0.65), rng.uniform(0.01, 0.028)
        off = np.abs(np.angle(np.exp(1j * (turn - at + wander * 1.4)))) * far
        checks = np.maximum(checks, np.clip(1 - off / (wide * np.clip((far - reach) * 1.6, 1e-3, 1)), 0, 1) * (far > reach))
    grain = noise(rng, 90, side)
    light = 0.115 + 0.035 * rings + 0.05 * (grain - 0.5) - 0.05 * np.clip(far - 0.55, 0, 1)
    light = light * (1 - 0.85 * checks) * (0.8 + 0.4 * noise(rng, 6, side))
    colour = np.clip(light[..., None] * np.array([1.2, 0.96, 0.7]), 0, 1) ** (1 / 2.2)
    save(Image.fromarray((colour * 255).astype("u1")), out / "endgrain-color.jpg")
    save(normals(rings * 0.35 - checks * 2.2 + grain * 0.25, 1.3), out / "endgrain-normal.jpg")
    flat = lambda value: Image.fromarray((np.clip(value, 0, 1) * 255).astype("u1"))
    save(packed(flat(1 - 0.7 * checks), flat(np.full_like(far, 0.88)), flat(far * 0)), out / "endgrain-orm.jpg")


def window(out):
    """What is seen through a pane: curtains to its sides, a lamplit room."""
    side = 512
    rng = np.random.default_rng(8)
    y, x = np.mgrid[0:side, 0:side] / side
    room = np.dstack([0.055 + 0.0 * x, 0.036 + 0.0 * x, 0.022 + 0.0 * x])
    lamp = np.exp(-(((x - 0.58) / 0.16) ** 2 + ((y - 0.52) / 0.16) ** 2))[..., None]
    room = room + lamp * np.array([0.95, 0.52, 0.2]) * 0.5
    room = room + (np.exp(-(((x - 0.58) / 0.05) ** 2 + ((y - 0.6) / 0.045) ** 2)))[..., None] * np.array([1.0, 0.7, 0.36]) * 0.9
    gather = 0.21 + 0.13 * np.clip((y - 0.1) * 1.3, 0, 0.6) ** 2 * np.where(y < 0.62, 1, 0.55)
    folds = 0.62 + 0.38 * np.sin(np.minimum(x, 1 - x) * 135 + noise(rng, 5, side) * 2.4)
    cloth = (folds * (0.55 + 0.25 * y))[..., None] * np.array([0.36, 0.3, 0.21])
    edge = np.clip((gather - np.minimum(x, 1 - x)) / 0.012, 0, 1)[..., None]
    seen = room * (1 - edge) + cloth * edge
    save(Image.fromarray((np.clip(seen, 0, 1) ** (1 / 2.2) * 255).astype("u1")).filter(ImageFilter.GaussianBlur(1.2)), out / "window-color.jpg")


def lamplight(out):
    """What shows through a lantern's pane: a candle, and its light on the glass."""
    side = 256
    y, x = np.mgrid[0:side, 0:side] / side
    glow = np.exp(-(((x - 0.5) / 0.5) ** 2 + ((y - 0.52) / 0.42) ** 2))
    flame = np.exp(-(((x - 0.5) / 0.085) ** 2 + ((y - 0.5) / np.where(y < 0.5, 0.15, 0.06)) ** 2))
    candle = ((np.abs(x - 0.5) < 0.16) & (y > 0.6)) * np.clip(1.25 - y, 0, 1)
    seen = glow[..., None] * np.array([0.42, 0.17, 0.045]) + candle[..., None] * np.array([0.3, 0.17, 0.075]) + flame[..., None] * np.array([1.0, 0.72, 0.36])
    save(Image.fromarray((np.clip(seen, 0, 1) ** (1 / 2.2) * 255).astype("u1")), out / "lamplight-color.jpg")


BLADES = (
    ("fresh", 24, (0.105, 0.115, 0.040), (0.085, 0.165, 0.026), (0.135, 0.205, 0.045)),
    ("deep", 16, (0.080, 0.085, 0.032), (0.048, 0.105, 0.020), (0.080, 0.145, 0.030)),
    ("straw", 14, (0.150, 0.125, 0.055), (0.290, 0.245, 0.110), (0.400, 0.340, 0.180)),
    ("reed", 8, (0.130, 0.110, 0.045), (0.110, 0.160, 0.040), (0.200, 0.200, 0.080)),
    ("cattail", 2, (0.075, 0.034, 0.016), (0.100, 0.046, 0.021), (0.085, 0.040, 0.020)),
)


def blades(out):
    wide, tall = 8, 128
    rng = np.random.default_rng(12)
    v = np.linspace(0, 1, tall)[:, None, None]
    across = np.abs(np.linspace(-1, 1, wide))[None, :, None]
    columns = []
    for _, count, foot, middle, tip in BLADES:
        for _ in range(count):
            foot_, middle_, tip_ = (np.array(c) * rng.uniform(0.78, 1.24) * rng.normal(1, 0.06, 3) for c in (foot, middle, tip))
            light = np.where(v < 0.4, foot_ + (middle_ - foot_) * v / 0.4, middle_ + (tip_ - middle_) * (v - 0.4) / 0.6)
            dead = rng.uniform(0.6, 0.95) if rng.random() < 0.35 else 2.0
            part = np.clip((v - dead) / 0.08, 0, 1)
            light = light * (1 - part) + np.array([0.30, 0.22, 0.10]) * part
            light = light * (0.88 + 0.24 * across) * rng.uniform(0.94, 1.06, (tall, wide, 1))
            columns.append(light)
    picture_ = np.concatenate(columns, 1)[::-1]
    Image.fromarray((np.clip(picture_, 0, 1) ** (1 / 2.2) * 255).astype("u1")).save(out / "blades-color.png")


def main():
    scans, out = Path(sys.argv[1]), Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for name, (scan, look, rough) in WORN.items():
        folder = scans / scan
        save(graded(picture(folder, "color", "RGB"), look), out / f"{name}-color.jpg")
        save(picture(folder, "normal", "RGB"), out / f"{name}-normal.jpg", 90)
        worn = picture(folder, "rough", "L").point(lambda value: min(int(value * rough), 255))
        metal = Image.new("L", worn.size, 160 if name == "iron" else 0)
        save(packed(picture(folder, "ao", "L"), worn, metal), out / f"{name}-orm.jpg", 85)
    end_grain(out)
    window(out)
    lamplight(out)
    blades(out)


if __name__ == "__main__":
    main()
