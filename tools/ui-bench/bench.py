#!/usr/bin/env python3
from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

try:
    from PIL import Image, ImageChops
except ImportError:
    sys.exit("ui-bench needs Pillow: pip install --user pillow")

ROOT = Path(__file__).resolve().parents[2]
CORE = ROOT / "engine"
DESIGN = ROOT / "tools/ui-bench/references"
OUT = ROOT / "target/ui-bench"

DEPARTURES: dict[str, str] = {
    "segmented": "no track at all: WinUI's own shape, each cell bordered on its own",
    "litenav": "cells take an icon slot and a larger corner",
}

GLOBAL_DEPARTURE = (
    "Three that apply to every case at once, so none is called out per case.\n"
    "\n"
    "Neutrals are brand-tinted and darker than the design's sampled greys, which\n"
    "adds a constant few points to every `drift` below. See `neutral()` in\n"
    "ui/Tokens.astra.\n"
    "\n"
    "The design's three blues — the WinUI accent `#005FB8`, the sky `#60CDFF` and\n"
    "the marker `#31B5FF` — are one brand ramp now, so anything coloured differs\n"
    "from the drawing by a hue rather than by a few points. See `brand()` in the\n"
    "same file.\n"
    "\n"
    "And corners are larger throughout. That lights up `worst` wherever a corner\n"
    "is: it is the 99th percentile, and a corner is exactly where a handful of\n"
    "pixels differ a great deal."
)

def run_captures() -> None:
    gallery = OUT / "gallery"
    shutil.rmtree(gallery, ignore_errors=True)
    gallery.mkdir(parents=True, exist_ok=True)
    result = subprocess.run(
        [
            "cargo", "test", "-p", "asterune-engine", "--lib", "ui_bench::capture_ui_bench",
            "--", "--ignored", "--nocapture",
        ],
        cwd=CORE,
        env={**os.environ, "ASTERUNE_CAPTURE": str(gallery)},
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        sys.stderr.write(result.stdout[-4000:])
        sys.stderr.write(result.stderr[-4000:])
        sys.exit("capture failed: ui_bench::capture_ui_bench")

def load(path: Path) -> Image.Image:
    return Image.open(path).convert("RGB")

def captures() -> dict[str, Image.Image]:
    found: dict[str, Image.Image] = {}
    gallery = OUT / "gallery"
    if gallery.is_dir():
        for path in sorted(gallery.glob("*.png")):
            if not path.stem.startswith("_"):
                found[path.stem] = load(path)
    return found

def compare(reference: Image.Image, capture: Image.Image) -> tuple[dict[str, float], Image.Image]:
    if reference.size != capture.size:
        capture = capture.crop((0, 0, *reference.size))
        padded = Image.new("RGB", reference.size, (5, 5, 6))
        padded.paste(capture, (0, 0))
        capture = padded

    difference = ImageChops.difference(reference, capture).convert("L")
    values = sorted(difference.tobytes())
    count = len(values)
    drift = sum(values) / count
    worst = values[int(count * 0.99)]

    ref_grey = reference.convert("L").tobytes()
    cap_grey = capture.convert("L").tobytes()
    ink = [i for i, value in enumerate(ref_grey) if value > 24]
    if ink:
        cover = sum(1 for i in ink if cap_grey[i] > 24) / len(ink)
    else:
        cover = 1.0

    amplified = difference.point(lambda value: min(255, value * 6))
    width, height = reference.size
    sheet = Image.new("RGB", (width, height * 3 + 8), (0, 0, 0))
    sheet.paste(reference, (0, 0))
    sheet.paste(capture, (0, height + 4))
    sheet.paste(amplified, (0, height * 2 + 8))
    return {"cover": cover, "drift": drift, "worst": worst}, sheet

def main() -> int:
    parser = argparse.ArgumentParser(description="Measure the interface against the design.")
    parser.add_argument("cases", nargs="*", help="case ids to check; default is all of them")
    parser.add_argument("--no-render", action="store_true", help="use the captures already on disk")
    parser.add_argument("--zoom", type=int, default=1, help="scale the diff sheets by this factor")
    args = parser.parse_args()

    wanted = set(args.cases) or None
    if not args.no_render:
        run_captures()

    rendered = captures()
    if not rendered:
        sys.exit("nothing rendered; drop --no-render")

    OUT.mkdir(parents=True, exist_ok=True)
    rows: list[tuple[str, dict[str, float] | None]] = []
    for case in sorted(rendered):
        if wanted and case not in wanted:
            continue
        reference_path = DESIGN / f"{case}.png"
        if not reference_path.is_file():
            rows.append((case, None))
            continue
        scores, sheet = compare(load(reference_path), rendered[case])
        if args.zoom > 1:
            sheet = sheet.resize(
                (sheet.width * args.zoom, sheet.height * args.zoom), Image.NEAREST
            )
        sheet.save(OUT / f"{case}.diff.png")
        rows.append((case, scores))

    print(f"{'case':<16}{'cover':>8}{'drift':>8}{'worst':>8}   diff")
    for case, scores in rows:
        if scores is None:
            print(f"{case:<16}{'—':>8}{'—':>8}{'—':>8}   (no reference in tools/ui-bench/references/)")
            continue
        print(
            f"{case:<16}{scores['cover'] * 100:>7.1f}%{scores['drift']:>8.1f}"
            f"{scores['worst']:>8.1f}   {(OUT / f'{case}.diff.png').relative_to(ROOT)}"
        )
    departed = [case for case, scores in rows if scores is not None and case in DEPARTURES]
    print("\nby design:")
    for case in departed:
        print(f"  {case:<14} {DEPARTURES[case]}")
    print("  " + GLOBAL_DEPARTURE.replace("\n", "\n  "))
    print(
        "\nGlyph shapes always differ: the design is set in Segoe UI and the engine\n"
        "in IBM Plex Sans, which is a deliberate choice, so `drift` never reaches 0\n"
        "on a case with words in it. Read `cover` and the diff picture for geometry."
    )
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
