"""Makes the boulders, stones, stumps and the smaller plants of scans.

    blender -b --factory-startup --python nature.py -- <scans> <out.glb>

Each is stood on the ground at its origin, thinned to what it is worth on
screen, and graded to the valley's light and stone.
"""

import math
import random
import sys
from pathlib import Path

import bpy
import numpy as np
from mathutils import Matrix, Vector

SCANS, OUT = sys.argv[sys.argv.index("--") + 1 :][:2]
bpy.ops.wm.read_factory_settings(use_empty=True)
LUMA = np.array([0.2126, 0.7152, 0.0722], "f4")
graded = set()


def bled(colour, cover):
    """`colour` spread out past what `cover` leaves of it, so nothing dark shows
    round a leaf from afar."""
    levels = [(colour * cover, cover)]
    while levels[-1][1].shape[0] > 1:
        levels.append(tuple(sum(p[y::2, x::2] for y in (0, 1) for x in (0, 1)) / 4 for p in levels[-1]))
    filled = levels[-1][0] / np.maximum(levels[-1][1], 1e-6)
    for worn, amount in reversed(levels[:-1]):
        filled = filled.repeat(2, 0).repeat(2, 1)
        filled = np.where(amount > 0.02, worn / np.maximum(amount, 1e-6), filled)
    return filled


def masked(image, folder, pixels):
    """A plant's picture with its cover, which its glTF leaves out: a new one,
    since a JPEG's has no room for it."""
    mask = next(Path(SCANS, folder, "textures").glob("*_alpha_*.png"), None)
    if mask is None or "_diff" not in image.name:
        return image
    cover = bpy.data.images.load(str(mask))
    if tuple(cover.size) != tuple(image.size):
        cover.scale(*image.size)
    amount = np.empty(len(cover.pixels), "f4")
    cover.pixels.foreach_get(amount)
    side = image.size[0]
    amount = amount.reshape(side, side, -1)[:, :, :1]
    square = pixels.reshape(side, side, 4)
    square[:, :, :3] = bled(square[:, :, :3], amount)
    square[:, :, 3:] = amount
    bpy.data.images.remove(cover)
    name = image.name
    image.name = name + "_uncut"
    cut = bpy.data.images.new(name, side, side, alpha=True)
    cut.alpha_mode = "CHANNEL_PACKED"
    image.user_remap(cut)
    graded.add(cut.name)
    return cut


def grade(image, folder, side, saturation=1.0, tint=(1, 1, 1), gain=1.0):
    """Once for each picture, however many wear it."""
    if image.name in graded:
        return
    graded.add(image.name)
    if max(image.size) > side:
        image.scale(side, side)
    pixels = np.empty(image.size[0] * image.size[1] * 4, "f4")
    image.pixels.foreach_get(pixels)
    pixels = pixels.reshape(-1, 4)
    image = masked(image, folder, pixels)
    if image.colorspace_settings.name != "sRGB":
        image.pack()
        return
    light = np.clip(pixels[:, :3], 0, 1) ** 2.2
    grey = (light @ LUMA)[:, None]
    light = (grey + (light - grey) * saturation) * np.array(tint, "f4") * gain
    pixels[:, :3] = np.clip(light, 0, 1) ** (1 / 2.2)
    image.pixels.foreach_set(pixels.ravel())
    image.update()
    image.pack()


def loaded(folder, side=1024, **look):
    """The meshes of a scan, in metres, z up, by their names."""
    before, pictures = set(bpy.data.objects), set(bpy.data.images)
    bpy.ops.import_scene.gltf(filepath=str(next(Path(SCANS, folder).glob("*.gltf"))))
    new = [thing for thing in bpy.data.objects if thing not in before]
    for image in set(bpy.data.images) - pictures:
        grade(image, folder, side, **look)
    bpy.context.view_layer.update()
    out = {}
    for thing in new:
        if thing.type == "MESH":
            mesh = thing.data.copy()
            mesh.transform(thing.matrix_world)
            low = np.array([v.co[:] for v in mesh.vertices]).min(0)
            high = np.array([v.co[:] for v in mesh.vertices]).max(0)
            mesh.transform(Matrix.Translation((-(low[0] + high[0]) / 2, -(low[1] + high[1]) / 2, -low[2])))
            out[thing.name.split(".")[0]] = mesh
    for thing in new:
        bpy.data.objects.remove(thing)
    return out


def thinned(mesh, triangles):
    now = sum(len(p.vertices) - 2 for p in mesh.polygons)
    if now <= triangles:
        return mesh
    made = bpy.data.objects.new("thin", mesh)
    bpy.context.scene.collection.objects.link(made)
    thin = made.modifiers.new("Thin", "DECIMATE")
    thin.ratio = triangles / now
    bpy.context.view_layer.update()
    out = bpy.data.meshes.new_from_object(made.evaluated_get(bpy.context.evaluated_depsgraph_get()))
    bpy.data.objects.remove(made)
    return out


def stand(name, pieces, solid=True):
    """A model of meshes, each at its place, joined by what they wear."""
    root = bpy.data.objects.new(name, None)
    bpy.context.scene.collection.objects.link(root)
    made = []
    for mesh, matrix in pieces:
        mesh = mesh.copy()
        mesh.transform(matrix)
        thing = bpy.data.objects.new(name, mesh)
        bpy.context.scene.collection.objects.link(thing)
        made.append(thing)
    with bpy.context.temp_override(active_object=made[0], object=made[0], selected_objects=made, selected_editable_objects=made):
        if len(made) > 1:
            bpy.ops.object.join()
    made[0].name = "Scan"
    for slot in made[0].material_slots:
        slot.material.use_backface_culling = solid
    made[0].parent = root
    return made[0]


def at(x=0.0, y=0.0, z=0.0, turn=0.0, scale=1.0):
    return Matrix.Translation((x, y, z)) @ Matrix.Rotation(turn, 4, "Z") @ Matrix.Scale(scale, 4)


big = loaded("rock_moss_set_01", 2048, saturation=0.42, tint=(0.95, 1.0, 1.04), gain=0.92)
low = loaded("rock_moss_set_02", 2048, saturation=0.62, tint=(0.99, 1.0, 1.0), gain=0.8)
for index, name in enumerate(("rock01", "rock02", "rock04", "rock05", "rock06"), 1):
    stand(f"Boulder_{index}", [(thinned(big[f"rock_moss_set_01_{name}"], 9000), at())])
for index, name in enumerate(("rock07", "rock10", "rock11", "rock12", "rock13"), 1):
    stand(f"Rock_{index}", [(thinned(low[f"rock_moss_set_02_{name}"], 6000), at())])
for index, name in enumerate(("rock08", "rock09", "rock12"), 1):
    stand(f"Stone_{index}", [(thinned(low[f"rock_moss_set_02_{name}"], 420), at(scale=0.42))])

wood = dict(saturation=0.8, gain=0.85)
stand("Stump", [(thinned(next(iter(loaded("tree_stump_01", 1024, **wood).values())), 7000), at(z=-0.05))])
stand("Trunk", [(thinned(next(iter(loaded("dead_tree_trunk_02", 1024, **wood).values())), 9000), at())])
sticks = loaded("dry_branches_medium_01", 1024, saturation=0.7, gain=1.0)
for index, mesh in enumerate(sticks.values(), 1):
    stand(f"Branch_{index}", [(thinned(mesh, 700), at(scale=1.15))])
stand("FirePit", [(next(iter(loaded("stone_fire_pit", 1024, saturation=0.6).values())), at(z=-0.06))])

rng = random.Random(7)


def clump(name, meshes, count, radius, scale, budget):
    """A few of a small plant close together: one alone is lost in a meadow."""
    pieces = []
    for index in range(count):
        turn, far = rng.uniform(0, math.tau), radius * math.sqrt(rng.random())
        mesh = thinned(meshes[index % len(meshes)], budget)
        pieces.append((mesh, at(math.cos(turn) * far, math.sin(turn) * far, -0.01, rng.uniform(0, math.tau), scale * rng.uniform(0.8, 1.2))))
    stand(name, pieces, False)


tufts = loaded("grass_medium_02", 1024, saturation=0.95, tint=(0.86, 1.0, 0.72), gain=0.8)
clump("Tussock", [tufts[f"grass_medium_02_{which}"] for which in "ecd"], 5, 0.26, 1.35, 700)
celandine = loaded("celandine_01", 1024, gain=0.9)
clump("Celandine", [celandine[f"celandine_01_{which}_LOD0"] for which in "abe"], 5, 0.32, 1.3, 420)
sorrel = loaded("shrub_sorrel_01", 1024, gain=0.9)
clump("Sorrel", [sorrel[f"shrub_sorrel_01_{which}"] for which in "befd"], 9, 0.24, 2.6, 260)
nettle = loaded("nettle_plant", 1024, gain=0.85)
clump("Nettles", [mesh for name, mesh in nettle.items() if "tall" in name or "medium" in name], 6, 0.3, 3.4, 700)
hart = loaded("fern_02", 1024, saturation=0.9, tint=(0.95, 1.0, 0.85), gain=0.85)
stand("HartFern", [(thinned(hart["fern_02_c"], 1100), at(scale=0.8))], False)

for thing in list(bpy.data.objects):
    if thing.type == "MESH":
        print(f"{thing.parent.name if thing.parent else '-':14} {sum(len(p.vertices) - 2 for p in thing.data.polygons)}")
bpy.ops.export_scene.gltf(filepath=OUT, export_format="GLB", export_yup=True, export_apply=True, export_image_format="AUTO", export_jpeg_quality=88)
