#!/usr/bin/env python3
"""Makes the project's props of the imported models: scenes/props/<name>.json,
their meshes and their pictures.

props.py <this project> <imported project>...
"""
import hashlib
import json
import re
import shutil
import sys
from pathlib import Path

from PIL import Image

project, kits = Path(sys.argv[1]), [Path(kit) for kit in sys.argv[2:]]
ALPHABET = "0123456789abcdefghjkmnpqrstvwxyz"
MADE_OF = {
    "Bark": ("Bark", [0.4, 0.34, 0.31]),
}
NEEDLES = {"subsurface": 0.45, "subsurface_color": [0.75, 1.0, 0.4]}
TRUNKS = {"Spruce_Tall": (0.24, 9), "Spruce_Full": (0.21, 7), "Spruce_Young": (0.11, 4)}
SOLID = {"Bridge", "Jetty", "Cabin", "Boat", "Lantern", "Lantern_Sea", "Trunk", "FirePit"}
WRAPPED = re.compile(r"(Boulder|Rock)_\d|Stump")
SLIGHT = re.compile(r"Glow|Rope|Iron|Roof|BirchBark|Lamp|Bucket|Fittings|Lining")


def stable_id(text):
    value = int.from_bytes(hashlib.blake2b(text.encode(), digest_size=8).digest(), "big")
    out = ""
    for _ in range(13):
        out = ALPHABET[value & 31] + out
        value >>= 5
    return out


def picture(kit, name):
    """Where a picture of the import is kept, by what it was called."""
    source = kit / "assets" / name
    called = json.loads((source.parent / (source.name + ".meta.json")).read_text())["source"]
    kept = f"Images/{re.sub(r'[^a-z0-9]+', '-', called.lower()).strip('-')}"
    out = project / "assets" / (kept + source.suffix)
    out.parent.mkdir(parents=True, exist_ok=True)
    if source.suffix == ".png":
        image = Image.open(source)
        if min(image.size) > 128 and image.convert("RGBA").getchannel("A").getextrema()[0] > 250:
            image.convert("RGB").save(out.with_suffix(".jpg"), quality=88)
            return kept + ".jpg"
    shutil.copyfile(source, out)
    return kept + source.suffix


def dressed(kit, prop, part, taken):
    name = re.sub(r"\.\d+$", "", part["name"])
    look_of = name
    while name in taken:
        name += "2"
    taken.add(name)
    part["name"] = name
    part["id"] = stable_id(f"{prop}/{name}")
    parts = part["components"]
    look = parts["@Renderable"]
    if look_of in MADE_OF:
        material, colour = MADE_OF[look_of]
        parts["@Renderable"] = {"Color": colour, "Material": material}
    else:
        if name == "Scan" and look.get("Surface", {}).get("alpha_mode") == 3:
            look["Surface"]["alpha_mode"] = 2
        if prop in TRUNKS and name == "Leaves":
            look["Surface"]["channels"].update(NEEDLES)
        for key, value in look.get("Surface", {}).items():
            if isinstance(value, str) and value.startswith("asset://"):
                look["Surface"][key] = "asset://" + picture(kit, value.removeprefix("asset://"))
    parts.pop("@Collider", None)
    if WRAPPED.fullmatch(prop):
        parts["@Collider"] = {"Fidelity": "Hull"}
    elif prop in SOLID and not SLIGHT.match(name):
        parts["@Collider"] = {"Fidelity": "Exact"}
    if name == "Glow" and prop.startswith("Lantern"):
        part["children"] = [
            {
                "class": "PointLight",
                "id": stable_id(f"{prop}/Light"),
                "name": "Light",
                "properties": {"Range": 6, "Brightness": 0.12, "Color": "#ffb066"},
            }
        ]
    mesh = parts["@Geometry"]["Mesh"]
    out = project / "blobs" / mesh[:2]
    out.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(kit / "blobs" / mesh[:2] / f"{mesh}.mesh", out / f"{mesh}.mesh")
    return part


def main():
    for kit in kits:
        add(kit)


def laid_flat(part):
    """A part of two materials comes in as a group of parts."""
    if "components" in part:
        return [part]
    placed = part.get("properties", {}).get("LocalTransform", {})
    assert not placed.get("quaternion"), part["name"]
    corner = placed.get("position", [0, 0, 0])
    out = []
    for child in part.get("children", []):
        own = child.setdefault("properties", {}).setdefault("LocalTransform", {})
        own["position"] = [a + b for a, b in zip(corner, own.get("position", [0, 0, 0]))]
        child["name"] = part["name"] + child["name"].removeprefix("Timber").removeprefix("Driftwood")
        out.append(child)
    return out


def add(kit):
    scene = json.loads((kit / "scenes/main/Scene.json").read_text())
    props = project / "scenes/props"
    props.mkdir(parents=True, exist_ok=True)
    for group in scene["children"]:
        prop = group["name"]
        taken = set()
        children = [dressed(kit, prop, part, taken) for piece in group["children"] for part in laid_flat(piece)]
        made = {"class": "Object", "id": stable_id(prop), "children": children}
        if prop in TRUNKS:
            radius, height = TRUNKS[prop]
            made["components"] = {
                "@LodGroup": {"Mode": "Impostor", "VisibilityRange": 130.0}
            }
            children.append(
                {
                    "class": "Object",
                    "id": stable_id(f"{prop}/Trunk"),
                    "name": "Trunk",
                    "properties": {
                        "LocalTransform": {
                            "position": [0, height / 2, 0],
                            "quaternion": [0, 0, 0.70710677, 0.70710677],
                        }
                    },
                    "components": {
                        "@Geometry": {"Shape": "Cylinder", "Size": [height, radius * 2, radius * 2]},
                        "@Collider": {"Material": "Wood"},
                    },
                }
            )
        (props / f"{prop}.json").write_text(json.dumps(made, indent="\t") + "\n")
        print(prop, len(children))


main()
