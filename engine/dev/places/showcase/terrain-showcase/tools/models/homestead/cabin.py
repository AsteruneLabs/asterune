def cabin():
    rng = random.Random(77)
    root = model("Cabin")
    logs, trim, boards, masonry, iron, panes, painted, bark, sod = (Shape() for _ in range(9))
    HALF, FRONT, BACK = 2.65, -2.0, 4.0
    PORCH = 2.0
    FLOOR = 0.62
    R = 0.122
    COURSE = 0.218
    ROWS = 11
    PITCH = math.radians(27)
    WALL = ROWS * COURSE
    slope = math.tan(PITCH)
    RIDGE = FLOOR + WALL + HALF * slope
    BEYOND = 0.34

    side = {
        "front": [(-0.95, 0.0, 0, 8), (0.85, 1.85, 4, 8)],
        "back": [(-0.55, 0.55, 4, 8)],
        "left": [(-0.7, 0.45, 4, 8), (2.05, 3.1, 4, 8)],
        "right": [(0.3, 1.5, 4, 8)],
    }

    def lay(axis, at, low, high, z, holes, row):
        parts = [(low, high)]
        for a, b, first, last in holes:
            if first <= row <= last:
                parts = [p for x, y in parts for p in ((x, min(y, a)), (max(x, b), y)) if p[1] - p[0] > 0.06]
        for x, y in parts:
            a, b = ((x, at, z), (y, at, z)) if axis == "x" else ((at, x, z), (at, y, z))
            log(logs, rng, a, b, R * rng.uniform(0.96, 1.05), 16)

    for row in range(ROWS):
        z = FLOOR + R + row * COURSE
        for y, name in ((FRONT, "front"), (BACK, "back")):
            past = BEYOND + rng.uniform(-0.05, 0.05)
            lay("x", y, -HALF - past, HALF + past, z, side[name], row)
        for x, name in ((-HALF, "left"), (HALF, "right")):
            past = BEYOND + rng.uniform(-0.05, 0.05)
            front = FRONT - (PORCH + 0.45 if row == ROWS - 1 else past)
            lay("y", x, front, BACK + (0.62 if row == ROWS - 1 else past), z + COURSE / 2, side[name], row)
    row = ROWS
    while True:
        z = FLOOR + R + row * COURSE
        reach = (RIDGE - z - 0.02) / slope
        if reach < 0.3:
            break
        for y in (FRONT, BACK):
            log(logs, rng, (-reach, y, z), (reach, y, z), R, 16)
        row += 1
    for x in (-HALF * 0.5, 0.0, HALF * 0.5):
        log(logs, rng, (x, FRONT - PORCH - 0.45, RIDGE - abs(x) * slope - 0.13), (x, BACK + 0.62, RIDGE - abs(x) * slope - 0.13), 0.115, 16)

    edge = FRONT - PORCH + 0.1
    sill = FLOOR + WALL + COURSE * 0.5 - 0.06
    for x in (-HALF, -0.98, 0.98, HALF):
        tall = sill - 0.1 if abs(x) > 2 else sill - 0.18
        stone(masonry, rng, (x, edge, -0.02), (0.44, 0.44, 0.4), rng.uniform(0, 3))
        log(trim, rng, (x, edge, 0.12), (x, edge, tall), 0.105, 14, 0.12)
    log(trim, rng, (-HALF - 0.3, edge, sill - 0.09), (HALF + 0.3, edge, sill - 0.09), 0.115, 16)
    log(trim, rng, (0, edge, sill), (0, edge, RIDGE - 0.2), 0.08, 12)
    for hand in (-1, 1):
        log(trim, rng, (hand * 0.06, edge, sill + 0.12), (hand * 1.25, edge, RIDGE - 1.25 * slope - 0.2), 0.055, 10)
        for x, way in ((hand * HALF, -hand), (hand * 0.98, hand), (hand * 0.98, -hand)):
            log(trim, rng, (x, edge, sill - 0.72), (x + way * 0.56, edge, sill - 0.17), 0.05, 10)
    x = -HALF - 0.12
    while x < HALF + 0.1:
        wide = rng.uniform(0.15, 0.2)
        board(boards, rng, (PORCH + 0.18, wide - 0.012, 0.045), turned((x + wide / 2, FRONT - PORCH / 2 + 0.05, FLOOR - 0.03 + rng.gauss(0, 0.002)), z=math.pi / 2 + rng.gauss(0, 0.003)), bow=0.004)
        x += wide
    for y in (FRONT - 0.25, FRONT - PORCH + 0.18):
        beam(trim, rng, (-HALF - 0.05, y, FLOOR - 0.14), (HALF + 0.05, y, FLOOR - 0.14), 0.14, 0.17)
    rails = [((-HALF, edge), (-0.98, edge)), ((0.98, edge), (HALF, edge)), ((-HALF, edge), (-HALF, FRONT - 0.1)), ((HALF, edge), (HALF, FRONT - 0.1))]
    for a, b in rails:
        a, b = Vector((*a, 0)), Vector((*b, 0))
        beam(trim, rng, a + UP * (FLOOR + 0.86), b + UP * (FLOOR + 0.86), 0.1, 0.07)
        beam(trim, rng, a + UP * (FLOOR + 0.14), b + UP * (FLOOR + 0.14), 0.07, 0.08)
        count = int((b - a).length / 0.145)
        for i in range(1, count):
            at = a.lerp(b, i / count)
            beam(trim, rng, at + UP * (FLOOR + 0.15), at + UP * (FLOOR + 0.85), 0.042, 0.042, 0.0015)

    for i in range(3):
        stone(masonry, rng, (rng.gauss(0, 0.02), FRONT - PORCH - 0.22 - i * 0.34, FLOOR - 0.24 - i * 0.2), (1.75 + i * 0.14, 0.5, 0.26), 0, 0.008)
        for hand in (-0.5, 0.5):
            stone(masonry, rng, (hand, FRONT - PORCH - 0.2 - i * 0.34, FLOOR - 0.5 - i * 0.2), (0.9, 0.42, 0.34), 0, 0.02)

    for a, b in (((-HALF, FRONT), (HALF, FRONT)), ((HALF, FRONT), (HALF, BACK)), ((HALF, BACK), (-HALF, BACK)), ((-HALF, BACK), (-HALF, FRONT))):
        wall(masonry, rng, (*a, -0.75), (*b, -0.75), FLOOR + 0.75, 0.42, 0.3)
    for hand in (-1, 1):
        for y in np.arange(FRONT - PORCH + 0.45, FRONT, 0.55):
            stone(masonry, rng, (hand * HALF, y, 0.12), (0.4, 0.5, 0.5), math.pi / 2)

    low, high, _, last = side["front"][0]
    top = FLOOR + (last + 1) * COURSE + 0.02
    face = FRONT - 0.02
    count = 5
    for i in range(count):
        wide = (high - low - 0.16) / count
        board(painted, rng, (top - FLOOR - 0.1, wide - 0.006, 0.045), turned((low + 0.08 + (i + 0.5) * wide, face, (FLOOR + top) / 2 - 0.02), y=math.pi / 2, z=math.pi / 2), wear=0.001)
    for x in (low + 0.03, high - 0.03):
        beam(painted, rng, (x, FRONT - 0.04, FLOOR), (x, FRONT - 0.04, top + 0.02), 0.13, 0.32, 0.0015)
    beam(painted, rng, (low - 0.1, FRONT - 0.05, top + 0.05), (high + 0.1, FRONT - 0.05, top + 0.05), 0.33, 0.14, 0.0015)
    beam(trim, rng, (low - 0.05, FRONT - 0.06, FLOOR + 0.02), (high + 0.05, FRONT - 0.06, FLOOR + 0.02), 0.34, 0.07)
    for z in (FLOOR + 0.32, top - 0.36):
        strap(iron, rng, (low + 0.09, face - 0.032, z), (high - 0.24, face - 0.032, z), 0.05, 0.007, (0, -1, 0))
    rod(iron, ring((high - 0.17, face - 0.05, FLOOR + 0.98), 0.045, "y"), 0.0065, 8, True)
    strap(iron, rng, (high - 0.17, face - 0.028, FLOOR + 0.9), (high - 0.17, face - 0.028, FLOOR + 1.1), 0.05, 0.005, (0, -1, 0))

    def window(at, turn, wide, tall):
        """Six panes, a sill, and painted boards round it."""
        where = turned(at, z=turn)
        put = lambda size, x, y, z, up=False, kind=painted: board(kind, rng, size, where @ turned((x, y, z), y=math.pi / 2 if up else 0.0, z=0.0 if not up else 0.0, x=math.pi / 2 if not up else 0.0), wear=0.001)
        glass = [where @ Vector((x * wide / 2, 0.05, z * tall / 2)) for x, z in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
        panes.add(glass, [(0, 1, 2, 3)], [[(0, 0), (1, 0), (1, 1), (0, 1)]])
        for x in (-wide / 2, wide / 2):
            beam(painted, rng, where @ Vector((x, 0.0, -tall / 2 - 0.04)), where @ Vector((x, 0.0, tall / 2 + 0.04)), 0.09, 0.26, 0.001)
            put((tall + 0.2, 0.115, 0.026), x + math.copysign(0.055, x), -0.15, 0.0, True)
        for z in (-tall / 2, tall / 2):
            beam(painted, rng, where @ Vector((-wide / 2 - 0.04, 0.0, z)), where @ Vector((wide / 2 + 0.04, 0.0, z)), 0.26, 0.08, 0.001)
        put((wide + 0.42, 0.125, 0.03), 0, -0.16, tall / 2 + 0.075)
        beam(painted, rng, where @ Vector((-wide / 2 - 0.17, -0.15, -tall / 2 - 0.05)), where @ Vector((wide / 2 + 0.17, -0.15, -tall / 2 - 0.05)), 0.16, 0.05, 0.001)
        beam(painted, rng, where @ Vector((0, 0.03, -tall / 2)), where @ Vector((0, 0.03, tall / 2)), 0.05, 0.045, 0.0005)
        for z in (-tall / 6, tall / 6):
            beam(painted, rng, where @ Vector((-wide / 2, 0.03, z)), where @ Vector((wide / 2, 0.03, z)), 0.04, 0.024, 0.0005)

    for name, at, turn in (("front", (None, FRONT), 0.0), ("back", (None, BACK), math.pi), ("left", (-HALF, None), -math.pi / 2), ("right", (HALF, None), math.pi / 2)):
        for low, high, first, last in side[name]:
            if first == 0:
                continue
            shift = COURSE / 2 if name in ("left", "right") else 0.0
            bottom, top = FLOOR + first * COURSE + shift, FLOOR + (last + 1) * COURSE + shift
            middle = (low + high) / 2
            window((middle if at[0] is None else at[0], middle if at[1] is None else at[1], (bottom + top) / 2), turn, high - low - 0.12, top - bottom - 0.12)

    EAVES, y0, y1 = 0.62, FRONT - PORCH - 0.5, BACK + 0.68
    reach = (HALF + EAVES) / math.cos(PITCH)
    for hand in (-1, 1):
        lie = turned((0, 0, RIDGE + 0.02), y=hand * PITCH)
        y = y0
        while y < y1:
            wide = min(rng.uniform(0.17, 0.24), y1 - y + 0.02)
            board(boards, rng, (reach, wide - 0.008, 0.032), lie @ turned((hand * reach / 2, y + wide / 2, 0.0), z=rng.gauss(0, 0.002)))
            y += wide
        for sheet in range(2):
            y = y0 - 0.05
            while y < y1:
                wide = rng.uniform(0.35, 0.6)
                out = reach + rng.uniform(0.035, 0.1) - sheet * 0.02
                board(bark, rng, (0.5, min(wide, y1 + 0.05 - y), 0.008), lie @ turned((hand * (out - 0.25), y + wide / 2, 0.024 + sheet * 0.009)), strip=False, bow=0.012, wear=0.012, along=0.9)
                y += wide * 0.93
        n, m = 26, 46
        points, corners = [], []
        for i in range(n + 1):
            for j in range(m + 1):
                u, v = i / n, j / m
                a, b = u * (reach - 0.09), y0 + 0.02 + v * (y1 - y0 - 0.04)
                rim = min((1 - u) * (reach - 0.09), v * (y1 - y0), (1 - v) * (y1 - y0))
                high = 0.17 * min(1.0, rim / 0.13) ** 0.5
                high += (0.045 * noise.noise(Vector((a * 1.1 + hand * 9, b * 1.1, 3))) + 0.02 * noise.noise(Vector((a * 4 + hand * 9, b * 4, 7)))) * min(1.0, rim / 0.2)
                points.append(lie @ Vector((hand * a, b, 0.036 + max(high, 0.0))))
                corners.append((a / 1.5 + hand * 0.37, b / 1.5))
        faces = []
        for i in range(n):
            for j in range(m):
                f = (i * (m + 1) + j, (i + 1) * (m + 1) + j, (i + 1) * (m + 1) + j + 1, i * (m + 1) + j + 1)
                faces.append(f if hand > 0 else tuple(reversed(f)))
        sod.add(points, faces, [[corners[k] for k in f] for f in faces])
        hold = lie @ Vector((hand * (reach - 0.03), 0, 0.1))
        log(trim, rng, (hold.x, y0 - 0.06, hold.z), (hold.x, y1 + 0.06, hold.z), 0.068, 12)
        for y in np.linspace(y0 + 0.5, y1 - 0.5, 7):
            base = lie @ Vector((hand * (reach - 0.55), y, -0.05))
            tip = lie @ Vector((hand * (reach + 0.09), y, -0.055))
            rod(trim, [base, tip, tip + Vector((hand * 0.045, 0, 0.1)), tip + Vector((hand * 0.01, 0, 0.27))], [0.036, 0.036, 0.034, 0.024], 8)
        for y in (y0 - 0.02, y1 + 0.02):
            up = lie @ turned((hand * (reach / 2 - 0.09), y + math.copysign(0.02 if hand > 0 else 0.045, y - 1), 0.05), x=math.pi / 2)
            board(boards, rng, (reach + 0.34, 0.24, 0.032), up, wear=0.002)
    grass = Shape()
    for index in range(11000):
        hand = rng.choice((-1, 1))
        hangs = index % 9 == 0
        a, b = reach - rng.uniform(0.0, 0.16) if hangs else rng.uniform(0.02, reach - 0.14), rng.uniform(y0 + 0.08, y1 - 0.08)
        if not hangs and noise.noise(Vector((a * 0.9 + hand * 5, b * 0.9, 1))) < rng.uniform(-0.75, 0.1):
            continue
        lie = Matrix.Translation(Vector((0, 0, RIDGE + 0.02))) @ Matrix.Rotation(hand * PITCH, 4, "Y")
        base = lie @ Vector((hand * a, b, 0.15))
        turn = rng.uniform(0, math.tau)
        lean = Vector((math.cos(turn), math.sin(turn), 0)) * rng.uniform(0.15, 0.7) + Vector((hand * (0.75 if hangs else 0.25), 0, 0))
        tall, wide = rng.uniform(0.12, 0.34), rng.uniform(0.008, 0.014)
        across = Vector((-lean.y, lean.x, 0)).normalized() * wide / 2
        droop = 0.75 if hangs else 0.3
        mid = base + UP * tall * 0.55 + lean * tall * 0.4
        tip = base + UP * tall * (0.85 - droop) + lean * tall * 1.05
        kind = rng.random()
        u = (rng.randrange(40, 54) if kind < 0.42 else rng.randrange(24, 40) if kind < 0.6 else rng.randrange(0, 24)) + 0.5
        lower, upper, point = [((u + side * 0.36) / 64, v) for side, v in ((-1, 0.02), (1, 0.02))], [((u + side * 0.36) / 64, 0.6) for side in (1, -1)], (u / 64, 0.97)
        grass.add([base - across, base + across, mid + across * 0.8, mid - across * 0.8, tip], [(0, 1, 2, 3), (3, 2, 4)], [lower + upper, [upper[1], upper[0], point]])

    cx, cy = 0.62, 1.9
    foot = RIDGE - cx * slope - 0.15
    for z in np.arange(foot, RIDGE + 0.95, 0.19):
        for dx, dy, turn in ((0, -0.27, 0), (0, 0.27, 0), (-0.27, 0, 1), (0.27, 0, 1)):
            for part in (-0.17, 0.17):
                at = (cx + dx + (0 if turn else part), cy + dy + (part if turn else 0), z)
                stone(masonry, rng, at, (0.38, 0.24, 0.22), turn * math.pi / 2, 0.03)
    for dx in (-0.24, 0.24):
        for dy in (-0.24, 0.24):
            stone(masonry, rng, (cx + dx, cy + dy, RIDGE + 1.1), (0.16, 0.16, 0.17), 0)
    stone(masonry, rng, (cx, cy, RIDGE + 1.23), (0.98, 0.98, 0.1), 0.1, 0.02)

    for row in range(9):
        y = 1.0
        while y < 3.5:
            r = rng.uniform(0.045, 0.085)
            z = 0.1 + row * 0.125 + rng.gauss(0, 0.012)
            if y < 1.0 + row * 0.05 or y > 3.5 - row * 0.06:
                y += 2 * r
                continue
            log(trim, rng, (HALF + 0.3 + rng.gauss(0, 0.015), y, z), (HALF + 0.3 + 0.4 + rng.gauss(0, 0.02), y, z), r, 7 + rng.randrange(3), 0.0, 0.0)
            y += 2 * r * 0.98
    for x in (HALF + 0.4, HALF + 0.62):
        beam(trim, rng, (x, 0.85, 0.02), (x, 3.65, 0.02), 0.08, 0.08)
    for y in (0.9, 3.6):
        log(trim, rng, (HALF + 0.52, y, -0.3), (HALF + 0.52, y, 1.35), 0.04, 9)
    for x in (0.45, 1.95):
        stone(masonry, rng, (x + 0.12, FRONT - 0.42, FLOOR + 0.18), (0.2, 0.34, 0.4), 0, 0.02)
    board(boards, rng, (2.0, 0.36, 0.06), turned((1.32, FRONT - 0.42, FLOOR + 0.42)), strip=False)

    logs.make("Logs", [TIMBER, ENDS], root)
    trim.make("Trim", [TIMBER, ENDS], root)
    boards.make("Boards", BOARDS, root)
    masonry.make("Masonry", STONE, root, 50)
    iron.make("Iron", IRON, root)
    painted.make("Painted", PAINT, root)
    bark.make("BirchBark", BARK, root)
    sod.make("Sod", SOD, root, 60, False)
    grass.make("RoofGrass", BLADES, root, 180, False)
    panes.make("Glow", PANE, root, 40, False)
    scanned("Lamp", "Lantern_01", root, Matrix.Translation((-1.25, FRONT - 0.42, FLOOR + 0.02)) @ Matrix.Scale(1.25, 4), ["Lantern_01"], 0.25)
    scanned("Barrel", "wooden_barrels_01", root, Matrix.Translation((HALF + 0.55, FRONT + 0.35, -0.02)), ["barrel01"], 0.6)
    scanned("Bucket", "wooden_bucket_01", root, Matrix.Translation((2.25, FRONT - 0.42, FLOOR)), None, 0.7)


cabin()
