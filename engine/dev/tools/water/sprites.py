#!/usr/bin/env python3
"""Draws what water throws up (`assets/textures/particles/{spray,drops}.png`).

    python3 dev/tools/water/sprites.py            # from engine

`spray` is a torn white wisp, for the haze a fall raises. `drops` is a handful
of drops caught together, so that one particle is many. Needs numpy and Pillow.
"""

import pathlib

import numpy as np
from PIL import Image

OUT = pathlib.Path(__file__).resolve().parents[3] / "assets/textures/particles"


def smooth(t):
    t = np.clip(t, 0, 1)
    return t * t * (3 - 2 * t)


def noise(rng, side, coarsest, fall):
    """Noise from 0 to 1 with nothing longer than a `coarsest`-th of the side,
    each octave `fall` times as strong as the one before."""
    spectrum = np.fft.fft2(rng.standard_normal((side, side)))
    far = np.hypot(*np.meshgrid(np.fft.fftfreq(side, 1 / side), np.fft.fftfreq(side, 1 / side)))
    spectrum *= np.maximum(far, coarsest) ** (np.log2(fall) - 1) * (far >= coarsest * 0.5)
    field = np.fft.ifft2(spectrum).real
    return smooth(field / np.std(field) / 5 + 0.5)


def save(name, light, alpha):
    white = np.clip(light, 0, 1) * 255
    pixels = np.stack([white, white, white, np.clip(alpha, 0, 1) * 255], -1)
    Image.fromarray(pixels.round().astype(np.uint8), "RGBA").save(OUT / f"{name}.png", optimize=True)


def spray(rng, side=256):
    y, x = np.mgrid[0:side, 0:side] / (side / 2) - 1
    x = x + (noise(rng, side, 2, 0.45) - 0.5) * 0.8
    y = y + (noise(rng, side, 2, 0.45) - 0.5) * 0.8
    torn = noise(rng, side, 4, 0.62)
    alpha = smooth(1 - np.hypot(x, y) / 0.8) * smooth(torn * 1.5 - 0.15)
    rows, columns = np.mgrid[0:side, 0:side]
    edge = np.minimum(np.minimum(rows, columns), side - 1 - np.maximum(rows, columns))
    save("spray", 0.84 + 0.16 * torn, alpha * smooth(edge / 20) * 0.95)


def drops(rng, side=128, fine=4):
    """Drawn `fine` times as large and brought down, for clean edges."""
    wide = side * fine
    y, x = np.mgrid[0:wide, 0:wide] / (wide / 2) - 1
    alpha = np.zeros((wide, wide))
    light = np.full((wide, wide), 0.9)
    for _ in range(64):
        away, bearing = 0.86 * rng.random() ** 0.9, rng.random() * 2 * np.pi
        cx, cy = away * np.cos(bearing), away * np.sin(bearing)
        radius = 0.012 + 0.055 * rng.random() ** 3.2
        stretch = 1 + rng.random() * 1.1
        dx, dy = (x - cx) / radius, (y - cy) / (radius * stretch)
        inside = np.hypot(dx, dy)
        drop = smooth((1.12 - inside) / 0.4)
        shade = 0.7 + 0.3 * smooth(inside) + 0.5 * smooth(1 - np.hypot(dx + 0.3, dy + 0.35) / 0.5)
        light = np.where(drop > alpha, shade, light)
        alpha = np.maximum(alpha, drop * (0.6 + 0.4 * rng.random()))
    small = lambda picture: picture.reshape(side, fine, side, fine).mean((1, 3))
    save("drops", small(light), small(alpha))


def main():
    spray(np.random.default_rng(5))
    drops(np.random.default_rng(9))


if __name__ == "__main__":
    main()
