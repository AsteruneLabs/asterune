"""Makes the valley's spruces, grasses, ferns, reeds and flowers.

    blender -b --factory-startup --python models.py -- <folder with spray-*.png and blades-color.png> <out.glb>
"""

import math
import random
import sys

import bpy
import numpy as np
from mathutils import Matrix, Vector, noise

SPRAYS, OUT = sys.argv[sys.argv.index("--") + 1 :][:2]

bpy.ops.wm.read_factory_settings(use_empty=True)


class Shape:
    """Vertices, faces with a UV for each corner, and vertex normals."""

    def __init__(self):
        self.at, self.faces, self.uv, self.normals = [], [], [], []

    def add(self, points, faces, uvs=None, normals=None):
        first = len(self.at)
        self.at.extend(tuple(p) for p in points)
        self.normals.extend(tuple(n) for n in normals) if normals is not None else None
        for face in faces:
            if normals is not None:
                a, b, c = (Vector(points[index]) for index in face[:3])
                if (b - a).cross(c - a).dot(Vector(normals[face[0]])) < 0:
                    face = tuple(reversed(face))
            self.faces.append(tuple(first + index for index in face))
            self.uv.extend((0.0, 0.0) if uvs is None else tuple(uvs[index]) for index in face)

    def make(self, name, material, parent, smooth=True, angle=None):
        mesh = bpy.data.meshes.new(name)
        mesh.from_pydata(self.at, [], self.faces)
        layer = mesh.uv_layers.new(name="UVMap")
        layer.data.foreach_set("uv", np.array(self.uv, "f").ravel())
        mesh.materials.append(material)
        mesh.update()
        mesh.shade_smooth() if smooth else mesh.shade_flat()
        if self.normals:
            mesh.normals_split_custom_set_from_vertices(self.normals)
        made = bpy.data.objects.new(name, mesh)
        bpy.context.scene.collection.objects.link(made)
        made.parent = parent
        if angle is not None:
            mesh.set_sharp_from_angle(angle=math.radians(angle))
        return made


def model(name):
    made = bpy.data.objects.new(name, None)
    bpy.context.scene.collection.objects.link(made)
    return made


def plain(name, colour, rough=0.8):
    made = bpy.data.materials.new(name)
    made.use_nodes = True
    surface = made.node_tree.nodes["Principled BSDF"]
    surface.inputs["Base Color"].default_value = (*colour, 1.0)
    surface.inputs["Roughness"].default_value = rough
    return made


def needles():
    made = bpy.data.materials.new("Needles")
    made.use_nodes = True
    tree = made.node_tree
    surface = tree.nodes["Principled BSDF"]
    surface.inputs["Roughness"].default_value = 0.62
    colour = tree.nodes.new("ShaderNodeTexImage")
    colour.image = bpy.data.images.load(f"{SPRAYS}/spray-color.png")
    bent = tree.nodes.new("ShaderNodeTexImage")
    bent.image = bpy.data.images.load(f"{SPRAYS}/spray-normal.png")
    bent.image.colorspace_settings.name = "Non-Color"
    toward = tree.nodes.new("ShaderNodeNormalMap")
    clip = tree.nodes.new("ShaderNodeMath")
    clip.operation = "GREATER_THAN"
    clip.inputs[1].default_value = 0.4
    tree.links.new(colour.outputs["Color"], surface.inputs["Base Color"])
    tree.links.new(colour.outputs["Alpha"], clip.inputs[0])
    tree.links.new(clip.outputs[0], surface.inputs["Alpha"])
    tree.links.new(bent.outputs["Color"], toward.inputs["Color"])
    tree.links.new(toward.outputs["Normal"], surface.inputs["Normal"])
    return made


NEEDLES = needles()
BARK = plain("Bark", (0.16, 0.11, 0.075))


def blades():
    made = plain("Blades", (1, 1, 1), 0.68)
    colour = made.node_tree.nodes.new("ShaderNodeTexImage")
    colour.image = bpy.data.images.load(f"{SPRAYS}/blades-color.png")
    made.node_tree.links.new(colour.outputs["Color"], made.node_tree.nodes["Principled BSDF"].inputs["Base Color"])
    return made


BLADES = blades()
COLUMNS = 64
KINDS = {"fresh": (0, 24), "deep": (24, 40), "straw": (40, 54), "reed": (54, 62), "cattail": (62, 64)}


def column(rng, kind):
    return (rng.randrange(*KINDS[kind]) + 0.5) / COLUMNS


def one_blade(shape, first, u, v=0.5):
    """What `shape` took on since `first` wears one spot of the picture."""
    shape.uv[first:] = [(u, v)] * (len(shape.uv) - first)



def tube(shape, path, radii, sides=8, turns=1.0, closed=True):
    """A round tube along `path`."""
    path = [Vector(p) for p in path]
    points, uvs, faces = [], [], []
    side = None
    run = 0.0
    for index, at in enumerate(path):
        along = (path[min(index + 1, len(path) - 1)] - path[max(index - 1, 0)]).normalized()
        if side is None:
            side = along.orthogonal().normalized()
        side = (side - along * side.dot(along)).normalized()
        over = along.cross(side)
        run += (at - path[index - 1]).length if index else 0.0
        for step in range(sides + 1):
            angle = step / sides * math.tau
            points.append(at + (side * math.cos(angle) + over * math.sin(angle)) * radii[index])
            uvs.append((step / sides * turns, run / (math.tau * max(radii[0], 1e-3)) * turns))
    row = sides + 1
    for index in range(len(path) - 1):
        for step in range(sides):
            a = index * row + step
            faces.append((a, a + 1, a + 1 + row, a + row))
    if closed:
        for end, flip in ((0, True), (len(path) - 1, False)):
            ring = [end * row + step for step in range(sides)]
            faces.append(tuple(reversed(ring)) if flip else tuple(ring))
    shape.add(points, faces, uvs)


def spruce(name, seed, height, spread):
    rng = random.Random(seed)
    root = model(name)
    trunk, boughs = Shape(), Shape()
    bend = Vector((rng.gauss(0, 0.02), rng.gauss(0, 0.02), 0.0))

    def stem(z):
        return bend * z * (z / height) + Vector((0, 0, z))

    base = 0.018 * height + 0.05
    rings = 14
    path = [stem(height * (i / rings) ** 1.2) for i in range(rings + 1)]
    radii = [base * (1 - i / rings) ** 0.8 + 0.012 for i in range(rings + 1)]
    radii[0] *= 1.5
    path[0] = path[0] - Vector((0, 0, 0.5))
    tube(trunk, path, radii, 10, 2.0)

    def spray(start, along, up, length, cell, wide, steps=2):
        """A strip that follows a drooping bough, folded along its middle."""
        side = along.cross(up).normalized()
        points, uvs, faces, normals = [], [], [], []
        at, heading = start.copy(), along.copy()
        u0, v0 = cell % 2 * 0.5, cell // 2 * 0.5
        for step in range(steps + 1):
            part = step / steps
            over = side.cross(heading).normalized()
            half = length * 0.5 * wide
            for across in (-1, 0, 1):
                place = at + side * across * half - over * abs(across) * half * 0.34
                points.append(place)
                uvs.append((u0 + 0.25 + across * 0.235, v0 + 0.008 + part * 0.484))
                out = Vector((place.x, place.y, 0)) * 0.55 + over * 1.1 * max(length, 0.4)
                out.z += 0.25
                normals.append(out.normalized())
            at += heading * length / steps
            heading = (heading + Vector((0, 0, 0.13)) * (part - 0.25)).normalized()
        for step in range(steps):
            for half in range(2):
                a = step * 3 + half
                faces.append((a, a + 1, a + 4, a + 3))
        boughs.add(points, faces, uvs, normals)

    z = height * 0.06
    turn = rng.uniform(0, math.tau)
    while z < height * 0.985:
        part = z / height
        reach = spread * (1 - part) ** 0.9 * min(1.0, 0.6 + part * 4.0) + 0.2
        count = max(int(6 + 3 * (1 - part)), 5)
        turn += 2.399
        for index in range(count):
            angle = turn + (index + rng.uniform(-0.25, 0.25)) / count * math.tau
            out = Vector((math.cos(angle), math.sin(angle), 0))
            length = reach * rng.uniform(0.66, 1.18)
            fall = -0.5 * (1 - part) ** 1.1 + 0.95 * part**2.5 + rng.gauss(0, 0.09)
            along = (out + Vector((0, 0, fall))).normalized()
            up = (Vector((0, 0, 1)) + out * 0.2 + Vector((rng.gauss(0, 0.18), rng.gauss(0, 0.18), 0))).normalized()
            start = stem(min(z + rng.uniform(-0.5, 0.5) * height * 0.028, height * 0.985)) + out * 0.03
            spray(start, along, up, length, rng.randrange(4), 0.74, 3)
            if length > 0.55:
                tube(trunk, [start, start + along * length * 0.45, start + along * length * 0.8],
                     [0.012 + 0.009 * length, 0.007 + 0.004 * length, 0.003], 4, 1.0, False)
                for hand in (-1, 1):
                    for inner in (0.3, 0.58):
                        lean = (along + along.cross(up).normalized() * hand * 0.75).normalized()
                        roll = (up + Vector((rng.gauss(0, 0.3), rng.gauss(0, 0.3), 0))).normalized()
                        spray(start + along * length * inner, lean, roll, length * (0.68 - inner * 0.45), rng.randrange(4), 0.8)
        for _ in range(4):
            angle = rng.uniform(0, math.tau)
            out = Vector((math.cos(angle), math.sin(angle), 0))
            along = (out * 0.8 + Vector((0, 0, rng.uniform(-0.75, 0.15)))).normalized()
            up = (Vector((0, 0, 1)) + out * rng.uniform(0.4, 1.3)).normalized()
            spray(stem(min(z + rng.uniform(0, 0.03) * height, height * 0.98)) + out * 0.04, along, up,
                  reach * rng.uniform(0.34, 0.5) + 0.12, rng.randrange(4), 1.05)
        z += height * (0.017 + 0.013 * (1 - part)) * rng.uniform(0.85, 1.15)
    spray(stem(height * 0.955), Vector((0, 0, 1)), Vector((1, 0, 0)), height * 0.05 + 0.2, 0, 0.6)
    spray(stem(height * 0.955), Vector((0, 0, 1)), Vector((0, 1, 0)), height * 0.05 + 0.2, 1, 0.6)
    trunk.make("Bark", BARK, root)
    boughs.make("Leaves", NEEDLES, root)


spruce("Spruce_Tall", 3, 17.0, 3.5)
spruce("Spruce_Full", 8, 12.5, 3.2)
spruce("Spruce_Young", 21, 5.6, 1.7)


def blade(shape, rng, base, lean, height, width, bend, steps=4, tip=0.0, kind="fresh"):
    """A blade of grass: a strip that bends over and narrows."""
    side = Vector((-lean.y, lean.x, 0))
    side = side.normalized() if side.length > 1e-6 else Vector((1, 0, 0))
    points, uvs, normals = [], [], []
    own = column(rng, kind)
    for step in range(steps + 1):
        part = step / steps
        at = base + Vector((0, 0, height * (part - bend * 0.32 * part**3))) + lean * height * (0.2 * part + bend * part**2)
        half = width * 0.5 * ((1 - part) ** 0.6 * (1 - tip) + tip) * (0.75 + 0.25 * min(part * 4, 1))
        for hand in (-1, 1):
            points.append(at + side * half * hand)
            uvs.append((own + hand * 0.36 / COLUMNS, 0.01 + 0.98 * part))
            normals.append((Vector((0, 0, 1.0)) + side * hand * 0.35 - lean * 0.25).normalized())
    faces = [(i * 2, i * 2 + 1, i * 2 + 3, i * 2 + 2) for i in range(steps)]
    shape.add(points, faces, uvs, normals)


def tuft(name, seed, blades, radius, height, width, kinds, steps=3):
    rng = random.Random(seed)
    root = model(name)
    shape = Shape()
    for index in range(blades):
        angle, out = rng.uniform(0, math.tau), radius * math.sqrt(rng.random())
        base = Vector((math.cos(angle) * out, math.sin(angle) * out, -0.03))
        toward = angle + rng.gauss(0, 0.7)
        lean = Vector((math.cos(toward), math.sin(toward), 0)) * rng.uniform(0.15, 0.6)
        blade(shape, rng, base, lean, height * rng.uniform(0.5, 1.15), width * rng.uniform(0.7, 1.2), rng.uniform(0.3, 0.95), steps, kind=kinds[index % len(kinds)])
    shape.make("Grass", BLADES, root)


WHITE = plain("PetalWhite", (0.85, 0.85, 0.80))
YELLOW = plain("PetalYellow", (0.85, 0.52, 0.03))
VIOLET = plain("PetalViolet", (0.24, 0.10, 0.52))
tuft("Grass_Low", 1, 80, 0.48, 0.21, 0.012, ("fresh", "deep", "fresh", "deep", "straw"))
tuft("Grass_Tall", 2, 60, 0.42, 0.50, 0.012, ("fresh", "deep", "straw", "fresh"))
tuft("Grass_Dry", 3, 48, 0.36, 0.62, 0.010, ("straw", "straw", "fresh"))
tuft("Grass_Shore", 5, 26, 0.30, 0.34, 0.010, ("straw", "fresh", "deep"))


def fern(name, seed):
    rng = random.Random(seed)
    root, shape = model(name), Shape()
    for index in range(9):
        angle = (index + rng.uniform(-0.2, 0.2)) / 9 * math.tau
        out = Vector((math.cos(angle), math.sin(angle), 0))
        side = Vector((-out.y, out.x, 0))
        length = rng.uniform(0.6, 0.85)
        rise = rng.uniform(0.6, 0.95)
        own = column(rng, "deep" if index % 3 else "fresh")
        count = 17
        for step in range(1, count):
            part = step / count
            at = out * length * part + Vector((0, 0, length * (rise * part - 0.95 * part**2.1)))
            reach = 0.19 * math.sin(math.pi * min(part * 0.92 + 0.12, 1.0)) ** 0.8 * (1.15 - part * 0.55)
            for hand in (-1, 1):
                tipward = (side * hand + out * 0.45 + Vector((0, 0, -0.22))).normalized()
                wide = out * 0.021 + Vector((0, 0, 0.004))
                points = [at - wide, at + wide, at + tipward * reach * 0.6 + wide * 0.8, at + tipward * reach, at + tipward * reach * 0.6 - wide * 0.8]
                shape.add(points, [(0, 1, 2, 3, 4) if hand < 0 else (4, 3, 2, 1, 0)], [(own, 0.25 + 0.4 * part + 0.3 * (k in (2, 3, 4))) for k in range(5)], [(Vector((0, 0, 1)) + tipward * 0.35).normalized()] * 5)
    shape.make("Fern", BLADES, root)


fern("Fern", 4)


def reeds(name, seed):
    rng = random.Random(seed)
    root, leaves, heads = model(name), Shape(), Shape()
    for index in range(26):
        angle, out = rng.uniform(0, math.tau), 0.55 * math.sqrt(rng.random())
        base = Vector((math.cos(angle) * out, math.sin(angle) * out, -0.5))
        lean = Vector((math.cos(angle), math.sin(angle), 0)) * rng.uniform(0.03, 0.2)
        blade(leaves, rng, base, lean, rng.uniform(1.6, 2.5), 0.024, rng.uniform(0.1, 0.9), 5, kind="straw" if index % 5 == 0 else "reed")
        if index % 4 == 0:
            tall = rng.uniform(2.0, 2.5)
            top = base + Vector((lean.x * 0.4, lean.y * 0.4, tall))
            first = len(leaves.uv)
            tube(leaves, [base, top], [0.006, 0.004], 4)
            one_blade(leaves, first, column(rng, "reed"))
            first = len(heads.uv)
            tube(heads, [top - Vector((0, 0, 0.26)), top - Vector((0, 0, 0.24)), top - Vector((0, 0, 0.05)), top - Vector((0, 0, 0.03))], [0.006, 0.017, 0.017, 0.005], 7)
            one_blade(heads, first, column(rng, "cattail"))
    leaves.normals = []
    leaves.make("Reed", BLADES, root)
    heads.make("Cattail", BLADES, root)


reeds("Reeds", 6)


def flowers(name, seed, petal, petals, size, height, count):
    rng = random.Random(seed)
    root, stems, blooms, hearts = model(name), Shape(), Shape(), Shape()
    for _ in range(count):
        angle, out = rng.uniform(0, math.tau), 0.34 * math.sqrt(rng.random())
        base = Vector((math.cos(angle) * out, math.sin(angle) * out, -0.02))
        top = base + Vector((rng.gauss(0, 0.05), rng.gauss(0, 0.05), height * rng.uniform(0.7, 1.15)))
        first = len(stems.uv)
        tube(stems, [base, (base + top) * 0.5 + Vector((0.01, 0, 0)), top], [0.0032, 0.0028, 0.0022], 3)
        one_blade(stems, first, column(rng, "fresh"))
        up = Vector((rng.gauss(0, 0.3), rng.gauss(0, 0.3), 1)).normalized()
        side = up.orthogonal().normalized()
        other = up.cross(side)
        for index in range(petals):
            turn = index / petals * math.tau
            away = side * math.cos(turn) + other * math.sin(turn)
            across = up.cross(away) * size * 0.30
            tip = top + away * size + up * size * 0.22
            middle = top + away * size * 0.62 + up * size * 0.08
            blooms.add([top, middle - across, tip, middle + across], [(0, 1, 2, 3)], [(0, 0)] * 4, [up] * 4)
        tube(hearts, [top - up * 0.002, top + up * size * 0.16], [size * 0.27, size * 0.15], 6)
        for _ in range(3):
            turn = rng.uniform(0, math.tau)
            blade(stems, rng, base, Vector((math.cos(turn), math.sin(turn), 0)) * 0.4, height * 0.5, 0.013, 0.6, 2)
    stems.normals = []
    stems.make("Stems", BLADES, root)
    blooms.make("Petals", petal, root)
    hearts.make("PetalYellow", YELLOW, root)


flowers("Flowers_White", 11, WHITE, 11, 0.034, 0.34, 11)
flowers("Flowers_Yellow", 12, YELLOW, 5, 0.026, 0.27, 14)
flowers("Flowers_Violet", 13, VIOLET, 6, 0.028, 0.40, 13)

for thing in list(bpy.data.objects):
    if thing.type == "MESH":
        print(f"{thing.parent.name if thing.parent else '-':16} {thing.name:14} {sum(len(p.vertices) - 2 for p in thing.data.polygons)}")
bpy.ops.export_scene.gltf(filepath=OUT, export_format="GLB", export_yup=True, export_apply=False)
