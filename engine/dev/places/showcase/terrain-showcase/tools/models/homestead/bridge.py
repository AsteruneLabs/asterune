def bridge():
    rng = random.Random(5)
    root = model("Bridge")
    timber, deck, masonry, iron = (Shape() for _ in range(4))
    SPAN, WIDE = 15.4, 2.5
    HALF, POST, TALL = 6.9, 2.35, 2.05
    lift = lambda x: 0.16 * (1 - (2 * x / SPAN) ** 2)
    for hand in (-1, 1):
        y = hand * (WIDE / 2 + 0.16)
        beam(timber, rng, (-HALF - 0.45, y, lift(-HALF) - 0.36), (0.35, y, lift(0) - 0.36), 0.24, 0.3)
        beam(timber, rng, (-0.35, y + hand * 0.002, lift(0) - 0.362), (HALF + 0.45, y + hand * 0.002, lift(HALF) - 0.362), 0.236, 0.296)
        top = lift(0) + TALL - 0.36
        beam(timber, rng, (-POST - 0.12, y, top), (POST + 0.12, y, top), 0.22, 0.24)
        for end in (-1, 1):
            beam(timber, rng, (end * (HALF + 0.05), y, lift(HALF) - 0.25), (end * (POST + 0.02), y, top - 0.03), 0.22, 0.26)
            beam(timber, rng, (end * POST, y, lift(POST) - 0.56), (end * POST, y, top + 0.17), 0.24, 0.22)
            beam(timber, rng, (end * (POST - 0.08), y, lift(0) - 0.24), (0.0 + end * 0.12, y, top - 0.12), 0.13, 0.14)
            beam(timber, rng, (end * 4.55, y, lift(4.5) - 0.24), (end * (POST + 0.1), y, top - 0.72), 0.13, 0.14)
            for side in (-1, 1):
                strap(iron, rng, (end * POST, y + side * 0.128, lift(POST) - 0.6), (end * POST, y + side * 0.128, lift(POST) + 0.12), 0.07, 0.01, (0, side, 0))
                strap(iron, rng, (end * (POST + 0.05), y + side * 0.124, top - 0.32), (end * (POST - 0.38), y + side * 0.124, top + 0.0), 0.06, 0.009, (0, side, 0))
                strap(iron, rng, (end * (HALF - 0.4), y + side * 0.128, lift(HALF) - 0.36), (end * (HALF + 0.3), y + side * 0.128, lift(HALF) - 0.36), 0.07, 0.01, (0, side, 0))
        for side in (-1, 1):
            strap(iron, rng, (-0.32, y + side * 0.128, lift(0) - 0.36), (0.32, y + side * 0.128, lift(0) - 0.36), 0.09, 0.01, (0, side, 0))
    for x in (-POST * 2, -POST, 0.0, POST, POST * 2):
        z = lift(x) - 0.6
        long = WIDE / 2 + (0.95 if abs(x) == POST else 0.42)
        beam(timber, rng, (x, -long, z), (x, long, z), 0.2, 0.2)
        if abs(x) == POST:
            for hand in (-1, 1):
                beam(timber, rng, (x, hand * (long - 0.1), z + 0.08), (x, hand * (WIDE / 2 + 0.25), lift(0) + 0.95), 0.1, 0.11)
    for y in (-0.9, -0.3, 0.3, 0.9):
        for a, b in ((-SPAN / 2, -2.5), (-2.6, 2.6), (2.5, SPAN / 2)):
            beam(timber, rng, (a, y, lift(a) - 0.26), (b, y, lift(b) - 0.26), 0.14, 0.3)
    x = -SPAN / 2 - 0.25
    while x < SPAN / 2 + 0.2:
        wide = rng.uniform(0.2, 0.27)
        lean = math.atan(-8 * 0.16 * (x + wide / 2) / SPAN**2)
        board(deck, rng, (WIDE + rng.uniform(-0.06, 0.02), wide - 0.014, 0.065), turned((x + wide / 2, rng.gauss(0, 0.012), lift(x + wide / 2) - 0.07 + rng.gauss(0, 0.003)), y=-lean, z=math.pi / 2 + rng.gauss(0, 0.007)), bow=0.004)
        x += wide
    for hand in (-1, 1):
        y = hand * (WIDE / 2 - 0.12)
        beam(timber, rng, (-SPAN / 2, y, lift(HALF) + 0.02), (0.1, y, lift(0) + 0.02), 0.12, 0.1)
        beam(timber, rng, (-0.1, y + 0.001, lift(0) + 0.02), (SPAN / 2, y + 0.001, lift(HALF) + 0.02), 0.118, 0.1)
        y = hand * (WIDE / 2 + 0.02)
        for z in (0.55, 1.02):
            for a, b in ((-HALF - 0.75, -2.3), (-2.4, 2.4), (2.3, HALF + 0.75)):
                beam(timber, rng, (a, y, lift(a) + z), (b, y, lift(b) + z), 0.06, 0.13)
        for x in (-HALF - 0.7, -4.6, 4.6, HALF + 0.7):
            low = -0.9 if abs(x) > HALF else -0.45
            beam(timber, rng, (x, y + hand * 0.08, lift(x) + low), (x, y + hand * 0.08, lift(x) + 1.12), 0.12, 0.12)
    for end in (-1, 1):
        for layer in range(2):
            x = end * (HALF - 0.1 + layer * 0.55)
            a, b = (x, -WIDE / 2 - 0.5, -2.5), (x, WIDE / 2 + 0.5, -2.5)
            wall(masonry, rng, a if end < 0 else b, b if end < 0 else a, 1.98, 0.6, 0.34, 0.1 if layer == 0 else 0.0)
        for hand in (-1, 1):
            a = Vector((end * (HALF - 0.05), hand * (WIDE / 2 + 0.5), -2.4))
            b = a + Vector((end * 1.9, hand * 0.65, 0.35))
            wall(masonry, rng, a if end * hand < 0 else b, b if end * hand < 0 else a, 2.05, 0.55, 0.32)
        for step in range(3):
            stone(masonry, rng, (end * (SPAN / 2 + 0.42 + step * 0.05), -0.8 + step * 0.8, -0.2), (0.6, 0.86, 0.3), 0.05)
    timber.make("Timber", [DRIFT, ENDS], root)
    deck.make("Deck", BOARDS, root)
    masonry.make("Masonry", STONE, root, 50)
    iron.make("Iron", IRON, root)


bridge()
