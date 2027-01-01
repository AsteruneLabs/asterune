#!/usr/bin/env python3
"""Makes the picture of the high clouds (`Clouds.HighImage`) of a photographed sky.

highclouds.py <sky.hdr> <out.jpg> [degrees to turn it]

White is cloud, black is clear sky. Cloud is grey where clear sky is blue, so
it is told by its color, against the clear sky's at the same height.
"""
import sys

import numpy as np
from PIL import Image, ImageFilter


def read_hdr(path):
    data = open(path, "rb").read()
    at = data.index(b"\n\n") + 2
    end = data.index(b"\n", at)
    _, height, _, width = data[at:end].split()
    height, width = int(height), int(width)
    raw = np.frombuffer(data, np.uint8, offset=end + 1)
    out = np.empty((height, width, 4), np.uint8)
    at = 0
    for y in range(height):
        assert raw[at] == 2 and raw[at + 1] == 2, "only new-style run lengths"
        at += 4
        for channel in range(4):
            x = 0
            while x < width:
                count = int(raw[at])
                if count > 128:
                    out[y, x : x + count - 128, channel] = raw[at + 1]
                    x, at = x + count - 128, at + 2
                else:
                    out[y, x : x + count, channel] = raw[at + 1 : at + 1 + count]
                    x, at = x + count, at + 1 + count
    return out[..., :3].astype("f4") * np.exp2(out[..., 3:].astype("f4") - 136)


def smooth(low, high, value):
    part = np.clip((value - low) / (high - low), 0, 1)
    return part * part * (3 - 2 * part)


def blurred(values, radius):
    """Wrapped round the horizon."""
    wide = np.concatenate([values[:, -4 * radius :], values, values[:, : 4 * radius]], 1)
    picture = Image.fromarray((np.clip(wide, 0, 1) * 255).astype("u1"))
    return np.asarray(picture.filter(ImageFilter.GaussianBlur(radius)), "f4")[:, 4 * radius : -4 * radius] / 255


def main():
    sky = read_hdr(sys.argv[1])
    height, width, _ = sky.shape
    turn = float(sys.argv[3]) if len(sys.argv) > 3 else 0.0
    grey = np.clip(sky[..., 0] / np.maximum(sky[..., 2], 1e-6), 0, 1.4) / 1.4
    clear = np.percentile(grey[: height // 2], 4, axis=1)
    clear = np.convolve(np.pad(clear, 40, "edge"), np.ones(81) / 81, "valid")
    ratio = np.ones_like(grey)
    ratio[: height // 2] = clear[:, None]
    glare = blurred(np.minimum(sky.mean(2) / np.percentile(sky.mean(2)[: height // 2], 99.7), 1), 60)
    ratio = ratio + 0.35 * glare * (1 - ratio)
    cover = 0.92 * smooth(0.06, 1.25, (grey - ratio) / np.maximum(0.74 - ratio, 0.08))
    fine = grey - blurred(grey, 12)
    cover = np.clip(cover + 1.6 * fine * smooth(0.02, 0.4, cover), 0, 1)
    up = 90 - (np.arange(height) + 0.5) / height * 180
    cover *= smooth(1.5, 9, up)[:, None]
    cover = np.roll(cover, int(turn / 360 * width), 1)
    Image.fromarray((cover * 255).astype("u1")).save(sys.argv[2], quality=88)
    print(sys.argv[2], cover[: height // 2].mean().round(3))


main()
