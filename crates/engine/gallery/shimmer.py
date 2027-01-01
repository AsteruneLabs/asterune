#!/usr/bin/env python3
"""    python3 crates/engine/gallery/shimmer.py [motions] [methods]
    python3 crates/engine/gallery/shimmer.py strafe,dolly taa,msaa,off

Draws `scenes/shimmer.astra` for 41 frames of each camera motion (`still`,
`strafe`, `pan`, `dolly`, `fast`; all by default) under each method, and a
reference without anti-aliasing at three times the resolution, averaged down
in linear light. Needs numpy and Pillow, and a release build of the gallery
example. The reference's window is 2880x1620: on a smaller desktop, run a
virtual compositor (`kwin_wayland --virtual --socket shimmer --width 4000
--height 2400 &`) and set WAYLAND_DISPLAY=shimmer.

Per run, in thousandths of the luma range:

- flicker: the mean size of the frame-to-frame second difference of the
  picture's error from the reference, which is blurred to the run's own
  softness first (so a steady blur is not counted as flicker): what moves
  back and forth rather than along. `ground` is the same for the lower half
  of the picture, the textured strips; the upper half holds the sky, whose
  clouds the reference draws in more detail.
- sharp: the mean horizontal step between neighbouring pixels, beside the
  reference's.

Captures go to target/shimmer/; references are kept and drawn again only
when missing (delete them after a change that alters the picture itself).
"""

import os
import subprocess
import sys

import numpy as np
from PIL import Image

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
BIN = os.environ.get("GALLERY_BIN", os.path.join(ROOT, "target/release/examples/gallery"))
OUT = os.path.join(ROOT, "target/shimmer")
SCENE = "crates/engine/gallery/scenes/shimmer.astra"
FRAMES = (60, 100)
WIDTH, HEIGHT, SCALE = 960, 540, 3


def capture(motion, method, scale, directory):
    os.makedirs(directory, exist_ok=True)
    settings = os.path.join(OUT, "ultra.json")
    with open(settings, "w") as file:
        file.write('{"quality":"ultra"}')
    environment = dict(
        os.environ,
        ASTERUNE_GALLERY_SCENE=SCENE,
        ASTERUNE_GALLERY_ARGUMENT=motion,
        ASTERUNE_HEADLESS="1",
        ASTERUNE_RESOLUTION=f"{WIDTH * scale}x{HEIGHT * scale}",
        ASTERUNE_FIXED_TIMESTEP="0.016666668",
        ASTERUNE_SETTINGS_PATH=settings,
        ASTERUNE_ANTI_ALIASING=method,
        ASTERUNE_CAPTURE_PATH=os.path.join(directory, "f.png"),
        ASTERUNE_CAPTURE_FRAMES=f"{FRAMES[0]}-{FRAMES[1]}",
        ASTERUNE_CAPTURE_HIDE_UI="1",
        ASTERUNE_CAPTURE_HIDE_AVATAR="1",
    )
    with open(os.path.join(directory, "log.txt"), "w") as log:
        subprocess.run([BIN], cwd=ROOT, env=environment, stdout=log, stderr=log, check=True)
    names = sorted(n for n in os.listdir(directory) if n.startswith("f.0"))
    frames = []
    for name in names:
        path = os.path.join(directory, name)
        colour = np.asarray(Image.open(path).convert("RGB"), dtype=np.float32) / 255
        if scale > 1:
            linear = np.where(colour <= 0.04045, colour / 12.92, ((colour + 0.055) / 1.055) ** 2.4)
            h, w, _ = linear.shape
            linear = linear.reshape(h // scale, scale, w // scale, scale, 3).mean(axis=(1, 3))
            colour = np.where(
                linear <= 0.0031308, linear * 12.92, 1.055 * np.clip(linear, 0, 1) ** (1 / 2.4) - 0.055
            )
        frames.append(colour @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32))
        os.remove(path)
    luma = np.array(frames, dtype=np.float32)
    np.save(os.path.join(directory, "luma.npy"), luma.astype(np.float16))
    return luma


def gauss(image, sigma):
    out = image
    for axis, s in ((-1, sigma[0]), (-2, sigma[1])):
        if s <= 0:
            continue
        radius = int(np.ceil(3 * s))
        x = np.arange(-radius, radius + 1)
        kernel = np.exp(-x * x / (2 * s * s))
        kernel /= kernel.sum()
        pad = [(0, 0)] * out.ndim
        pad[axis] = (radius, radius)
        padded = np.pad(out, pad, mode="edge")
        acc = np.zeros_like(out)
        for i, weight in enumerate(kernel):
            index = [slice(None)] * out.ndim
            index[axis] = slice(i, i + out.shape[axis])
            acc += weight * padded[tuple(index)]
        out = acc
    return out


def measure(run, reference):
    n = min(len(run), len(reference))
    run, reference = run[:n], reference[:n]
    sample = slice(0, n, max(1, n // 6))
    sigmas = [(a, b) for a in (0, 0.35, 0.5, 0.65, 0.8, 1.0) for b in (0, 0.35, 0.5, 0.65, 0.8, 1.0)]
    sigma = min(sigmas, key=lambda s: np.abs(run[sample] - gauss(reference[sample], s)).mean())
    error = run - gauss(reference, sigma)
    second = np.abs(error[2:] - 2 * error[1:-1] + error[:-2])
    sharp = lambda luma: np.abs(np.diff(luma, axis=2)).mean() * 1000
    return second.mean() * 1000, second[:, HEIGHT // 2 :].mean() * 1000, sharp(run), sharp(reference)


def main():
    motions = (sys.argv[1] if len(sys.argv) > 1 else "still,strafe,pan,dolly,fast").split(",")
    methods = (sys.argv[2] if len(sys.argv) > 2 else "taa,msaa_taa,smaa_t2x,msaa,smaa,fxaa,off").split(",")
    print(f"{'motion':8} {'method':10} {'flicker':>8} {'ground':>8} {'sharp':>14}")
    for motion in motions:
        reference_path = os.path.join(OUT, "reference", motion, "luma.npy")
        if os.path.exists(reference_path):
            reference = np.load(reference_path).astype(np.float32)
        else:
            reference = capture(motion, "off", SCALE, os.path.dirname(reference_path))
        for method in methods:
            run = capture(motion, method, 1, os.path.join(OUT, motion, method))
            flicker, ground, sharp, reference_sharp = measure(run, reference)
            print(f"{motion:8} {method:10} {flicker:8.2f} {ground:8.2f} {sharp:7.2f}/{reference_sharp:5.2f}")


if __name__ == "__main__":
    main()
