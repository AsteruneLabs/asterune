#!/usr/bin/env python3
"""Draws the engine's input glyphs (engine/assets/icons/glyph/) and keeps
their names in assets::icons::VECTOR_SOURCES, between the glyph markers.

`Input:GetGlyph(action)` (crates/runtime/src/input_actions.rs, `glyph`)
names these pictures; its GLYPH_ICONS lists the same names. White on
transparent, 256 units square, like the other icons, so an ImageLabel tints
them. Run it again after changing a drawing:

    python3 engine/dev/tools/glyphs/build.py
"""

from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
OUT = ROOT / "engine/assets/icons/glyph"
SOURCES = ROOT / "crates/project-assets/src/assets.rs"

STROKE = 'fill="none" stroke="#FFFFFF" stroke-linecap="round" stroke-linejoin="round"'


def svg(*parts: str) -> str:
    body = "".join(parts)
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">{body}</svg>\n'


def ring() -> str:
    """A face button's round body."""
    return (
        '<circle cx="128" cy="128" r="100" fill="#FFFFFF" opacity="0.2"/>'
        f'<circle cx="128" cy="128" r="100" {STROKE} stroke-width="12"/>'
    )


def mark(d: str, width: int = 18) -> str:
    return f'<path d="{d}" {STROKE} stroke-width="{width}"/>'


LETTERS = {
    "A": "M96 172 L128 84 L160 172 M108 140 H148",
    "B": "M104 172 V84 H134 A22 22 0 0 1 134 128 H104 M134 128 H140 A22 22 0 0 1 140 172 H104",
    "X": "M98 88 L158 168 M158 88 L98 168",
    "Y": "M98 88 L128 128 L158 88 M128 128 V170",
    "L": "M106 88 V168 H154",
    "R": "M104 168 V88 H138 A22 22 0 0 1 138 132 H104 M132 132 L158 168",
}


def face(letter: str) -> str:
    return svg(ring(), mark(LETTERS[letter]))


def mouse(highlight: str) -> str:
    body = "M128 36 C84 36 64 64 64 104 V164 C64 204 92 224 128 224 C164 224 192 204 192 164 V104 C192 64 172 36 128 36 Z"
    parts = [f'<path d="{body}" {STROKE} stroke-width="14"/>', mark("M64 112 H192 M128 36 V112", 12)]
    fills = {
        "left": "M128 43 C90 43 71 68 71 104 V105 H121 V43 Z",
        "right": "M128 43 C166 43 185 68 185 104 V105 H135 V43 Z",
    }
    if highlight in fills:
        parts.append(f'<path d="{fills[highlight]}" fill="#FFFFFF"/>')
    if highlight == "middle" or highlight == "wheel":
        parts.append('<rect x="116" y="60" width="24" height="40" rx="12" fill="#FFFFFF"/>')
    if highlight == "wheel":
        parts.append(mark("M216 72 L232 92 M216 72 L200 92 M216 72 V120 M216 184 L232 164 M216 184 L200 164 M216 184 V136", 10))
    if highlight == "move":
        parts.append(mark("M20 128 H52 M20 128 L34 114 M20 128 L34 142 M236 128 H204 M236 128 L222 114 M236 128 L222 142", 10))
    return svg(*parts)


def dpad(arm: str) -> str:
    cross = "M100 28 H156 V100 H228 V156 H156 V228 H100 V156 H28 V100 H100 Z"
    arms = {
        "up": '<rect x="106" y="34" width="44" height="66" fill="#FFFFFF"/>',
        "down": '<rect x="106" y="156" width="44" height="66" fill="#FFFFFF"/>',
        "left": '<rect x="34" y="106" width="66" height="44" fill="#FFFFFF"/>',
        "right": '<rect x="156" y="106" width="66" height="44" fill="#FFFFFF"/>',
    }
    return svg(
        f'<path d="{cross}" fill="#FFFFFF" opacity="0.2"/>',
        f'<path d="{cross}" {STROKE} stroke-width="12"/>',
        arms[arm],
    )


def stick(letter: str, pressed: bool) -> str:
    parts = [
        f'<circle cx="128" cy="128" r="104" {STROKE} stroke-width="12"/>',
        '<circle cx="128" cy="128" r="72" fill="#FFFFFF" opacity="0.2"/>',
        f'<circle cx="128" cy="128" r="72" {STROKE} stroke-width="10"/>',
        mark(LETTERS[letter], 16),
    ]
    if pressed:
        parts.insert(1, '<circle cx="128" cy="128" r="104" fill="#FFFFFF" opacity="0.35"/>')
    return svg(*parts)


def shoulder(letter: str) -> str:
    body = "M40 176 V120 C40 92 64 76 96 76 H160 C192 76 216 92 216 120 V176 Z"
    return svg(
        f'<path d="{body}" fill="#FFFFFF" opacity="0.2"/>',
        f'<path d="{body}" {STROKE} stroke-width="12"/>',
        f'<g transform="translate(128 128) scale(0.6) translate(-128 -128)">{mark(LETTERS[letter], 24)}</g>',
    )


def trigger(letter: str) -> str:
    body = "M72 220 V96 C72 52 96 32 128 32 C160 32 184 52 184 96 V220 Z"
    return svg(
        f'<path d="{body}" fill="#FFFFFF" opacity="0.2"/>',
        f'<path d="{body}" {STROKE} stroke-width="12"/>',
        f'<g transform="translate(128 140) scale(0.75) translate(-128 -128)">{mark(LETTERS[letter], 20)}</g>',
    )


def pill(inner: str) -> str:
    return svg(
        '<rect x="40" y="76" width="176" height="104" rx="52" fill="#FFFFFF" opacity="0.2"/>',
        f'<rect x="40" y="76" width="176" height="104" rx="52" {STROKE} stroke-width="12"/>',
        inner,
    )


def generic(position: str) -> str:
    dots = {"north": (128, 64), "south": (128, 192), "west": (64, 128), "east": (192, 128)}
    parts = []
    for name, (x, y) in dots.items():
        if name == position:
            parts.append(f'<circle cx="{x}" cy="{y}" r="40" fill="#FFFFFF"/>')
        else:
            parts.append(f'<circle cx="{x}" cy="{y}" r="34" {STROKE} stroke-width="12"/>')
    return svg(*parts)


GLYPHS = {
    "key": svg(
        '<rect x="28" y="40" width="200" height="176" rx="32" fill="#FFFFFF" opacity="0.2"/>',
        f'<rect x="28" y="40" width="200" height="176" rx="32" {STROKE} stroke-width="14"/>',
        f'<rect x="52" y="58" width="152" height="124" rx="20" {STROKE} stroke-width="8" opacity="0.6"/>',
    ),
    "mouse-left": mouse("left"),
    "mouse-right": mouse("right"),
    "mouse-middle": mouse("middle"),
    "mouse-move": mouse("move"),
    "mouse-wheel": mouse("wheel"),
    "dpad-up": dpad("up"),
    "dpad-down": dpad("down"),
    "dpad-left": dpad("left"),
    "dpad-right": dpad("right"),
    "stick-left": stick("L", False),
    "stick-right": stick("R", False),
    "stick-left-press": stick("L", True),
    "stick-right-press": stick("R", True),
    "shoulder-left": shoulder("L"),
    "shoulder-right": shoulder("R"),
    "trigger-left": trigger("L"),
    "trigger-right": trigger("R"),
    "start": pill(mark("M96 108 H160 M96 128 H160 M96 148 H160", 12)),
    "select": pill(
        f'<rect x="92" y="100" width="44" height="36" rx="6" {STROKE} stroke-width="10"/>'
        '<rect x="120" y="120" width="44" height="36" rx="6" fill="#FFFFFF"/>'
    ),
    "xbox/a": face("A"),
    "xbox/b": face("B"),
    "xbox/x": face("X"),
    "xbox/y": face("Y"),
    "playstation/cross": svg(ring(), mark("M92 92 L164 164 M164 92 L92 164")),
    "playstation/circle": svg(ring(), f'<circle cx="128" cy="128" r="42" {STROKE} stroke-width="18"/>'),
    "playstation/square": svg(ring(), f'<rect x="88" y="88" width="80" height="80" rx="4" {STROKE} stroke-width="18"/>'),
    "playstation/triangle": svg(ring(), mark("M128 82 L174 162 H82 Z")),
    "switch/a": face("A"),
    "switch/b": face("B"),
    "switch/x": face("X"),
    "switch/y": face("Y"),
    "generic/south": generic("south"),
    "generic/east": generic("east"),
    "generic/west": generic("west"),
    "generic/north": generic("north"),
}

BEGIN = "        // BEGIN glyphs (generated by engine/dev/tools/glyphs/build.py)\n"
END = "        // END glyphs\n"


def main() -> None:
    for name, text in GLYPHS.items():
        path = OUT / f"{name}.svg"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    names = "".join(f'        "glyph/{name}",\n' for name in GLYPHS)
    source = SOURCES.read_text()
    block = BEGIN + names + END
    if BEGIN in source:
        start = source.index(BEGIN)
        end = source.index(END) + len(END)
        source = source[:start] + block + source[end:]
    else:
        anchor = '        "eye-slash",\n    ];'
        assert anchor in source, "the icon list's end moved; append the glyph block by hand"
        source = source.replace(anchor, '        "eye-slash",\n' + block + "    ];", 1)
    SOURCES.write_text(source)
    print(f"{len(GLYPHS)} glyphs")


if __name__ == "__main__":
    main()
