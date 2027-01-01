#!/usr/bin/env python3
"""Draws the Assets panel's folder icons (engine/assets/icons/folder/).

    python3 engine/dev/tools/folder-icons/build.py [--phosphor <package/assets>] [--preview <file.html>]

Every icon is one folder: a back sheet with its tab in a half tone, a solid
front sheet with a hairline gap above it, and an emblem cut clean through the
front so the plate it stands on shows inside. White coverage only, like every
other icon: Studio tints it the folder's colour, so the tones are opacities.

Emblems are Phosphor's fill weight (fetched with `npm pack`, or pass
`--phosphor` with the package's `assets` directory), or one drawn here when
Phosphor's reads badly that small. Writes the SVGs, and the folder block of
names in `crates/project-assets/src/assets.rs` and in
`assets/scripts/ui/Icons.astra`. `AssetLooks.astra` names them for people.

`--preview` writes a page of every icon on Studio's plates in both themes.
"""

import argparse
import base64
import pathlib
import re
import subprocess
import sys
import tarfile
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[4]
OUT = ROOT / "engine/assets/icons/folder"
ASSETS_RS = ROOT / "crates/project-assets/src/assets.rs"
ICONS_ASTRA = ROOT / "engine/assets/scripts/ui/Icons.astra"
PHOSPHOR = "@phosphor-icons/core@2.1.1"
BEGIN, END = "BEGIN folder icons", "END folder icons"

BACK = (
    "M24,64 A24,24 0 0 1 48,40 H92 C99,40 104,42 109,47 L121,59 C124,62 128,64 134,64 "
    "H208 A24,24 0 0 1 232,88 V192 A24,24 0 0 1 208,216 H48 A24,24 0 0 1 24,192 Z"
)
FRONT = (
    "M24,112 A24,24 0 0 1 48,88 H208 A24,24 0 0 1 232,112 V192 "
    "A24,24 0 0 1 208,216 H48 A24,24 0 0 1 24,192 Z"
)
BACK_TONE = 0.42
GAP = 6
EMBLEM_SIZE = 92
EMBLEM_CENTRE = 153

MATERIAL_BALL = (
    '<circle cx="128" cy="128" r="104" fill="INK"/>'
    '<ellipse cx="90" cy="86" rx="30" ry="19" transform="rotate(-40 90 86)" fill="HOLE"/>'
    '<path d="M204.8,141.5 A78,78 0 0 1 141.5,204.8" fill="none" stroke="HOLE" stroke-width="14" stroke-linecap="round"/>'
)

WAVEFORM = "".join(
    f'<rect x="{25 + i * 44}" y="{128 - h / 2}" width="30" height="{h}" rx="15" fill="INK"/>'
    for i, h in enumerate((76, 148, 204, 124, 66))
)

CODE = (
    '<path d="M84,72 L28,128 L84,184 M172,72 L228,128 L172,184 M150,52 L106,204" fill="none" '
    'stroke="INK" stroke-width="30" stroke-linecap="round" stroke-linejoin="round"/>'
)

LETTERS = (
    '<path d="M24,200 L78,56 L132,200 M46,150 H110" fill="none" stroke="INK" stroke-width="28" '
    'stroke-linecap="round" stroke-linejoin="round"/>'
    '<circle cx="186" cy="162" r="34" fill="none" stroke="INK" stroke-width="26"/>'
    '<path d="M220,118 V200" fill="none" stroke="INK" stroke-width="26" stroke-linecap="round"/>'
)

ICONS = {
    "plain": None,
    "images": "mountains",
    "materials": MATERIAL_BALL,
    "texture-graphs": "graph",
    "audio": WAVEFORM,
    "videos": "play",
    "fonts": LETTERS,
    "lighting": "lightbulb",
    "bakes": "stack",
    "baked-lighting": "sun-horizon",
    "music": "music-notes",
    "palette": "palette",
    "interface": "cursor",
    "characters": "person-simple",
    "animations": "person-simple-run",
    "weapons": "sword",
    "environment": "globe-hemisphere-west",
    "nature": "tree-evergreen",
    "props": "cube",
    "vehicles": "car",
    "effects": "sparkle",
    "fire": "fire",
    "cinematics": "film-slate",
    "maps": "map-trifold",
    "gameplay": "game-controller",
    "scripts": CODE,
    "decals": "sticker",
    "favourites": "star-four",
    "economy": "coins",
    "levels": "flag",
    "power": "lightning",
    "sky": "sun",
    "rewards": "trophy",
    "experiments": "flask",
}


def phosphor_dir(given):
    if given:
        return pathlib.Path(given)
    work = pathlib.Path(tempfile.mkdtemp(prefix="phosphor-"))
    subprocess.run(["npm", "pack", "-q", PHOSPHOR], cwd=work, check=True, stdout=subprocess.DEVNULL)
    with tarfile.open(next(work.glob("*.tgz"))) as archive:
        archive.extractall(work, filter="data")
    return work / "package/assets"


def emblem_cut(source, phosphor):
    """The emblem in black on the mask, with its own holes white again."""
    if source.startswith("<"):
        body = source.replace("INK", "#000000").replace("HOLE", "#FFFFFF")
    else:
        svg = (phosphor / "fill" / f"{source}-fill.svg").read_text()
        body = re.search(r"<svg[^>]*>(.*)</svg>", svg, re.S).group(1)
    scale = EMBLEM_SIZE / 208
    x, y = 128 - 128 * scale, EMBLEM_CENTRE - 128 * scale
    return f'<g fill="#000000" transform="translate({x:.2f} {y:.2f}) scale({scale:.4f})">{body}</g>'


def draw(source, phosphor):
    whole = '<rect width="256" height="256" fill="#FFFFFF"/>'
    region = 'maskUnits="userSpaceOnUse" x="0" y="0" width="256" height="256"'
    defs = (
        f'<mask id="gap" {region}>{whole}'
        f'<path d="{FRONT}" fill="#000000" stroke="#000000" stroke-width="{2 * GAP}"/></mask>'
    )
    front = f'<path d="{FRONT}"/>'
    if source is not None:
        defs += f'<mask id="emblem" {region}>{whole}{emblem_cut(source, phosphor)}</mask>'
        front = f'<path d="{FRONT}" mask="url(#emblem)"/>'
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="#FFFFFF">'
        f'<defs>{defs}</defs><path d="{BACK}" opacity="{BACK_TONE}" mask="url(#gap)"/>{front}</svg>\n'
    )


def replace_block(path, lines, indent):
    text = path.read_text()
    pattern = re.compile(rf"(^[ \t]*(?://|--) {BEGIN}[^\n]*\n)(.*?)(^[ \t]*(?://|--) {END}[^\n]*$)", re.S | re.M)
    if not pattern.search(text):
        sys.exit(f"{path}: no '{BEGIN}' / '{END}' block to write into")
    body = "".join(f"{indent}{line}\n" for line in lines)
    path.write_text(pattern.sub(lambda m: m.group(1) + body + m.group(3), text, count=1))


PREVIEW_COLOURS = [
    "#D1A878", "#6FA8FF", "#F4A259", "#6CCB7E", "#F48FB1", "#4FD1C5", "#A48BFF", "#F2C14E", "#F2676B", "#9AA8C7",
]
THEMES = {"Ink": ("#171425", "#1E1B2E", "#EDEAF8"), "Paper": ("#F7F6FD", "#FFFFFF", "#15122A")}


def preview(drawn):
    def tinted(svg, colour, px):
        uri = "data:image/svg+xml;base64," + base64.b64encode(svg.encode()).decode()
        mask = f"url({uri}) center/contain no-repeat"
        return f'<i style="width:{px}px;height:{px}px;background:{colour};-webkit-mask:{mask};mask:{mask}"></i>'

    parts = []
    for theme, (panel, raised, text) in THEMES.items():
        parts.append(f'<section style="background:{panel};color:{text}"><h2>{theme}</h2><div class="grid">')
        for index, (name, svg) in enumerate(drawn.items()):
            colour = PREVIEW_COLOURS[index % len(PREVIEW_COLOURS)]
            parts.append(
                f'<figure><div class="plate" style="background:radial-gradient(circle at 50% 45%, {colour}1f, transparent 90%), {raised}">'
                f'{tinted(svg, colour, 44)}</div>'
                f'<div class="small">{tinted(svg, colour, 16)}{tinted(svg, colour, 20)}{tinted(svg, colour, 28)}</div>'
                f'<figcaption>{name}</figcaption></figure>'
            )
        parts.append("</div></section>")
    style = (
        "body{margin:0;font:11px system-ui,sans-serif}section{padding:16px;border-radius:8px;margin-bottom:12px}h2{margin:0 0 8px;font-size:13px}"
        ".grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(96px,1fr));gap:12px}"
        "figure{margin:0;display:flex;flex-direction:column;align-items:center;gap:5px}"
        ".plate{width:88px;height:88px;border-radius:6px;display:grid;place-items:center;border:1px solid #8884}"
        ".small{display:flex;gap:6px;align-items:center}i{display:block}figcaption{opacity:.7}"
    )
    return f"<!doctype html><html><head><style>{style}</style></head><body>{''.join(parts)}</body></html>"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--phosphor", help="the Phosphor package's assets directory")
    parser.add_argument("--preview", help="also write a page of every icon here")
    args = parser.parse_args()
    phosphor = phosphor_dir(args.phosphor)
    drawn = {name: draw(source, phosphor) for name, source in ICONS.items()}

    OUT.mkdir(parents=True, exist_ok=True)
    for stale in OUT.glob("*.svg"):
        if stale.stem not in drawn:
            stale.unlink()
    for name, svg in drawn.items():
        (OUT / f"{name}.svg").write_text(svg)
    (OUT / "LICENSE").write_text((phosphor.parent / "LICENSE").read_text())
    replace_block(ASSETS_RS, [f'"folder/{name}",' for name in drawn], " " * 8)
    replace_block(ICONS_ASTRA, [f'["folder/{name}"] = true,' for name in drawn], "\t")
    if args.preview:
        pathlib.Path(args.preview).write_text(preview(drawn))
    print(f"{len(drawn)} folder icons")


if __name__ == "__main__":
    main()
