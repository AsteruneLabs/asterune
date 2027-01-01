"""Bakes the spruce's needle sprays: colour with alpha, and normals."""

import math
import random
import sys

import bpy
import numpy as np

out = sys.argv[sys.argv.index("--") + 1]
SIDE = 2048

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


def material(name, normals):
    made = bpy.data.materials.new(name)
    made.use_nodes = True
    nodes, links = made.node_tree.nodes, made.node_tree.links
    nodes.clear()
    end = nodes.new("ShaderNodeOutputMaterial")
    glow = nodes.new("ShaderNodeEmission")
    links.new(glow.outputs[0], end.inputs[0])
    if normals:
        at = nodes.new("ShaderNodeNewGeometry")
        half = nodes.new("ShaderNodeVectorMath")
        half.operation = "MULTIPLY_ADD"
        half.inputs[1].default_value = half.inputs[2].default_value = (0.5, 0.5, 0.5)
        links.new(at.outputs["Normal"], half.inputs[0])
        links.new(half.outputs[0], glow.inputs[0])
    else:
        tint = nodes.new("ShaderNodeVertexColor")
        tint.layer_name = "Tint"
        shade = nodes.new("ShaderNodeAmbientOcclusion")
        shade.inputs["Distance"].default_value = 0.06
        shade.samples = 8
        deep = nodes.new("ShaderNodeMath")
        deep.operation = "MULTIPLY_ADD"
        deep.inputs[1].default_value, deep.inputs[2].default_value = 0.5, 0.5
        links.new(shade.outputs["AO"], deep.inputs[0])
        both = nodes.new("ShaderNodeVectorMath")
        both.operation = "SCALE"
        links.new(tint.outputs[0], both.inputs[0])
        links.new(deep.outputs[0], both.inputs["Scale"])
        links.new(both.outputs[0], glow.inputs[0])
    return made


vertices, faces, tints = [], [], []


def spike(base, tip, width, colour):
    """A thin three-sided cone."""
    along = tip - base
    length = np.linalg.norm(along)
    if length < 1e-6:
        return
    along = along / length
    side = np.cross(along, (0.0, 0.0, 1.0))
    side /= max(np.linalg.norm(side), 1e-6)
    over = np.cross(side, along)
    first = len(vertices)
    for turn in range(3):
        angle = turn * math.tau / 3 + math.pi / 2
        vertices.append(base + (side * math.cos(angle) + over * math.sin(angle)) * width)
    vertices.append(tip)
    for turn in range(3):
        faces.append((first + turn, first + (turn + 1) % 3, first + 3))
        tints.append(colour)


def twig(rng, base, direction, length, width, age):
    """A twig with needles all along it."""
    steps = max(int(length / 0.0052), 3)
    points = []
    at, heading = np.array(base, float), np.array(direction, float)
    for step in range(steps + 1):
        points.append(at.copy())
        heading += np.array((rng.gauss(0, 0.012), rng.gauss(0, 0.012), rng.gauss(0, 0.01)))
        heading /= np.linalg.norm(heading)
        at = at + heading * length / steps
    brown = (0.13, 0.075, 0.04)
    for a, b in zip(points[::3], points[3::3] + [points[-1]]):
        spike(a, b + (b - a) * 0.4, width, brown)
    for index, point in enumerate(points):
        part = index / steps
        along = points[min(index + 1, steps)] - points[max(index - 1, 0)]
        along /= max(np.linalg.norm(along), 1e-6)
        side = np.cross(along, (0, 0, 1.0))
        for hand in (-1, 1, rng.choice((-1, 1)) * 0.35):
            lean = 0.75 + rng.gauss(0, 0.13) + 0.55 * part**4
            lift = rng.uniform(-0.1, 0.55)
            toward = along * lean + side * hand + np.array((0, 0, lift))
            toward /= np.linalg.norm(toward)
            reach = 0.033 * (1.0 - 0.35 * part) * rng.uniform(0.8, 1.15)
            fresh = max(part - 0.55, 0.0) * 1.6 * age + rng.uniform(-0.12, 0.12)
            colour = np.array((0.052, 0.125, 0.042)) * rng.uniform(0.8, 1.2)
            colour += np.array((0.055, 0.095, 0.012)) * np.clip(fresh, 0, 1)
            spike(point, point + toward * reach, 0.0017, tuple(colour))
    return points


def spray(rng, left, bottom):
    length = 0.93
    stem = twig(rng, (left + 0.5, bottom + 0.02, 0.0), (rng.gauss(0, 0.03), 1, 0.03), length, 0.0065, 1.0)
    at, hand = 0.07, rng.choice((-1, 1))
    while at < 0.95:
        base = stem[int(at * (len(stem) - 1))]
        shape = min(at / 0.26, 1.0) ** 0.7 * (1.0 - at) ** 0.72
        reach = 0.47 * shape * rng.uniform(0.82, 1.1) + 0.03
        turn = math.radians(rng.uniform(44, 58) - 14 * at)
        toward = (math.sin(turn) * hand, math.cos(turn), rng.uniform(-0.06, 0.12))
        points = twig(rng, base, toward, reach, 0.0036, 1.0)
        if reach > 0.16:
            for inner in np.arange(0.28, 0.86, 0.17):
                start = points[int(inner * (len(points) - 1))]
                for side in (-1, 1):
                    off = turn * hand + side * math.radians(rng.uniform(36, 48))
                    twig(rng, start, (math.sin(off), math.cos(off), rng.uniform(-0.1, 0.1)),
                         reach * 0.36 * (1.15 - inner), 0.0022, 1.0)
        hand = -hand
        at += rng.uniform(0.03, 0.046)


for index in range(4):
    spray(random.Random(40 + index), index % 2, index // 2)

mesh = bpy.data.meshes.new("Sprays")
mesh.from_pydata([tuple(v) for v in vertices], [], faces)
layer = mesh.color_attributes.new("Tint", "FLOAT_COLOR", "CORNER")
layer.data.foreach_set("color", np.repeat([(*t, 1.0) for t in tints], 3, axis=0).astype("f").ravel())
thing = bpy.data.objects.new("Sprays", mesh)
scene.collection.objects.link(thing)
print("sprays:", len(faces), "faces")

eye = bpy.data.cameras.new("Eye")
eye.type = "ORTHO"
eye.ortho_scale = 2.0
camera = bpy.data.objects.new("Eye", eye)
camera.location = (1.0, 1.0, 5.0)
scene.collection.objects.link(camera)
scene.camera = camera
scene.render.engine = "CYCLES"
scene.cycles.device = "CPU"
scene.cycles.samples = 24
scene.cycles.use_denoising = False
scene.render.film_transparent = True
scene.render.resolution_x = scene.render.resolution_y = SIDE
scene.view_settings.view_transform = "Standard"
scene.render.image_settings.file_format = "PNG"
scene.render.image_settings.color_mode = "RGBA"
for name, normals in (("color", False), ("normal", True)):
    mesh.materials.clear()
    mesh.materials.append(material(name, normals))
    scene.view_settings.view_transform = "Raw" if normals else "Standard"
    scene.render.filepath = f"{out}/spray-{name}.png"
    bpy.ops.render.render(write_still=True)
