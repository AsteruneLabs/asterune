PANE_WIDE, PANE_TALL, PANE_OUT = 0.072, 0.118, 0.0915


def post(name, lantern, scale):
    rng = random.Random(len(name))
    root = model(name)
    timber, iron, masonry = Shape(), Shape(), Shape()
    beam(timber, rng, (0, 0, -0.7), (0, 0, 2.42), 0.135, 0.135, 0.003)
    beam(timber, rng, (0, 0, 2.41), (0, 0, 2.47), 0.19, 0.19, 0.002)
    for index in range(6 if name == "Lantern" else 0):
        turn = index / 6 * math.tau + rng.uniform(-0.2, 0.2)
        stone(masonry, rng, (math.cos(turn) * 0.19, math.sin(turn) * 0.19, 0.0), (0.25, 0.2, 0.22), turn, 0.15)
    z = 2.2
    rod(iron, [(0.06, 0, z), (0.5, 0, z), (0.56, 0, z + 0.012), (0.585, 0, z + 0.045), (0.565, 0, z + 0.075), (0.535, 0, z + 0.065)], [0.011] * 3 + [0.009, 0.008, 0.007], 8)
    rod(iron, [(0.075 + 0.33 * (1 - math.cos(t)), 0, z - 0.34 + 0.33 * math.sin(t)) for t in np.linspace(0, math.pi / 2, 14)], 0.0085, 8)
    rod(iron, [(0.155 + 0.062 * (1 - t / 9.5) * math.cos(t), 0, z - 0.095 + 0.062 * (1 - t / 9.5) * math.sin(t)) for t in np.linspace(-0.6, 7.4, 26)], 0.0055, 6)
    strap(iron, rng, (0.071, 0, z - 0.5), (0.071, 0, z + 0.1), 0.05, 0.007, (1, 0, 0))
    hook = Vector((0.47, 0, z + 0.011))
    timber.make("Timber", [DRIFT, ENDS], root)
    iron.make("Iron", IRON, root)
    if masonry.at:
        masonry.make("Masonry", STONE, root, 50)
    parts = scanned("Lamp", lantern, root, Matrix.Scale(scale, 4), None, 0.3 if lantern == "Lantern_01" else 0.8)
    at = hook - UP * (max(v.co.z for part in parts for v in part.data.vertices) - 0.006)
    for part in parts:
        part.data.transform(Matrix.Translation(at))
    light = Shape()
    if lantern == "Lantern_01":
        rod(light, [at + UP * 0.115 * scale, at + UP * 0.13 * scale, at + UP * 0.165 * scale, at + UP * 0.2 * scale], [0.008 * scale, 0.017 * scale, 0.012 * scale, 0.002], 8)
        light.make("Glow", FLAME, root)
        parts[-1].data.materials.clear()
        parts[-1].data.materials.append(AMBER)
        return
    for side in range(4):
        turn = turned(at, z=side * math.pi / 2)
        corners = [turn @ Vector((x * PANE_WIDE, -PANE_OUT, 0.175 + y * PANE_TALL)) for x, y in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
        light.add(corners, [(0, 1, 2, 3)], [[(0, 0), (1, 0), (1, 1), (0, 1)]])
    light.make("Glow", LIT, root, 40, False)


post("Lantern", "wooden_lantern_01", 1.0)
post("Lantern_Sea", "Lantern_01", 1.35)
