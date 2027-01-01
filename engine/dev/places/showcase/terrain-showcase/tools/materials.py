#!/usr/bin/env python3
"""Makes the place's materials of CC0 scans from Poly Haven: assets/Materials.

materials.py <folder of scans> <this project>

A scan is a folder with color, normal, rough, ao and height pictures. Each is
graded to one light and one season: scans come from many places.
"""
import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image

SIDE = 1024
LUMA = np.array([0.2126, 0.7152, 0.0722])


def picture(folder, name, mode):
    found = next(folder.glob(f"{name}.*"), None)
    if not found:
        return None
    with Image.open(found) as image:
        if mode == "L" and image.mode.startswith("I"):
            image = Image.fromarray((np.asarray(image) / 257).astype("uint8"))
        return image.convert(mode).resize((SIDE, SIDE), Image.LANCZOS)


def graded(image, look):
    """`level` is the mean the ground reflects, in linear light; `stone` is the
    color kept by what is redder than it is green, so stones from elsewhere
    can lie in this valley's grass."""
    light = (np.asarray(image) / 255.0) ** 2.2
    grey = (light @ LUMA)[..., None]
    red = np.clip((light[..., :1] - light[..., 1:2]) / (light[..., :1] + light[..., 1:2] + 1e-4) * 9, 0, 1)
    kept = 1 - red * (1 - look.get("stone", 1.0))
    light = (grey + (light - grey) * look["saturation"] * kept) * np.array(look["tint"]) * (0.6 + 0.4 * kept)
    light = np.clip(light, 1e-4, None)
    mean = float((light @ LUMA).mean())
    light = mean * (light / mean) ** look["contrast"]
    light *= look["level"] / float((light @ LUMA).mean())
    return Image.fromarray((np.clip(light, 0, 1) ** (1 / 2.2) * 255).round().astype("uint8"))


def main():
    scans, project = Path(sys.argv[1]), Path(sys.argv[2])
    here = Path(__file__).parent
    for plan in sorted((here / "materials").glob("*.json")):
        for name, look in json.loads(plan.read_text()).items():
            out = project / "assets/Materials" / plan.stem.capitalize() / name
            out.mkdir(parents=True, exist_ok=True)
            scan = scans / look["from"]
            graded(picture(scan, "color", "RGB"), look).save(out / "color.jpg", quality=90, subsampling=0)
            maps = {"color": "color.jpg"}
            for role, source, mode, quality in (
                ("normal", "normal", "RGB", 92),
                ("roughness", "rough", "L", 85),
                ("occlusion", "ao", "L", 85),
                ("height", "height", "L", 92),
            ):
                image = picture(scan, source, mode)
                if image is None:
                    continue
                image.save(out / f"{role}.jpg", quality=quality, subsampling=0)
                maps[role] = f"{role}.jpg"
            tuning = {"tiling": 0.28, "roughness": look.get("roughness", 1.0), "colorInfluence": 1.0}
            asset = {"format": 1, "base": look["base"], "maps": maps, "tuning": tuning}
            (out / "material.json").write_text(json.dumps(asset, indent=2) + "\n")
            print(name, sum(f.stat().st_size for f in out.iterdir()) // 1024, "KB")


if __name__ == "__main__":
    main()
