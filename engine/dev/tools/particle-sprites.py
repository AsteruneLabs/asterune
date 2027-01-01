#!/usr/bin/env python3
"""Makes the bundled particle sprites from two CC0 packs by Kenney (kenney.nl).

    engine/dev/tools/particle-sprites.py <particle pack> <smoke particles>

Each argument is an unpacked archive:

- https://opengameart.org/content/particle-pack-80-sprites
- https://opengameart.org/content/smoke-particle-assets

Needs numpy and Pillow. `spray` and `drops` come from `water/sprites.py`.
"""

import sys
from pathlib import Path

import numpy as np
from PIL import Image

OUT = Path(__file__).resolve().parents[2] / "assets/textures/particles"
SIDE = 256


def smooth(t):
    t = np.clip(t, 0, 1)
    return t * t * (3 - 2 * t)


def light(path, side=SIDE):
    """The pack's sprites are white light on opaque black."""
    picture = Image.open(path).convert("RGBA")
    black = Image.new("RGBA", picture.size, (0, 0, 0, 255))
    flat = Image.alpha_composite(black, picture).convert("L")
    return np.asarray(flat.resize((side, side), Image.LANCZOS), dtype=float) / 255


def save(name, rgb, alpha):
    rgb = np.broadcast_to(np.asarray(rgb, dtype=float), (*alpha.shape, 3))
    pixels = np.dstack([rgb, alpha])
    pixels = (np.clip(pixels, 0, 1) * 255).round().astype(np.uint8)
    Image.fromarray(pixels, "RGBA").save(OUT / f"{name}.png", optimize=True)


def blast(path):
    picture = Image.open(path).convert("RGBA")
    picture = picture.crop(picture.getchannel("A").point(lambda a: 255 * (a > 8)).getbbox())
    picture.thumbnail((SIDE - 16, SIDE - 16), Image.LANCZOS)
    square = Image.new("RGBA", (SIDE, SIDE), (255, 240, 200, 0))
    square.paste(picture, ((SIDE - picture.width) // 2, (SIDE - picture.height) // 2))
    pixels = np.asarray(square, dtype=float) / 255
    rgb = pixels[..., :3]
    return rgb + (rgb.max(-1, keepdims=True) - rgb) * 0.45, pixels[..., 3] * 0.9


def star(particles):
    """A star full enough to still read when it is a few pixels across."""
    wide = light(particles / "star_07.png", 160)[16:144, 16:144]
    y, x = np.mgrid[0:128, 0:128] / 64 - 1
    away = np.hypot(x, y)
    rays = np.clip(wide * 1.15, 0, 1) ** 0.42 * smooth((1 - away) / 0.45)
    return np.maximum(rays, smooth(1 - away / 0.5))


def grey(puff):
    return (0.5 + 0.5 * smooth(puff * 1.3))[..., None]


def sample(field, x, y):
    side = field.shape[0]
    x, y = np.clip(x, 0, side - 1.001), np.clip(y, 0, side - 1.001)
    x0, y0 = x.astype(int), y.astype(int)
    fx, fy = x - x0, y - y0
    top = field[y0, x0] * (1 - fx) + field[y0, x0 + 1] * fx
    low = field[y0 + 1, x0] * (1 - fx) + field[y0 + 1, x0 + 1] * fx
    return top * (1 - fy) + low * fy


def flipbook(puff, grid=4, cell=128):
    """One puff that swells, turns and wears thin over sixteen frames."""
    frames = grid * grid
    sheet_rgb = np.ones((grid * cell, grid * cell, 3))
    sheet_alpha = np.zeros((grid * cell, grid * cell))
    y, x = np.mgrid[0:cell, 0:cell] / (cell / 2) - 1
    edge = smooth((1 - np.hypot(x, y)) / 0.12)
    for frame in range(frames):
        t = frame / (frames - 1)
        scale = 0.6 + 0.35 * t**0.6
        turn = 0.5 * t + 0.35 * t * np.hypot(x, y)
        u = (x * np.cos(turn) - y * np.sin(turn)) / scale
        v = (x * np.sin(turn) + y * np.cos(turn)) / scale
        u, v = u + 0.1 * t * np.sin(5 * v + 2 * t), v + 0.1 * t * np.sin(4 * u - 3 * t)
        half = puff.shape[0] / 2
        inside = (np.abs(u) < 1) & (np.abs(v) < 1)
        field = sample(puff, (u + 1) * half, (v + 1) * half) * inside
        worn = smooth((field - 0.3 * t) * (1.9 - 0.5 * t))
        row, column = divmod(frame, grid)
        cells = np.s_[row * cell : (row + 1) * cell, column * cell : (column + 1) * cell]
        sheet_rgb[cells] = grey(field)
        sheet_alpha[cells] = worn * edge * (1 - 0.45 * t)
    return sheet_rgb, sheet_alpha


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    particles, smoke = (Path(argument) / "PNG" for argument in sys.argv[1:])
    puff = light(particles / "smoke_04.png")
    save("fire", 1, smooth(light(particles / "flame_02.png") * 1.5) * 0.9)
    save("smoke", grey(puff), smooth(puff * 1.5) * 0.85)
    save("smoke-flipbook", *flipbook(puff))
    save("sparkles", 1, star(particles))
    save("glow", 1, light(particles / "circle_05.png", 128))
    save("explosion", *blast(smoke / "Flash" / "flash04.png"))


if __name__ == "__main__":
    main()
