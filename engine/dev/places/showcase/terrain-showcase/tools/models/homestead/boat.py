def boat():
    """A clinker rowing boat; z = 0 is its waterline and +x its bow."""
    rng = random.Random(3)
    root = model("Boat")
    outside, inside, wood = Shape(), Shape(), Shape()

    def corners(faces, uvs):
        return [[uvs[i] for i in face] for face in faces]
    long, strakes, stations = 2.15, 7, 22

    def section(t, part):
        """From the keel (0) to the sheer (1)."""
        fine = 1 - abs(t) ** (2.3 if t > 0 else 5.0)
        beam = 0.74 * max(fine, 0.0) ** (0.75 if t > 0 else 0.5) + 0.012
        keel = -0.17 + 0.30 * max(t, 0) ** 5
        sheer = 0.36 + 0.24 * max(t, 0) ** 2.2 + 0.06 * max(-t, 0) ** 2
        y = beam * math.sin(part * math.pi / 2) ** 0.72
        z = keel + (sheer - keel) * (1 - math.cos(part * math.pi / 2)) ** 0.86
        return Vector((t * long, y, z))

    ts = [-0.94 + 1.94 * i / stations for i in range(stations + 1)]
    for hand in (-1, 1):
        for strake in range(strakes):
            low, high = strake / strakes, (strake + 1) / strakes
            for shape, inset in ((outside, 0.0), (inside, 0.022)):
                points, uvs, faces = [], [], []
                for t in ts:
                    a, b = section(t, low), section(t, min(high + 0.02, 1.0))
                    a.y = max(a.y + (0.013 if strake else 0.0) - inset, 0.0)
                    b.y = max(b.y - inset, 0.0)
                    a.z += inset * 0.6
                    for p in (a, b):
                        points.append((p.x, p.y * hand, p.z))
                    own = (strake * 2 % 5 + hand) % 5
                    uvs += [((own + 0.06) / 5, t * long / 1.7), ((own + 0.94) / 5, t * long / 1.7)]
                for i in range(stations):
                    face = (2 * i, 2 * i + 2, 2 * i + 3, 2 * i + 1)
                    faces.append(face if (hand < 0) == (inset == 0.0) else tuple(reversed(face)))
                shape.add(points, faces, corners(faces, uvs))
        rail = [section(t, 1.0) for t in ts]
        rod(wood, [(p.x, p.y * hand, p.z + 0.005) for p in rail], [0.024] * len(rail), 6)
    for t in np.linspace(-0.85, 0.72, 11):
        for hand in (-1, 1):
            rib = [section(t, part) for part in np.linspace(0.05, 0.98, 8)]
            rod(wood, [(p.x, (p.y - 0.032) * hand, p.z + 0.02) for p in rib], [0.012] * 8, 4)
    back = [section(ts[0], part) for part in np.linspace(0, 1, 9)]
    outline = [(p.x, p.y, p.z) for p in back] + [(p.x, -p.y, p.z) for p in reversed(back[1:])]
    outside.add(outline, [tuple(range(len(outline)))], [[(p[2] * 0.6, p[1] * 0.6) for p in outline]])
    inside.add([(p[0] + 0.03, p[1], p[2]) for p in outline], [tuple(reversed(range(len(outline))))], [[(p[2] * 0.6, p[1] * 0.6) for p in reversed(outline)]])
    rod(wood, [section(t, 0) + Vector((0, 0, -0.018)) for t in ts] + [Vector((long + 0.03, 0, 0.36)), Vector((long + 0.03, 0, 0.66))], [0.03] * (len(ts) + 2), 6)
    for t in (-0.68, -0.12, 0.42):
        p = section(t, 0.72)
        board(wood, rng, (2 * p.y - 0.04, 0.24, 0.03), turned((p.x, 0, p.z + 0.05), z=math.pi / 2), wear=0.001)
    for part in (-0.24, 0.0, 0.24):
        board(wood, rng, (2.6, 0.17, 0.018), turned((-0.15, part, -0.075)), wear=0.001)
    for hand in (-1, 1):
        a, b = Vector((0.95, hand * 0.2, 0.27)), Vector((-1.45, hand * 0.33, 0.31))
        rod(wood, [a, a.lerp(b, 0.5), b], [0.02, 0.023, 0.02], 7)
        board(wood, rng, (0.62, 0.13, 0.016), turned((-1.62, hand * 0.34, 0.31), z=-hand * 0.05), wear=0.001)
    outside.make("Hull", HULL, root, 35, False)
    inside.make("Lining", LINING, root, 35, False)
    wood.make("Fittings", DRIFT, root, 45)


boat()
