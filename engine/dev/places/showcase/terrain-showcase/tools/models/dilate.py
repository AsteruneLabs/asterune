"""Readies the baked sprays for the models: dilate.py <baked> <out>.

The needles' colour runs out over what is see-through, so no edge of a card is
drawn in the colour of nothing.
"""
import sys
import numpy as np
from PIL import Image

baked, out = sys.argv[1], sys.argv[2]
Image.open(f"{baked}/spray-normal.png").convert("RGB").resize((1024, 1024), Image.LANCZOS).save(
    f"{out}/spray-normal.png", optimize=True
)
image = Image.open(f"{baked}/spray-color.png").convert("RGBA")
pixels = np.asarray(image, np.float32) / 255
colour, alpha = pixels[..., :3], pixels[..., 3:]
levels = [(colour * alpha, alpha)]
while levels[-1][0].shape[0] > 1:
    c, a = levels[-1]
    half = lambda v: (v[::2, ::2] + v[1::2, ::2] + v[::2, 1::2] + v[1::2, 1::2]) / 4
    levels.append((half(c), half(a)))
below = levels[-1][0] / np.maximum(levels[-1][1], 1e-6)
for c, a in reversed(levels[:-1]):
    below = np.repeat(np.repeat(below, 2, 0), 2, 1)
    known = np.clip(a * 4, 0, 1)
    below = c / np.maximum(a, 1e-6) * known + below * (1 - known)
made = np.concatenate([np.where(alpha > 0.5, colour, below), alpha], -1)
Image.fromarray((np.clip(made, 0, 1) * 255 + 0.5).astype(np.uint8)).save(f"{out}/spray-color.png", optimize=True)
