#!/usr/bin/env python3
"""Rebuilds the interface icons in `assets/icons/` from Phosphor.

    python3 dev/tools/class-icons/interface.py        # from engine

The class icons are Phosphor's duotone set; the interface icons around them
(the ribbon, menus, panels, the HUD) are drawn from the same set, so a toolbar
and the Explorer beside it read as one family. `INTERFACE` names the Phosphor
glyph for each icon; the icon keeps its own name, so nothing that asks for it
changes. Duotone is the default weight: an outline with its closed shapes
filled at 0.2, which the atlas keeps as coverage and every tint then colours.

`KEPT` is drawn by hand and left alone: the window buttons match the desktop's
own, the view-cube faces are solid shapes, not pictures, and `view-*` is a cube
with the face a camera view looks at filled.

A new name has to be declared where every icon is, in
`crates/project-assets/src/assets.rs` (appended: the order is the atlas index)
and in `assets/scripts/ui/Icons.astra`; this run says which are missing.
"""

import argparse
import pathlib
import re
import sys

sys.dont_write_bytecode = True

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import custom
from build import ASSETS_RS, CORE, ICONS_ASTRA, phosphor_dir

OUT = CORE / "assets/icons"

KEPT = {
    "window-minimize", "window-maximize", "window-restore", "mark-top", "mark-left", "mark-right",
    "device-landscape", "view-front", "view-back", "view-left", "view-right", "view-top", "view-bottom",
}

INTERFACE = {
    "arrow-down": "arrow-down",
    "arrow-left": "arrow-left",
    "chevron": ("regular", "caret-right"),
    "chevron-down": ("regular", "caret-down"),
    "chevron-left": ("regular", "caret-left"),
    "chevron-up": ("regular", "caret-up"),
    "collapse": ("regular", "caret-double-up"),
    "home": "house",
    "menu": "list",
    "leave": "sign-out",
    "save": "floppy-disk",
    "folder": "folder",
    "download": "download-simple",
    "cloud-download": "cloud-arrow-down",
    "import": "tray-arrow-down",
    "export": "export",
    "clipboard": "clipboard",
    "copy": "copy",
    "cut": "scissors",
    "duplicate": "copy-simple",
    "trash": "trash",
    "broom": "broom",
    "rename": "pencil-simple",
    "edit": "pencil-simple-line",
    "undo": "arrow-u-up-left",
    "redo": "arrow-u-up-right",
    "reset": "arrow-counter-clockwise",
    "sync": "arrows-clockwise",
    "shared": "share-network",
    "box": "package",
    "assets": "folders",
    "link": "link",
    "cursor": "cursor",
    "arrow-move": "arrows-out-cardinal",
    "arrow-rotate": "arrow-clockwise",
    "arrow-resize": ("regular", "arrows-out-simple"),
    "drop": "arrow-line-down",
    "select-all": "selection-all",
    "group": "bounding-box",
    "ungroup": "selection-slash",
    "anchor": "anchor-simple",
    "lock": "lock",
    "grid": "grid-four",
    "magnet": "magnet",
    "collision": ("regular", "arrows-in-line-horizontal"),
    "mirror": "flip-horizontal",
    "target": "crosshair",
    "focus": "crosshair-simple",
    "mesh": "polygon",
    "terrain": "mountains",
    "flag": "flag",
    "material": "wall",
    "palette": "palette",
    "toolbox": "toolbox",
    "light": "lightbulb",
    "spot-light": "flashlight",
    "panel-light": "lamp",
    "decal": "projector-screen",
    "probe": "sphere",
    "probe-grid": "cube-focus",
    "fog": "cloud-fog",
    "sparkle": "sparkle",
    "bake": "sun-horizon",
    "search": "magnifying-glass",
    "filter": "funnel",
    "fullscreen": "corners-out",
    "perspective": "perspective",
    "pin": "map-pin",
    "graphics": "monitor",
    "camera": "camera",
    "gallery": "images",
    "screenshot": "frame-corners",
    "video": "video-camera",
    "tree": "tree-view",
    "panel-left": "sidebar-simple",
    "panel-bottom": "square-half-bottom",
    "open-external": "arrow-square-out",
    "layout": "layout",
    "sliders": "sliders-horizontal",
    "terminal": "terminal-window",
    "code": "code",
    "bold": "text-b",
    "italic": ("regular", "text-italic"),
    "strikethrough": ("regular", "text-strikethrough"),
    "code-block": "code-block",
    "line-numbers": ("regular", "list-numbers"),
    "quote": "quotes",
    "list-bullets": ("regular", "list-bullets"),
    "book": "book-open",
    "gear": "gear",
    "wrench": "wrench",
    "keyboard": "keyboard",
    "combine": "stack",
    "info": "info",
    "warning": "warning",
    "error": "x-circle",
    "success": "check-circle",
    "check": ("regular", "check"),
    "close": ("regular", "x"),
    "plus": ("regular", "plus"),
    "clock": "clock",
    "bell": "bell",
    "spinner": ("regular", "circle-notch"),
    "play": "play",
    "pause": "pause",
    "stop": "stop",
    "recording": "record",
    "skip-start": "skip-back",
    "skip-end": "skip-forward",
    "step-back": "caret-line-left",
    "step-forward": "caret-line-right",
    "loop": "repeat",
    "key": "diamond",
    "key-add": "custom:key-add",
    "autokey": "record",
    "timeline": "film-strip",
    "onion": "stack-simple",
    "ik": "line-segments",
    "rig": "person-arms-spread",
    "mute": "prohibit",
    "person": "user",
    "person-add": "user-plus",
    "people": "users",
    "chat": "chat-circle-text",
    "send": "paper-plane-right",
    "audio": "speaker-high",
    "voice": "microphone",
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--phosphor", help="Phosphor's assets/duotone directory")
    args = parser.parse_args()
    duotone = phosphor_dir(args.phosphor)

    def read(glyph, weight="duotone"):
        suffix = "" if weight == "regular" else f"-{weight}"
        return (duotone.parent / weight / f"{glyph}{suffix}.svg").read_text()

    drawn = {"key-add": custom.composite(read("diamond"), "plus")}

    for name, source in INTERFACE.items():
        if isinstance(source, tuple):
            svg = read(source[1], source[0])
        elif source.startswith("custom:"):
            svg = drawn[source.removeprefix("custom:")]
        else:
            svg = read(source)
        svg = svg.replace('fill="currentColor"', 'fill="#FFFFFF"')
        (OUT / f"{name}.svg").write_text(svg + "\n")

    on_disk = {path.stem for path in OUT.glob("*.svg")}
    stray = sorted(on_disk - set(INTERFACE) - KEPT)
    if stray:
        print(f"on disk but not in INTERFACE or KEPT: {stray}")
    declared_rs = set(re.findall(r'^\s*"([a-z0-9-]+)",$', ASSETS_RS.read_text(), re.M))
    declared_astra = set(re.findall(r'^\s*(?:\["([a-z0-9-]+)"\]|([a-z0-9]+)) = true,$', ICONS_ASTRA.read_text(), re.M))
    declared_astra = {a or b for a, b in declared_astra}
    for where, declared in (("assets.rs", declared_rs), ("Icons.astra", declared_astra)):
        missing = sorted(set(INTERFACE) - declared)
        if missing:
            print(f"not declared in {where}: {missing}")
    print(f"{len(INTERFACE)} interface icons")


if __name__ == "__main__":
    main()
