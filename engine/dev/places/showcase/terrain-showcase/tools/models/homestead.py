"""Makes what people built: the cabin, the bridge, the jetty, a lamp post and
the boat.

    blender -b --factory-startup --python homestead.py -- <pictures of textures.py> <scans> <out.glb>

Metres, z up. A log cabin with a sod roof on birch bark, a queen-post truss
bridge and a pile jetty, as they are built in the fjords.
"""

import math
import random
import sys

import bmesh
import bpy
import numpy as np
from mathutils import Matrix, Vector, noise

WEAR, SCANS, OUT = sys.argv[sys.argv.index("--") + 1 :][:3]
bpy.ops.wm.read_factory_settings(use_empty=True)
UP = Vector((0, 0, 1))


def worn(name, picture, glow=None, thin=False):
    """A material of a scan's pictures: color, normal, and occlusion, roughness and metal."""
    made = bpy.data.materials.new(name)
    made.use_backface_culling = not thin
    made.use_nodes = True
    tree = made.node_tree
    surface = tree.nodes["Principled BSDF"]

    def image(role, color):
        node = tree.nodes.new("ShaderNodeTexImage")
        node.image = bpy.data.images.load(f"{WEAR}/{picture}-{role}.jpg")
        node.image.colorspace_settings.name = "sRGB" if color else "Non-Color"
        return node

    color = image("color", True)
    if glow is not None:
        surface.inputs["Base Color"].default_value = (0.01, 0.01, 0.012, 1)
        surface.inputs["Roughness"].default_value = 0.06
        tree.links.new(color.outputs["Color"], surface.inputs["Emission Color"])
        surface.inputs["Emission Strength"].default_value = glow
        return made
    tree.links.new(color.outputs["Color"], surface.inputs["Base Color"])
    bent = tree.nodes.new("ShaderNodeNormalMap")
    tree.links.new(image("normal", False).outputs["Color"], bent.inputs["Color"])
    tree.links.new(bent.outputs["Normal"], surface.inputs["Normal"])
    parts = tree.nodes.new("ShaderNodeSeparateColor")
    tree.links.new(image("orm", False).outputs["Color"], parts.inputs["Color"])
    tree.links.new(parts.outputs["Green"], surface.inputs["Roughness"])
    tree.links.new(parts.outputs["Blue"], surface.inputs["Metallic"])
    return made


def plain(name, color, rough=0.8, glow=0.0):
    made = bpy.data.materials.new(name)
    made.use_nodes = True
    surface = made.node_tree.nodes["Principled BSDF"]
    surface.inputs["Base Color"].default_value = (*color, 1.0)
    surface.inputs["Roughness"].default_value = rough
    if glow:
        surface.inputs["Emission Color"].default_value = (*color, 1.0)
        surface.inputs["Emission Strength"].default_value = glow
    return made


TIMBER = worn("Timber", "timber")
ENDS = worn("EndGrain", "endgrain")
DRIFT = worn("Driftwood", "driftwood")
BOARDS = worn("Boards", "boards")
PAINT = worn("Painted", "painted")
HULL = worn("Hull", "painted", thin=True)
LINING = worn("Lining", "boards", thin=True)
STONE = worn("Masonry", "masonry")
IRON = worn("Iron", "iron")
BARK = worn("BirchBark", "birchbark")
SOD = worn("Sod", "sod", thin=True)
PANE = worn("Glow", "window", 1.6, True)
LIT = worn("Lamplight", "lamplight", 3.0, True)
BLADES = plain("Blades", (1, 1, 1), 0.7)
colours = BLADES.node_tree.nodes.new("ShaderNodeTexImage")
colours.image = bpy.data.images.load(f"{WEAR}/blades-color.png")
BLADES.node_tree.links.new(colours.outputs["Color"], BLADES.node_tree.nodes["Principled BSDF"].inputs["Base Color"])
ROPE = plain("Rope", (0.34, 0.27, 0.17), 0.95)
AMBER = plain("LitGlass", (1.0, 0.42, 0.11), 0.15, 0.9)
FLAME = plain("Flame", (1.0, 0.55, 0.2), 0.5, 6.0)


class Shape:
    def __init__(self):
        self.at, self.faces, self.uv, self.kind = [], [], [], []

    def add(self, points, faces, uvs, kind=0):
        """`uvs`: a place on the picture for each corner of each face."""
        first = len(self.at)
        self.at.extend(tuple(p) for p in points)
        for face, corners in zip(faces, uvs):
            self.faces.append(tuple(first + i for i in face))
            self.uv.extend(tuple(c) for c in corners)
            self.kind.append(kind)

    def make(self, name, materials, parent, angle=40, solid=True):
        mesh = bpy.data.meshes.new(name)
        mesh.from_pydata(self.at, [], self.faces)
        mesh.uv_layers.new(name="UVMap").data.foreach_set("uv", np.array(self.uv, "f").ravel())
        for material in materials if isinstance(materials, (list, tuple)) else [materials]:
            mesh.materials.append(material)
        if len(mesh.materials) > 1:
            mesh.polygons.foreach_set("material_index", self.kind)
        if solid:
            joined = bmesh.new()
            joined.from_mesh(mesh)
            bmesh.ops.remove_doubles(joined, verts=joined.verts, dist=1e-5)
            bmesh.ops.recalc_face_normals(joined, faces=joined.faces)
            joined.to_mesh(mesh)
            joined.free()
        mesh.update()
        mesh.shade_smooth()
        mesh.set_sharp_from_angle(angle=math.radians(angle))
        made = bpy.data.objects.new(name, mesh)
        bpy.context.scene.collection.objects.link(made)
        made.parent = parent
        return made


def model(name):
    made = bpy.data.objects.new(name, None)
    bpy.context.scene.collection.objects.link(made)
    return made


def turned(at, x=0.0, y=0.0, z=0.0):
    return Matrix.Translation(Vector(at)) @ Matrix.Rotation(z, 4, "Z") @ Matrix.Rotation(y, 4, "Y") @ Matrix.Rotation(x, 4, "X")


GRAIN = (0.9, 1.7)


def log(shape, rng, a, b, radius, sides=14, taper=0.06, crook=0.006, ends=True, square=0.0, grain=GRAIN):
    """A trunk with its bark off; its sawn ends are material 1. `square` hews it."""
    a, b = Vector(a), Vector(b)
    length = (b - a).length
    along = (b - a).normalized()
    side = along.cross(UP if abs(along.z) < 0.9 else Vector((1, 0, 0))).normalized()
    over = side.cross(along)
    rings = max(int(length / 0.55), 2)
    points, faces, uvs = [], [], []
    seed = Vector((rng.uniform(0, 99), rng.uniform(0, 99), 0))
    slip = (rng.random(), rng.random())
    spin = rng.uniform(0, math.tau) if not square else 0.0
    for ring in range(rings + 1):
        part = ring / rings
        middle = a.lerp(b, part)
        bend = Vector((noise.noise(seed + Vector((0, 0, part * length * 0.8))), noise.noise(seed + Vector((9, 0, part * length * 0.8))), 0)) * crook * 2.4
        thick = radius * (1 + taper * (0.5 - part))
        for step in range(sides):
            angle = step / sides * math.tau + spin
            c, s = math.cos(angle), math.sin(angle)
            flat = 1.0
            if square:
                flat = min(1 / max(abs(c), abs(s)), 1 + 0.32 * square) / (1 + 0.1 * square)
            lump = 1 + 0.035 * noise.noise(seed + Vector((c * 1.3, s * 1.3, part * length * 1.6)))
            points.append(middle + (side * (c * flat * lump * thick + bend.x) + over * (s * flat * lump * thick + bend.y)))
    round_ = math.tau * radius / grain[0]
    for ring in range(rings):
        for step in range(sides):
            n = (step + 1) % sides
            faces.append((ring * sides + step, ring * sides + n, (ring + 1) * sides + n, (ring + 1) * sides + step))
            u0, u1 = slip[0] + step / sides * round_, slip[0] + (step + 1) / sides * round_
            v0, v1 = slip[1] + ring / rings * length / grain[1], slip[1] + (ring + 1) / rings * length / grain[1]
            uvs.append(((u0, v0), (u1, v0), (u1, v1), (u0, v1)))
    shape.add(points, faces, uvs)
    if ends:
        for ring, flip in ((0, True), (rings, False)):
            rim = [points[ring * sides + step] for step in range(sides)]
            corners = [(0.5 + 0.46 * math.cos(step / sides * math.tau + spin * 3), 0.5 + 0.46 * math.sin(step / sides * math.tau + spin * 3)) for step in range(sides)]
            face = tuple(range(sides))
            shape.add(rim, [tuple(reversed(face)) if flip else face], [list(reversed(corners)) if flip else corners], 1)


STRIPS = 5


def board(shape, rng, size, matrix, strip=True, bow=0.0, wear=0.004, along=1.7, kind=0):
    """A sawn board, its length along x: it wears one board of the picture."""
    x, y, z = size[0] / 2, size[1] / 2, size[2] / 2
    b = min(0.006, y * 0.4, z * 0.4)
    outline = [(-y, -z + b), (-y + b, -z), (y - b, -z), (y, -z + b), (y, z - b), (y - b, z), (-y + b, z), (-y, z - b)]
    cuts = max(int(size[0] / 0.8), 1) + 1
    twist, lift = rng.gauss(0, 0.012) if bow else 0.0, rng.uniform(-1, 1) * bow
    points = []
    for cut in range(cuts + 1):
        part = cut / cuts * 2 - 1
        spin = Matrix.Rotation(twist * part, 3, "X")
        for u, v in outline:
            p = spin @ Vector((0, u, v))
            jag = rng.gauss(0, wear) if cut in (0, cuts) else rng.gauss(0, wear * 0.2)
            points.append(matrix @ Vector((part * x + jag, p.y + rng.gauss(0, wear * 0.12), p.z + lift * (1 - part * part))))
    own, slip = rng.randrange(STRIPS), rng.random()
    if strip:
        across = lambda t: (own + 0.06 + 0.88 * t) / STRIPS
    else:
        slip_u = rng.random()
        across = lambda t: slip_u + t * size[1] / 0.9
    reach = [0.0, 0.03, 0.97, 1.0, 1.0, 0.97, 0.03, 0.0]
    faces, uvs = [], []
    for cut in range(cuts):
        for i in range(8):
            j = (i + 1) % 8
            faces.append((cut * 8 + i, (cut + 1) * 8 + i, (cut + 1) * 8 + j, cut * 8 + j))
            v0, v1 = slip + cut / cuts * size[0] / along, slip + (cut + 1) / cuts * size[0] / along
            u0, u1 = across(reach[i]), across(reach[j])
            if i in (3, 7):
                u1 = across(reach[i] + (0.12 if i == 7 else -0.12))
            uvs.append(((u0, v0), (u0, v1), (u1, v1), (u1, v0)))
    last = cuts * 8
    square = [(across(0.5 + p[0] / size[1] * 0.9), slip + p[1] / along) for p in outline]
    faces += [tuple(range(8)), tuple(reversed(range(last, last + 8)))]
    uvs += [square, list(reversed(square))]
    shape.add(points, faces, uvs, kind)


def beam(shape, rng, a, b, wide, tall, hewn=0.004, roll=0.0):
    """A squared timber from `a` to `b`, sawn ends and all."""
    a, b = Vector(a), Vector(b)
    along = (b - a).normalized()
    side = UP.cross(along) if abs(along.z) < 0.98 else Vector((0, 1, 0))
    side = (Matrix.Rotation(roll, 3, along) @ side.normalized()).normalized()
    over = along.cross(side)
    frame = Matrix((along, side, over)).transposed().to_4x4()
    frame.translation = (a + b) / 2
    x, y, z = (b - a).length / 2, wide / 2, tall / 2
    c = min(wide, tall) * 0.07
    outline = [(-y, -z + c), (-y + c, -z), (y - c, -z), (y, -z + c), (y, z - c), (y - c, z), (-y + c, z), (-y, z - c)]
    cuts = max(int(2 * x / 0.6), 1)
    points = [frame @ Vector((-x + 2 * x * cut / cuts, u + rng.gauss(0, hewn), v + rng.gauss(0, hewn))) for cut in range(cuts + 1) for u, v in outline]
    slip = (rng.random(), rng.random())
    run = [0.0]
    for i in range(8):
        p, q = outline[i], outline[(i + 1) % 8]
        run.append(run[-1] + math.hypot(q[0] - p[0], q[1] - p[1]))
    faces, uvs = [], []
    for cut in range(cuts):
        for i in range(8):
            j = (i + 1) % 8
            faces.append((cut * 8 + i, (cut + 1) * 8 + i, (cut + 1) * 8 + j, cut * 8 + j))
            u0, u1 = slip[0] + run[i] / GRAIN[0], slip[0] + run[i + 1] / GRAIN[0]
            v0, v1 = slip[1] + cut / cuts * 2 * x / GRAIN[1], slip[1] + (cut + 1) / cuts * 2 * x / GRAIN[1]
            uvs.append(((u0, v0), (u0, v1), (u1, v1), (u1, v0)))
    shape.add(points, faces, uvs)
    off, big = (rng.uniform(-0.12, 0.12), rng.uniform(-0.12, 0.12)), 0.8 / max(wide, tall)
    corners = [(0.5 + off[0] + p[0] * big, 0.5 + off[1] + p[1] * big) for p in outline]
    last = cuts * 8
    shape.add([points[i] for i in range(8)] + [points[last + i] for i in range(8)], [tuple(range(8)), tuple(reversed(range(8, 16)))], [corners, list(reversed(corners))], 1)


def stone(shape, rng, at, size, turn=0.0, tilt=0.03, metres=1.3):
    """A field stone, roughly squared: a cube's skin pushed in at its corners."""
    n = 4
    frame = turned(at, rng.gauss(0, tilt), rng.gauss(0, tilt), turn)
    seed = Vector((rng.uniform(0, 99), rng.uniform(0, 99), rng.uniform(0, 99)))
    slip = (rng.random(), rng.random())
    half = Vector(size) / 2
    for axis in range(3):
        for hand in (-1, 1):
            points, corners = [], []
            for i in range(n + 1):
                for j in range(n + 1):
                    p = [0.0, 0.0, 0.0]
                    p[axis] = hand
                    p[(axis + 1) % 3], p[(axis + 2) % 3] = i / n * 2 - 1, j / n * 2 - 1
                    p = Vector(p)
                    ball = p.normalized() * 1.32
                    p = p.lerp(ball, 0.42 + 0.1 * noise.noise(seed))
                    p *= 1 + 0.13 * noise.noise(p * 0.9 + seed) + 0.05 * noise.noise(p * 2.6 + seed)
                    p = Vector((p.x * half.x, p.y * half.y, p.z * half.z))
                    points.append(frame @ p)
                    flat = [p[(axis + 1) % 3], p[(axis + 2) % 3]]
                    corners.append((slip[0] + axis * 0.31 + flat[0] / metres, slip[1] + hand * 0.17 + flat[1] / metres))
            faces, uvs = [], []
            for i in range(n):
                for j in range(n):
                    face = (i * (n + 1) + j, (i + 1) * (n + 1) + j, (i + 1) * (n + 1) + j + 1, i * (n + 1) + j + 1)
                    face = face if hand > 0 else tuple(reversed(face))
                    faces.append(face)
                    uvs.append([corners[k] for k in face])
            shape.add(points, faces, uvs)


def wall(shape, rng, a, b, height, thick, course=0.27, batter=0.0):
    """Dry stone from `a` to `b`, standing on z of `a`; `batter` leans it back as it rises."""
    a, b = Vector(a), Vector(b)
    along = (b - a).normalized()
    out = along.cross(UP)
    turn = math.atan2(along.y, along.x)
    long, z, row = (b - a).length, 0.0, 0
    while z < height - 0.05:
        tall = min(course * rng.uniform(0.75, 1.3), height - z)
        if height - z - tall < 0.1:
            tall = height - z
        x = -rng.uniform(0, 0.2)
        while x < long - 0.05:
            wide = min(rng.uniform(0.3, 0.72), long + 0.12 - x)
            if wide > 0.12:
                at = a + along * (x + wide / 2) + UP * (z + tall / 2) - out * batter * z + out * rng.gauss(0, 0.018)
                stone(shape, rng, at, (wide * 1.05, thick * rng.uniform(0.92, 1.15), tall * 1.1), turn + rng.gauss(0, 0.05))
            x += wide
        z += tall
        row += 1


def rod(shape, path, radius, sides=8, closed=False, metres=0.5):
    """A bent iron bar or a rope."""
    path = [Vector(p) for p in path]
    count = len(path)
    points, side = [], None
    for index, at in enumerate(path):
        before = path[index - 1] if index or closed else at
        after = path[(index + 1) % count] if index < count - 1 or closed else at
        along = (after - before).normalized()
        side = along.orthogonal().normalized() if side is None else (side - along * side.dot(along)).normalized()
        over = along.cross(side)
        thick = radius[index] if isinstance(radius, (list, tuple)) else radius
        points += [at + (side * math.cos(step / sides * math.tau) + over * math.sin(step / sides * math.tau)) * thick for step in range(sides)]
    faces, uvs, run = [], [], 0.0
    for index in range(count if closed else count - 1):
        n = (index + 1) % count
        reach = (path[n] - path[index]).length
        for step in range(sides):
            t = (step + 1) % sides
            faces.append((index * sides + step, index * sides + t, n * sides + t, n * sides + step))
            uvs.append(((step / sides * 0.3, run / metres), ((step + 1) / sides * 0.3, run / metres), ((step + 1) / sides * 0.3, (run + reach) / metres), (step / sides * 0.3, (run + reach) / metres)))
        run += reach
    if not closed:
        first, last = tuple(reversed(range(sides))), tuple(range((count - 1) * sides, count * sides))
        faces += [first, last]
        uvs += [[(0.1, 0.1)] * sides] * 2
    shape.add(points, faces, uvs)


def strap(shape, rng, a, b, wide, thick, facing):
    """A flat iron band from `a` to `b`, with a bolt at each end."""
    a, b, facing = Vector(a), Vector(b), Vector(facing).normalized()
    along = (b - a).normalized()
    frame = Matrix((along, facing.cross(along), facing)).transposed().to_4x4()
    frame.translation = (a + b) / 2
    board(shape, rng, ((b - a).length, wide, thick), frame, strip=False, wear=0.0008, along=0.8)
    for end in (a + along * wide * 0.7, b - along * wide * 0.7):
        rod(shape, [end, end + facing * (thick / 2 + 0.014)], wide * 0.2, 6)


def ring(at, radius, axis="z", steps=20):
    c = [(math.cos(i / steps * math.tau) * radius, math.sin(i / steps * math.tau) * radius) for i in range(steps)]
    at = Vector(at)
    return [at + Vector({"z": (u, v, 0), "x": (0, u, v), "y": (u, 0, v)}[axis]) for u, v in c]


def sagging(a, b, sag, steps=12):
    a, b = Vector(a), Vector(b)
    return [a.lerp(b, i / steps) - UP * sag * 4 * (i / steps) * (1 - i / steps) for i in range(steps + 1)]


def scanned(name, folder, parent, matrix, only=None, keep=1.0):
    """A scanned model from Poly Haven, stood at `matrix`, thinned to `keep` of its triangles."""
    from pathlib import Path

    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=str(next(Path(SCANS, folder).glob("*.gltf"))))
    new = [thing for thing in bpy.data.objects if thing not in before]
    bpy.context.view_layer.update()
    placed = {thing: thing.matrix_world.copy() for thing in new}
    kept = []
    for thing in new:
        if thing.type == "MESH" and (only is None or any(word in thing.name for word in only)):
            mesh = thing.data.copy()
            mesh.transform(matrix @ placed[thing])
            made = bpy.data.objects.new(f"{name}_{len(kept)}" if kept else name, mesh)
            bpy.context.scene.collection.objects.link(made)
            made.parent = parent
            if keep < 1:
                thin = made.modifiers.new("Thin", "DECIMATE")
                thin.ratio = keep
            kept.append(made)
    for thing in new:
        bpy.data.objects.remove(thing)
    return kept


for part in ("cabin", "bridge", "jetty", "post", "boat"):
    exec(compile(open(__file__.replace("homestead.py", f"homestead/{part}.py")).read(), f"{part}.py", "exec"))

WEATHERED = {"wooden_barrels": (0.5, 0.8), "wooden_crate": (0.45, 0.85), "wooden_bucket": (0.5, 0.85), "wooden_lantern": (0.55, 0.7)}
for picture in bpy.data.images:
    if max(picture.size) > 1024:
        picture.scale(1024, 1024)
    for name, (saturation, gain) in WEATHERED.items():
        if picture.name.startswith(name) and "_diff" in picture.name and "glass" not in picture.name:
            pixels = np.empty(len(picture.pixels), "f4")
            picture.pixels.foreach_get(pixels)
            pixels = pixels.reshape(-1, 4)
            grey = pixels[:, :3].mean(1, keepdims=True)
            pixels[:, :3] = np.clip((grey + (pixels[:, :3] - grey) * saturation) * gain, 0, 1)
            picture.pixels.foreach_set(pixels.ravel())
            picture.pack()
for thing in list(bpy.data.objects):
    if thing.type == "MESH":
        print(f"{thing.parent.name if thing.parent else '-':12} {thing.name:18} {sum(len(p.vertices) - 2 for p in thing.data.polygons)}")
bpy.ops.export_scene.gltf(filepath=OUT, export_format="GLB", export_yup=True, export_apply=True, export_image_format="JPEG", export_jpeg_quality=88)
