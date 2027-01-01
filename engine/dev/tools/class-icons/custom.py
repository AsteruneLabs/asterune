"""Studio's own class icons, for what Phosphor has no picture of.

Drawn the way Phosphor draws its own composites (`folder-lock`, `user-gear`): the
base glyph at full size, a small badge in the bottom-right corner at the same 16px
stroke on the same 256 grid, and the base cut away around the badge so the two
never touch. The base is Phosphor's own duotone path, read out of the package, so
a composite and its plain sibling in the next row are the same drawing.

Every badge is a stroke drawing at Phosphor's regular weight, with its closed
shape filled at Phosphor's duotone opacity, 0.2.
"""

import math
import re

STROKE = 16
DUO = 0.2
GAP = 12


class Badge:
    """A badge's strokes, and the cut the base gets around them.

    The cut follows the badge's own outline, widened by `GAP` on every side, rather
    than a box round it: a box took a square notch out of a window's fill and read as
    a hole. An open badge (brackets, arrows) also blanks the box between its strokes,
    or the base's lines would run through the gaps in it.
    """

    def __init__(self, strokes, closed=(), box=None):
        self.strokes = strokes
        self.closed = closed
        self.box = box

    def drawing(self):
        parts = [f'<path d="{d}" opacity="{DUO}"/>' for d in self.closed]
        for d in list(self.closed) + list(self.strokes):
            parts.append(
                f'<path d="{d}" fill="none" stroke="#FFFFFF" stroke-width="{STROKE}" '
                'stroke-linecap="round" stroke-linejoin="round"/>'
            )
        return "".join(parts)

    def cut(self):
        parts = []
        for d in list(self.closed) + list(self.strokes):
            fill = "#000000" if d in self.closed else "none"
            parts.append(
                f'<path d="{d}" fill="{fill}" stroke="#000000" stroke-width="{STROKE + 2 * GAP}" '
                'stroke-linecap="round" stroke-linejoin="round"/>'
            )
        if self.box:
            x0, y0, x1, y1 = self.box
            parts.append(f'<rect x="{x0}" y="{y0}" width="{x1 - x0}" height="{y1 - y0}" rx="12" fill="#000000"/>')
        return "".join(parts)


def line(d):
    """A lone stroke at Phosphor's weight, for drawing that is not a badge."""
    return (
        f'<path d="{d}" fill="none" stroke="#FFFFFF" stroke-width="{STROKE}" '
        'stroke-linecap="round" stroke-linejoin="round"/>'
    )


BADGES = {
    "play": Badge([], closed=["M172 164 L236 202 L172 240 Z"]),
    "code": Badge(["M184 168 L158 198 L184 228", "M216 168 L242 198 L216 228"], box=(166, 168, 234, 228)),
    "sync": Badge(
        ["M160 178 H236", "M218 160 L236 178 L218 196", "M236 222 H160", "M178 204 L160 222 L178 240"],
        box=(160, 160, 236, 240),
    ),
    "bolt": Badge(["M214 150 L172 204 H220 L186 246"]),
    "user": Badge(
        ["M162 244 C170 222 230 222 238 244"],
        closed=["M200 190 m-20 0 a20 20 0 1 0 40 0 a20 20 0 1 0 -40 0"],
    ),
    "lock": Badge(["M178 196 V184 A22 22 0 0 1 222 184 V196"], closed=["M162 196 H238 V242 H162 Z"]),
    "plus": Badge(["M204 164 V240", "M166 202 H242"], box=(166, 164, 242, 240)),
}


def phosphor_body(svg):
    """The inner paths of a Phosphor duotone SVG, with its fill made white."""
    inner = re.search(r"<svg[^>]*>(.*)</svg>", svg, re.S).group(1)
    return inner.replace('fill="currentColor"', 'fill="#FFFFFF"')


def composite(base_svg, badge, extra=""):
    badge = BADGES[badge]
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="#FFFFFF">'
        '<defs><mask id="cut" maskUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">'
        f'<rect width="256" height="256" fill="#FFFFFF"/>{badge.cut()}</mask></defs>'
        f'<g mask="url(#cut)">{phosphor_body(base_svg)}{extra}</g>{badge.drawing()}</svg>'
    )


def cube(cx, cy, r):
    """An isometric cube in Phosphor's `cube` drawing: the hexagon, the top face's
    two edges and the near vertical edge, and the left face in the duotone tone."""
    dx, dy = r * math.cos(math.pi / 6), r / 2
    top, ur, lr = (cx, cy - r), (cx + dx, cy - dy), (cx + dx, cy + dy)
    bottom, ll, ul = (cx, cy + r), (cx - dx, cy + dy), (cx - dx, cy - dy)
    p = lambda *pts: " ".join(f"{'M' if i == 0 else 'L'}{x:.1f} {y:.1f}" for i, (x, y) in enumerate(pts))
    hexagon = p(top, ur, lr, bottom, ll, ul) + " Z"
    face = p(ul, (cx, cy), bottom, ll) + " Z"
    edges = p(ul, (cx, cy), ur) + " " + p((cx, cy), bottom)
    return hexagon, face, edges


def model():
    """Two cubes, one in front of the other: several parts, one thing."""
    back = cube(100, 100, 68)
    front = cube(156, 156, 68)
    hexagon, face, edges = front
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="#FFFFFF">'
        '<defs><mask id="cut" maskUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">'
        '<rect width="256" height="256" fill="#FFFFFF"/>'
        f'<path d="{hexagon}" fill="#000000" stroke="#000000" stroke-width="{STROKE + 2 * GAP}" '
        'stroke-linejoin="round"/></mask></defs>'
        f'<g mask="url(#cut)"><path d="{back[1]}" opacity="{DUO}"/>'
        + line(back[0])
        + line(back[2])
        + "</g>"
        + f'<path d="{face}" opacity="{DUO}"/>'
        + line(hexagon)
        + line(edges)
        + "</svg>"
    )


def brace(x, s, top, bottom, spine, point, r):
    """A curly brace at Phosphor's weight: its ends at `x`, its spine `spine` in from
    them and its point `point` out, every turn a quarter circle of radius `r`.
    `s` is 1 for an opening brace, -1 for a closing one."""
    mid = (top + bottom) / 2
    sx, px = x - s * spine, x - s * point
    out, back = (0, 1) if s > 0 else (1, 0)
    return (
        f"M{x} {top} H{sx + s * r} A{r} {r} 0 0 {out} {sx} {top + r} V{mid - r} "
        f"A{r} {r} 0 0 {back} {px} {mid} A{r} {r} 0 0 {back} {sx} {mid + r} V{bottom - r} "
        f"A{r} {r} 0 0 {out} {sx + s * r} {bottom} H{x}"
    )


def code():
    """A cube held in curly braces: a world, made of code. The Explorer's Code row,
    which holds a Rust game's package. Filled between the braces at the duotone
    tone, as Phosphor's `brackets-curly` is, and cut away around the cube, so it
    weighs what the services beside it do."""
    left, right, top, bottom = 50, 206, 28, 228
    hexagon, face, edges = cube(128, 128, 64)
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="#FFFFFF">'
        '<defs><mask id="cut" maskUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">'
        '<rect width="256" height="256" fill="#FFFFFF"/>'
        f'<path d="{hexagon}" fill="#000000" stroke="#000000" stroke-width="{STROKE + 2 * GAP}" '
        'stroke-linejoin="round"/></mask></defs>'
        f'<g mask="url(#cut)"><rect x="{left}" y="{top}" width="{right - left}" height="{bottom - top}" '
        f'opacity="{DUO}"/></g>'
        + line(brace(left, 1, top, bottom, 14, 30, 16))
        + line(brace(right, -1, top, bottom, 14, 30, 16))
        + f'<path d="{face}" opacity="{DUO}"/>'
        + line(hexagon)
        + line(edges)
        + "</svg>"
    )


def build(read):
    return {
        "model": model(),
        "code-root": code(),
        "shared": composite(read("database"), "sync"),
        "client": composite(read("monitor"), "user"),
        "server": composite(read("hard-drives"), "lock"),
        "player-template": composite(read("user"), "play"),
        "core-gui": composite(read("app-window"), "lock"),
    }
