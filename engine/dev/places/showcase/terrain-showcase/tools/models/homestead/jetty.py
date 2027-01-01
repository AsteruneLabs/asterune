def jetty():
    rng = random.Random(15)
    root = model("Jetty")
    timber, deck, iron, rope = (Shape() for _ in range(4))
    LONG, WIDE = 11.4, 2.1
    HEAD = (11.4, 15.2, 4.6)
    SEA = -0.85

    def pile(x, y, tall, low=-6.2, thick=0.125):
        lean = (rng.gauss(0, 0.03), rng.gauss(0, 0.03))
        log(timber, rng, (x + lean[0], y + lean[1], low), (x, y, tall), thick * rng.uniform(0.92, 1.1), 14, -0.08, 0.02)
        return Vector((x, y, tall))

    def planks(x0, x1, wide, skip=()):
        x, index = x0, 0
        while x < x1 - 0.05:
            w = min(rng.uniform(0.15, 0.21), x1 - x)
            if index not in skip:
                sag = rng.gauss(0, 0.004)
                board(deck, rng, (wide + rng.uniform(-0.07, 0.07), w - rng.uniform(0.01, 0.018), 0.042), turned((x + w / 2, rng.gauss(0, 0.018), 0.028 + sag), x=rng.gauss(0, 0.01), z=math.pi / 2 + rng.gauss(0, 0.01)), bow=0.007)
            x += w
            index += 1

    planks(-0.5, LONG, WIDE)
    planks(HEAD[0], HEAD[1], HEAD[2])
    for y in (-0.78, 0.0, 0.78):
        for a, b in ((-0.5, 4.2), (4.0, 8.3), (8.1, LONG + 0.4)):
            beam(timber, rng, (a, y, -0.085), (b, y, -0.085), 0.12, 0.18)
    for y in np.linspace(-HEAD[2] / 2 + 0.25, HEAD[2] / 2 - 0.25, 5):
        beam(timber, rng, (HEAD[0] + 0.02, y, -0.085), (HEAD[1] - 0.03, y, -0.085), 0.12, 0.18)
    tops = {}
    bents = [(x, WIDE / 2 + 0.02) for x in (1.1, 3.65, 6.2, 8.75)] + [(HEAD[0] + 0.25, HEAD[2] / 2 + 0.02), (HEAD[1] - 0.3, HEAD[2] / 2 + 0.02)]
    for index, (x, half) in enumerate(bents):
        deep = -2.2 - 0.9 * index
        for hand in (-1, 1):
            tall = (0.72 if index % 2 else 0.2) + rng.uniform(-0.08, 0.08)
            if index >= 4:
                tall = 0.95 + rng.uniform(-0.1, 0.1)
            tops[index, hand] = pile(x, hand * half, tall, max(deep, -6.2))
            rod(iron, ring((x, hand * half, tall - 0.09), 0.134), 0.012, 6, True)
        for side in (-1, 1):
            beam(timber, rng, (x + side * 0.17, -half - 0.32, -0.27), (x + side * 0.17, half + 0.32, -0.27), 0.1, 0.2)
        for hand in (-1, 1):
            rod(iron, [(x - 0.26, hand * half, -0.27), (x + 0.26, hand * half, -0.27)], 0.016, 6)
        if index:
            a, b = (x - 0.16, -half, -0.45), (x - 0.16, half, -1.75)
            beam(timber, rng, a, b, 0.06, 0.15)
            beam(timber, rng, (x + 0.16, half, -0.45), (x + 0.16, -half, -1.75), 0.06, 0.15)
        if half > 2:
            pile(x, 0.0, -0.36, max(deep, -6.2))
    for index in (1, 2):
        for hand in (-1, 1):
            x0, x1 = bents[index][0], bents[index + 1][0]
            beam(timber, rng, (x0, hand * (WIDE / 2 - 0.12), -1.5), (x1, hand * (WIDE / 2 - 0.12), -0.42), 0.06, 0.14)
    for y in (-1.5, 0.2, 1.5):
        log(timber, rng, (HEAD[1] + 0.1, y, -2.6), (HEAD[1] + 0.06, y, 0.32), 0.085, 12)
    for y in (0.62, 1.08):
        beam(timber, rng, (HEAD[1] + 0.09, y, -2.4), (HEAD[1] + 0.07, y, 0.75), 0.07, 0.08)
    for z in np.arange(-2.1, 0.5, 0.29):
        rod(timber, [(HEAD[1] + 0.08, 0.6, z), (HEAD[1] + 0.08, 1.1, z)], 0.021, 8)
    ends = [tops[4, 1], tops[5, 1]], [tops[4, -1], tops[5, -1]]
    for a, b in ends:
        low = Vector((0, 0, 0.2))
        rod(rope, sagging(a - low, b - low, 0.22, 16), 0.016, 7, False, 0.2)
        for at in (a, b):
            for turn in range(3):
                rod(rope, ring(at - low + UP * (turn * 0.033 - 0.033), 0.143, "z", 18), 0.017, 6, True, 0.2)
    coil = []
    for step in range(130):
        part = step / 130
        angle = part * math.tau * 6.5
        far = 0.25 - 0.13 * ((part * 2) % 1.0)
        coil.append((12.6 + math.cos(angle) * far, -1.75 + math.sin(angle) * far, 0.066 + 0.03 * int(part * 2)))
    rod(rope, coil, 0.016, 6, False, 0.2)
    for x, y in ((13.3, 1.95), (13.3, -1.95), (10.0, 0.88)):
        rod(iron, [(x - 0.045, y, 0.05), (x - 0.045, y, 0.11)], 0.014, 8)
        rod(iron, [(x + 0.045, y, 0.05), (x + 0.045, y, 0.11)], 0.014, 8)
        rod(iron, [(x - 0.13, y, 0.128), (x - 0.05, y, 0.115), (x + 0.05, y, 0.115), (x + 0.13, y, 0.128)], [0.009, 0.015, 0.015, 0.009], 8)
    timber.make("Timber", [DRIFT, ENDS], root)
    deck.make("Deck", BOARDS, root)
    iron.make("Iron", IRON, root)
    rope.make("Rope", ROPE, root)
    scanned("Crate", "wooden_crate_01", root, turned((14.3, -1.55, 0.05), z=0.5), ["crate_01"], 0.5)
    scanned("Barrel", "wooden_barrels_01", root, turned((14.4, 1.4, 0.05), z=1.2) @ Matrix.Translation((0, 0, 0)), ["barrel01"], 0.6)


jetty()
