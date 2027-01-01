#!/usr/bin/env python3
"""Builds Studio's emoji: one Twemoji sheet and the Astra list that indexes it.

    python3 engine/dev/tools/emoji/build.py <download-folder>

The download folder caches what is fetched (Unicode's emoji-test.txt, CLDR's
English annotations and the Twemoji PNGs), so a rebuild works offline. It
writes `engine/assets/emoji/twemoji.png` and `engine/assets/studio/ui/EmojiData.astra`.

Twemoji is by Twitter, Inc. and other contributors, licensed CC-BY 4.0; see
`engine/assets/emoji/LICENSE`.
"""

import json
import os
import sys
import urllib.error
import urllib.request

from PIL import Image

TWEMOJI = "15.1.0"
EMOJI_TEST = "https://unicode.org/Public/emoji/15.1/emoji-test.txt"
ANNOTATIONS = "https://cdn.jsdelivr.net/npm/cldr-annotations-full@44.1.0/annotations/en/annotations.json"
PNG = f"https://cdn.jsdelivr.net/gh/jdecked/twemoji@{TWEMOJI}/assets/72x72/{{}}.png"

CELL = 72
COLUMNS = 24

GROUPS = [
    ("smileys", "Smileys & Emotion", {None: None}),
    ("people", "People & Body", {
        "hand-fingers-open": None, "hand-fingers-partial": None, "hand-single-finger": None,
        "hand-fingers-closed": None, "hands": None, "body-parts": 6,
    }),
    ("nature", "Animals & Nature", {
        "animal-mammal": 16, "animal-bird": 4, "animal-marine": 4, "animal-bug": 4,
        "plant-flower": 6, "plant-other": 6,
    }),
    ("food", "Food & Drink", {"food-fruit": 8, "food-vegetable": 4, "food-prepared": 8, "food-sweet": 6, "drink": 6}),
    ("travel", "Travel & Places", {
        "place-geographic": 4, "transport-air": 4, "sky & weather": 22,
    }),
    ("activities", "Activities", {"event": 14, "award-medal": None, "sport": 6, "game": 6}),
    ("objects", "Objects", {
        "sound": 4, "computer": 8, "light & video": 4, "book-paper": 4, "writing": 4,
        "office": 8, "lock": 4, "tool": 10, "science": 2,
    }),
    ("symbols", "Symbols", {
        "warning": 6, "arrow": 8, "other-symbol": 16, "alphanum": 6, "geometric": 10,
    }),
]

QUICK = ["👍", "❤️", "😂", "🎉", "👀", "🔥", "✅", "👏", "😮", "😢", "🙏", "🚀"]

SKIN = {0x1F3FB, 0x1F3FC, 0x1F3FD, 0x1F3FE, 0x1F3FF}


def fetch(url, path):
    if not os.path.exists(path):
        with urllib.request.urlopen(url, timeout=60) as response:
            data = response.read()
        with open(path, "wb") as out:
            out.write(data)
    with open(path, "rb") as handle:
        return handle.read()


def emoji_test(cache):
    """(group, subgroup, emoji, codepoints, name) for each fully-qualified emoji."""
    text = fetch(EMOJI_TEST, os.path.join(cache, "emoji-test.txt")).decode("utf-8")
    group = subgroup = ""
    out = []
    for line in text.splitlines():
        if line.startswith("# group:"):
            group = line.split(":", 1)[1].strip()
        elif line.startswith("# subgroup:"):
            subgroup = line.split(":", 1)[1].strip()
        elif line and not line.startswith("#"):
            codes, rest = line.split(";", 1)
            status, rest = rest.split("#", 1)
            if status.strip() != "fully-qualified":
                continue
            points = [int(code, 16) for code in codes.split()]
            if SKIN & set(points):
                continue
            emoji, _version, name = rest.strip().split(" ", 2)
            out.append((group, subgroup, emoji, points, name))
    return out


def twemoji_name(points):
    if 0x200D not in points:
        points = [point for point in points if point != 0xFE0F]
    return "-".join(f"{point:x}" for point in points)


def twemoji_file(cache, points):
    """The cached PNG, under either name Twemoji may give it (or None)."""
    names = [twemoji_name(points), "-".join(f"{point:x}" for point in points)]
    for name in dict.fromkeys(names):
        path = os.path.join(cache, "png", f"{name}.png")
        try:
            fetch(PNG.format(name), path)
            return path
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise
    return None


def bleed(sheet):
    """Gives clear pixels their neighbours' colour, so filtering the sheet
    straight (not premultiplied) leaves no dark or tinted fringe."""
    import numpy

    pixels = numpy.asarray(sheet).astype(numpy.float32)
    alpha = pixels[..., 3:4] / 255.0
    colour = pixels[..., :3] * alpha
    weight = alpha.copy()
    for _ in range(2):
        for axis in (0, 1):
            for step in (1, -1):
                colour = colour + numpy.roll(colour, step, axis=axis) * 0.5
                weight = weight + numpy.roll(weight, step, axis=axis) * 0.5
    spread = numpy.where(weight > 0.05, colour / numpy.maximum(weight, 1e-6), 0.0)
    spread = numpy.round(spread / 8.0) * 8.0
    clear = pixels[..., 3] == 0
    pixels[..., :3][clear] = spread[clear]
    return Image.fromarray(numpy.clip(pixels, 0, 255).astype(numpy.uint8), "RGBA")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    cache = os.path.abspath(sys.argv[1])
    os.makedirs(os.path.join(cache, "png"), exist_ok=True)
    root = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "..", ".."))

    every = emoji_test(cache)
    words = json.loads(fetch(ANNOTATIONS, os.path.join(cache, "annotations.json")))["annotations"]["annotations"]

    chosen = []
    for key, title, quotas in GROUPS:
        taken = {}
        for group, subgroup, emoji, points, name in every:
            if group != title:
                continue
            quota_key = None if None in quotas else subgroup
            if quota_key not in quotas and emoji not in QUICK:
                continue
            if quota_key not in quotas:
                chosen.append((key, emoji, points, name))
                continue
            quota = quotas[quota_key]
            count = taken.get(subgroup, 0)
            if quota is not None and count >= quota and emoji not in QUICK:
                continue
            taken[subgroup] = count + 1
            chosen.append((key, emoji, points, name))
    seen = {emoji for _, emoji, _, _ in chosen}
    missing = [emoji for emoji in QUICK if emoji not in seen]
    if missing:
        sys.exit(f"quick reactions not in the sheet: {missing}")

    found = []
    for entry in chosen:
        if twemoji_file(cache, entry[2]):
            found.append(entry)
        else:
            print(f"no Twemoji for {entry[1]} {entry[3]}: left out")
    chosen = found
    rows = (len(chosen) + COLUMNS - 1) // COLUMNS
    sheet = Image.new("RGBA", (COLUMNS * CELL, rows * CELL), (0, 0, 0, 0))
    lines = []
    for index, (key, emoji, points, name) in enumerate(chosen):
        file = twemoji_file(cache, points)
        picture = Image.open(file).convert("RGBA")
        if picture.size != (CELL, CELL):
            picture = picture.resize((CELL, CELL), Image.LANCZOS)
        sheet.paste(picture, ((index % COLUMNS) * CELL, (index // COLUMNS) * CELL))
        bare = emoji.replace("️", "")
        keywords = (words.get(emoji) or words.get(bare) or {}).get("default", [])
        extra = " ".join(word for word in keywords if word.lower() not in name.lower())
        lines.append(f'\t{{ "{emoji}", "{name}", "{extra}", "{key}" }},')

    sheet = bleed(sheet)
    out = os.path.join(root, "engine", "assets", "emoji", "twemoji.png")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    sheet.save(out, optimize=True)

    groups = ", ".join(f'{{ id = "{key}", label = "{title}" }}' for key, title, _ in GROUPS)
    quick = ", ".join(f'"{emoji}"' for emoji in QUICK)
    astra = "\n".join([
        "--!strict",
        "-- GENERATED by engine/dev/tools/emoji/build.py; do not edit.",
        f"-- Twemoji {TWEMOJI} (CC-BY 4.0), names from Unicode, keywords from CLDR.",
        "-- Each entry: the emoji, its name, more words to find it by, its group.",
        "-- Its place in the list is its cell in `asterune://emoji`.",
        "",
        "return table.freeze({",
        f"\tcell = {CELL},",
        f"\tcolumns = {COLUMNS},",
        f"\tgroups = {{ {groups} }},",
        f"\tquick = {{ {quick} }},",
        "\tlist = {",
        *[f"\t{line}" for line in lines],
        "\t},",
        "})",
        "",
    ])
    with open(os.path.join(root, "engine", "assets", "studio", "ui", "EmojiData.astra"), "w") as handle:
        handle.write(astra)
    print(f"{len(chosen)} emoji, sheet {sheet.size[0]}x{sheet.size[1]}, {os.path.getsize(out)} bytes")


if __name__ == "__main__":
    main()
