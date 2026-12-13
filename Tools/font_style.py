#!/usr/bin/env python3
"""Look the wallpaper font up on the web, then draw a NEW font in that style.

The other tool (font_replica.py) borrows the outlines of an existing font.  This
tool invents the outlines itself:

  1. It reads the font from the wallpaper with fontid.py.
  2. It looks the style up on the web.  It downloads the popular free sans
     families from Google Fonts and ranks them against the wallpaper font, so
     the report names the font and the nearest families.
  3. It draws every letter from its own stroke descriptions.  No outline comes
     from another font file.  Only the measured facts are copied: the advance
     of each character, x-height, cap height, ascender and stroke weight.
  4. It writes a normal TrueType font with a new name.

    python3 Tools/font_style.py                    # look up, then draw
    python3 Tools/font_style.py --no-lookup        # draw only, no network
    python3 Tools/font_style.py --lookup-only      # report only
"""

from __future__ import annotations

import argparse
import json
import math
import re
import struct
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from fontid import Font, FontError, distance, fetch, google_css, shape_vector  # noqa: E402
from font_replica import build_name, build_sfnt  # noqa: E402

OUT = HERE / "out"
CACHE = HERE / ".cache"

# Popular free families to compare against.  The lookup reads the live list
# from Google Fonts, so this is only a filter, not a fixed answer set.
LOOKUP_LIMIT = 60


# ------------------------------------------------------------------ lookup
def google_catalogue() -> list[dict]:
    path = CACHE / "google-fonts.json"
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(fetch("https://fonts.google.com/metadata/fonts"))
    text = path.read_text(encoding="utf-8")
    return json.loads(text[text.index("{"):])["familyMetadataList"]


def candidates(limit: int) -> list[str]:
    rows = []
    for family in google_catalogue():
        if "latin" not in family.get("subsets", []):
            continue
        if "400" not in family.get("fonts", {}):
            continue
        if family.get("category") not in ("Sans Serif", "Display"):
            continue
        rows.append((family.get("popularity", 9999), family["family"]))
    rows.sort()
    return [name for _rank, name in rows[:limit]]


def lookup(reference: Font, limit: int) -> list[dict]:
    target = shape_vector(reference.features())
    cache = CACHE / "lookup"
    cache.mkdir(parents=True, exist_ok=True)

    def measure(family: str) -> dict | None:
        slug = re.sub(r"\W+", "-", family)
        path = cache / (slug + ".ttf")
        try:
            if not path.exists():
                css = google_css(family)
                blocks = re.findall(r"@font-face\s*\{([^}]*)\}", css)
                url = None
                for block in blocks:
                    if "unicode-range" in block and "U+0000-00FF" not in block.replace(" ", ""):
                        continue
                    found = re.search(r"url\((https://[^)]+)\)", block)
                    if found:
                        url = found.group(1)
                        break
                if url is None:
                    return None
                path.write_bytes(fetch(url))
            font = Font(path.read_bytes())
        except (FontError, OSError, ValueError):
            return None
        features = font.features()
        return {
            "family": family,
            "distance": round(distance(target, shape_vector(features)), 4),
            "weight": font.weight_class,
            "xHeight": round(features["xHeight"], 4),
            "capHeight": round(features["capHeight"], 4),
        }

    families = candidates(limit)
    with ThreadPoolExecutor(max_workers=12) as pool:
        rows = [row for row in pool.map(measure, families) if row]
    rows.sort(key=lambda row: row["distance"])
    return rows


# ------------------------------------------------------------------- drawing
class Glyph:
    """A small pen.  A stroke becomes a set of quads and round joints.

    Every contour goes clockwise, so overlapping parts add up and stay filled.
    """

    def __init__(self) -> None:
        self.contours: list[list[tuple[int, int]]] = []

    def poly(self, points) -> None:
        if len(points) < 3:
            return
        contour = [(int(round(x)), int(round(y))) for x, y in points]
        cleaned = [contour[0]]
        for point in contour[1:]:
            if point != cleaned[-1]:
                cleaned.append(point)
        if len(cleaned) > 2 and cleaned[0] == cleaned[-1]:
            cleaned.pop()
        if len(cleaned) >= 3:
            self.contours.append(cleaned)

    def disc(self, cx: float, cy: float, r: float, steps: int = 16) -> None:
        if r <= 0:
            return
        self.poly([(cx + r * math.cos(-2 * math.pi * i / steps),
                    cy + r * math.sin(-2 * math.pi * i / steps))
                   for i in range(steps)])

    def stroke(self, points, width: float) -> None:
        if len(points) < 2:
            return
        r = width / 2
        for (x0, y0), (x1, y1) in zip(points, points[1:]):
            dx, dy = x1 - x0, y1 - y0
            length = math.hypot(dx, dy)
            if length < 0.5:
                continue
            nx, ny = -dy / length * r, dx / length * r
            self.poly([(x0 + nx, y0 + ny), (x1 + nx, y1 + ny),
                       (x1 - nx, y1 - ny), (x0 - nx, y0 - ny)])
        for x, y in points:
            self.disc(x, y, r, steps=12)


def arc(cx: float, cy: float, rx: float, ry: float, start: float, end: float,
        steps: int = 28) -> list[tuple[float, float]]:
    return [(cx + rx * math.cos(math.radians(start + (end - start) * i / steps)),
             cy + ry * math.sin(math.radians(start + (end - start) * i / steps)))
            for i in range(steps + 1)]


# Each letter is described on the baseline.  `x0` and `x1` are the edges of the
# drawing box, `M` holds the measured heights and the stroke width.
def draw(ch: str, adv: float, M: dict) -> Glyph:
    g = Glyph()
    w, xh, cap, asc, desc = M["w"], M["xh"], M["cap"], M["asc"], M["desc"]
    side = min(max(0.075 * adv, 22), 80)
    x0, x1 = side, adv - side
    if x1 - x0 < w * 2:
        pad = (w * 2 - (x1 - x0)) / 2 + 1
        x0, x1 = max(0, x0 - pad), adv - max(0, x0 - pad)
    if ch == " ":
        return g
    cx, mid = (x0 + x1) / 2, (x0 + x1) / 2

    def stem(x, a=0.0, b=cap):
        g.stroke([(x, a), (x, b)], w)

    def bar(y, a=None, b=None):
        g.stroke([(x0 if a is None else a, y), (x1 if b is None else b, y)], w)

    def bowl(cy, rx, ry, start=90, end=-90):
        g.stroke(arc(x0, cy, rx, ry, start, end), w)

    def ring(cy, rx, ry, steps=72):
        points = arc(cx, cy, rx, ry, 0, 360, steps)
        g.stroke(points + [points[0]], w)

    def arch(cy, rx, ry, left, right, start=180, end=0):
        g.stroke(arc(left + rx, cy, rx, ry, start, end), w)
        del right

    if ch == "A":
        g.stroke([(x0, 0), (mid, cap), (x1, 0)], w)
        y = cap * 0.30
        wide = (x1 - x0) * 0.5 * (1 - y / cap)
        bar(y, x0 + wide * 0.72, x1 - wide * 0.72)
    elif ch == "B":
        stem(x0)
        bowl(cap * 0.755, x1 - x0, cap * 0.245)
        bowl(cap * 0.255, x1 - x0, cap * 0.255)
    elif ch == "C":
        g.stroke(arc(cx, cap / 2, (x1 - x0) / 2, cap / 2, 52, 308, 40), w)
    elif ch == "D":
        stem(x0)
        bowl(cap / 2, x1 - x0, cap / 2)
    elif ch == "E":
        stem(x0)
        bar(cap)
        bar(cap / 2, x0, x1 * 0.94)
        bar(0, x0, x1)
    elif ch == "F":
        stem(x0)
        bar(cap)
        bar(cap / 2, x0, x1 * 0.88)
    elif ch == "G":
        g.stroke(arc(cx, cap / 2, (x1 - x0) / 2, cap / 2, 52, 308, 40), w)
        bar(cap / 2, mid + (x1 - x0) * 0.10, x1)
        g.stroke([(x1, cap / 2), (x1, cap * 0.16)], w)
    elif ch == "H":
        stem(x0)
        stem(x1)
        bar(cap / 2)
    elif ch == "I":
        stem(cx)
    elif ch == "J":
        r = cap * 0.24
        g.stroke([(x1, cap), (x1, r)], w)
        g.stroke(arc(x1 - r, r, r, r, 0, -180, 20), w)
    elif ch == "K":
        stem(x0)
        g.stroke([(x1, cap), (x0 + w * 0.8, cap * 0.42)], w)
        g.stroke([(x0 + w * 0.9, cap * 0.46), (x1, 0)], w)
    elif ch == "L":
        stem(x0)
        bar(0, x0, x1)
    elif ch == "M":
        g.stroke([(x0, 0), (x0, cap), (mid, cap * 0.26), (x1, cap), (x1, 0)], w)
    elif ch == "N":
        g.stroke([(x0, 0), (x0, cap), (x1, 0), (x1, cap)], w)
    elif ch == "O":
        ring(cap / 2, (x1 - x0) / 2, cap / 2)
    elif ch == "P":
        stem(x0)
        bowl(cap * 0.755, x1 - x0, cap * 0.245)
    elif ch == "Q":
        ring(cap / 2, (x1 - x0) / 2, cap / 2)
        g.stroke([(mid + (x1 - x0) * 0.18, cap * 0.28), (x1, -cap * 0.05)], w)
    elif ch == "R":
        stem(x0)
        bowl(cap * 0.755, x1 - x0, cap * 0.245)
        g.stroke([(x0 + w * 0.9, cap * 0.46), (x1, 0)], w)
    elif ch == "S":
        g.stroke(arc(cx, cap * 0.735, (x1 - x0) / 2, cap * 0.265, 18, 205, 26), w)
        g.stroke(arc(cx, cap * 0.265, (x1 - x0) / 2, cap * 0.265, 198, 385, 26), w)
    elif ch == "T":
        bar(cap)
        stem(mid, 0, cap)
    elif ch == "U":
        r = (x1 - x0) / 2
        g.stroke([(x0, cap), (x0, cap * 0.28)], w)
        g.stroke(arc(cx, cap * 0.28, r, cap * 0.28, 180, 360, 30), w)
        g.stroke([(x1, cap * 0.28), (x1, cap)], w)
    elif ch == "V":
        g.stroke([(x0, cap), (mid, 0), (x1, cap)], w)
    elif ch == "W":
        g.stroke([(x0, cap), (x0 + (x1 - x0) * 0.22, 0), (mid, cap * 0.55),
                  (x0 + (x1 - x0) * 0.78, 0), (x1, cap)], w)
    elif ch == "X":
        g.stroke([(x0, cap), (x1, 0)], w)
        g.stroke([(x0, 0), (x1, cap)], w)
    elif ch == "Y":
        g.stroke([(x0, cap), (mid, cap * 0.45), (x1, cap)], w)
        g.stroke([(mid, cap * 0.45), (mid, 0)], w)
    elif ch == "Z":
        g.stroke([(x0, cap), (x1, cap), (x0, 0), (x1, 0)], w)
    elif ch == "a":
        ring(xh / 2, (x1 - x0) / 2, xh / 2)
        stem(x1, 0, xh * 0.94)
    elif ch == "b":
        stem(x0, 0, asc)
        ring(xh / 2, (x1 - x0) / 2, xh / 2)
    elif ch == "c":
        g.stroke(arc(cx, xh / 2, (x1 - x0) / 2, xh / 2, 52, 308, 34), w)
    elif ch == "d":
        ring(xh / 2, (x1 - x0) / 2, xh / 2)
        stem(x1, 0, asc)
    elif ch == "e":
        r = (x1 - x0) / 2
        g.stroke(arc(cx, xh / 2, r, xh / 2, 12, 300, 34), w)
        bar(xh / 2, x0, x1)
    elif ch == "f":
        fx = x0 + (x1 - x0) * 0.26
        r = (x1 - fx) * 0.72
        g.stroke([(fx, 0), (fx, asc - r)], w)
        g.stroke(arc(fx, asc - r, r, r, 180, 60, 18), w)
        bar(xh, x0, x1 * 0.94)
    elif ch == "g":
        ring(xh / 2, (x1 - x0) / 2, xh / 2)
        g.stroke([(x1, xh * 0.94), (x1, -abs(desc) * 0.62)], w)
        r = (x1 - x0) / 2
        g.stroke(arc(x1 - r, -abs(desc) * 0.62, r, abs(desc) * 0.34, 0, -150, 24), w)
    elif ch == "h":
        stem(x0, 0, asc)
        r = (x1 - x0) / 2
        g.stroke(arc(cx, xh * 0.62, r, xh * 0.38, 180, 0, 22), w)
        g.stroke([(x1, xh * 0.62), (x1, 0)], w)
    elif ch == "i":
        stem(cx, 0, xh)
        g.disc(cx, xh + max(w * 1.5, xh * 0.08), w * 0.95, 20)
    elif ch == "j":
        g.stroke([(x1, xh), (x1, -abs(desc) * 0.55)], w)
        r = (x1 - x0) / 2
        g.stroke(arc(x1 - r, -abs(desc) * 0.55, r, abs(desc) * 0.3, 0, -150, 22), w)
        g.disc(x1, xh + max(w * 1.5, xh * 0.08), w * 0.95, 20)
    elif ch == "k":
        stem(x0, 0, asc)
        g.stroke([(x1, xh), (x0 + w * 0.7, xh * 0.42)], w)
        g.stroke([(x0 + w * 0.8, xh * 0.46), (x1, 0)], w)
    elif ch == "l":
        stem(x0 + (x1 - x0) * 0.35, 0, asc)
    elif ch == "m":
        third = (x1 - x0) / 3
        for x in (x0, x0 + third, x1):
            g.stroke([(x, 0), (x, xh * 0.62)], w)
        for left in (x0, x0 + third):
            g.stroke(arc(left + third / 2, xh * 0.62, third / 2, xh * 0.38, 180, 0, 18), w)
    elif ch == "n":
        r = (x1 - x0) / 2
        g.stroke([(x0, 0), (x0, xh * 0.62)], w)
        g.stroke(arc(cx, xh * 0.62, r, xh * 0.38, 180, 0, 22), w)
        g.stroke([(x1, xh * 0.62), (x1, 0)], w)
    elif ch == "o":
        ring(xh / 2, (x1 - x0) / 2, xh / 2)
    elif ch == "p":
        stem(x0, desc, xh)
        ring(xh / 2, (x1 - x0) / 2, xh / 2)
    elif ch == "q":
        ring(xh / 2, (x1 - x0) / 2, xh / 2)
        stem(x1, desc, xh)
    elif ch == "r":
        stem(x0, 0, xh * 0.94)
        g.stroke(arc(x0 + (x1 - x0) * 0.62, xh * 0.62, (x1 - x0) * 0.62, xh * 0.38,
                     180, 22, 20), w)
    elif ch == "s":
        g.stroke(arc(cx, xh * 0.735, (x1 - x0) / 2, xh * 0.265, 18, 205, 20), w)
        g.stroke(arc(cx, xh * 0.265, (x1 - x0) / 2, xh * 0.265, 198, 385, 20), w)
    elif ch == "t":
        tx = x0 + (x1 - x0) * 0.28
        r = (x1 - tx) * 0.62
        g.stroke([(tx, 0), (tx, asc - r)], w)
        g.stroke(arc(tx, asc - r, r, r, 180, 60, 16), w)
        bar(xh, x0, x1 * 0.92)
    elif ch == "u":
        r = (x1 - x0) / 2
        g.stroke([(x0, xh), (x0, xh * 0.4)], w)
        g.stroke(arc(cx, xh * 0.4, r, xh * 0.4, 180, 360, 26), w)
        g.stroke([(x1, xh * 0.4), (x1, xh)], w)
    elif ch == "v":
        g.stroke([(x0, xh), (mid, 0), (x1, xh)], w)
    elif ch == "w":
        g.stroke([(x0, xh), (x0 + (x1 - x0) * 0.22, 0), (mid, xh * 0.55),
                  (x0 + (x1 - x0) * 0.78, 0), (x1, xh)], w)
    elif ch == "x":
        g.stroke([(x0, xh), (x1, 0)], w)
        g.stroke([(x0, 0), (x1, xh)], w)
    elif ch == "y":
        g.stroke([(x0, xh), (mid, xh * 0.36), (x1, xh)], w)
        g.stroke([(mid, xh * 0.36), (x0 + (x1 - x0) * 0.22, desc)], w)
    elif ch == "z":
        g.stroke([(x0, xh), (x1, xh), (x0, 0), (x1, 0)], w)
    elif ch == "0":
        ring(cap / 2, (x1 - x0) / 2 * 0.9, cap / 2)
    elif ch == "1":
        stem(cx, 0, cap)
        g.stroke([(x0 + (x1 - x0) * 0.12, cap * 0.78), (cx, cap)], w)
    elif ch == "2":
        g.stroke(arc(cx, cap * 0.72, (x1 - x0) / 2, cap * 0.28, 165, 10, 26), w)
        g.stroke([(x1 - (x1 - x0) * 0.02, cap * 0.72), (x0, 0), (x1, 0)], w)
    elif ch == "3":
        g.stroke(arc(cx, cap * 0.745, (x1 - x0) / 2, cap * 0.255, 160, -60, 26), w)
        g.stroke(arc(cx, cap * 0.255, (x1 - x0) / 2, cap * 0.255, 60, -160, 26), w)
    elif ch == "4":
        g.stroke([(x1, cap), (x0, cap * 0.3), (x1, cap * 0.3)], w)
        stem(x1, 0, cap * 0.3)
    elif ch == "5":
        g.stroke([(x1, cap), (x0, cap)], w)
        g.stroke([(x0, cap), (x0, cap * 0.58)], w)
        g.stroke(arc(cx, cap * 0.3, (x1 - x0) / 2, cap * 0.3, 155, -75, 30), w)
    elif ch == "6":
        g.stroke(arc(cx, cap * 0.74, (x1 - x0) / 2, cap * 0.26, 60, 240, 22), w)
        ring(cap * 0.3, (x1 - x0) / 2, cap * 0.3)
    elif ch == "7":
        g.stroke([(x0, cap), (x1, cap), (x0 + (x1 - x0) * 0.28, 0)], w)
    elif ch == "8":
        ring(cap * 0.745, (x1 - x0) / 2 * 0.86, cap * 0.255)
        ring(cap * 0.255, (x1 - x0) / 2, cap * 0.255)
    elif ch == "9":
        ring(cap * 0.72, (x1 - x0) / 2, cap * 0.28)
        stem(x1, 0, cap * 0.72)
    elif ch == ".":
        g.disc(adv / 2, w * 0.9, w * 0.95, 20)
    elif ch == ",":
        g.disc(adv / 2, w * 1.1, w * 0.9, 20)
        g.stroke([(adv / 2, w * 1.1), (adv / 2 - w * 1.2, -w * 2.2)], w * 0.6)
    elif ch == ":":
        g.disc(adv / 2, w * 0.9, w * 0.95, 20)
        g.disc(adv / 2, xh * 0.62, w * 0.95, 20)
    elif ch == ";":
        g.disc(adv / 2, w * 1.1, w * 0.9, 20)
        g.stroke([(adv / 2, w * 1.1), (adv / 2 - w * 1.2, -w * 2.2)], w * 0.6)
        g.disc(adv / 2, xh * 0.62, w * 0.95, 20)
    elif ch == "!":
        g.stroke([(cx, xh), (cx, xh * 0.28)], w)
        g.disc(cx, w * 0.9, w * 0.95, 20)
    elif ch == "?":
        g.stroke(arc(cx, cap * 0.72, (x1 - x0) / 2 * 0.9, cap * 0.28, 160, -20, 24), w)
        g.stroke([(cx + (x1 - x0) * 0.22, cap * 0.62), (cx, cap * 0.3)], w)
        g.disc(cx, w * 0.9, w * 0.95, 20)
    elif ch in ("'", '"'):
        g.stroke([(x0 + (x1 - x0) * 0.35, cap), (x0 + (x1 - x0) * 0.22, cap * 0.72)], w)
        if ch == '"':
            g.stroke([(x0 + (x1 - x0) * 0.68, cap), (x0 + (x1 - x0) * 0.55, cap * 0.72)], w)
    elif ch in ("-", "\u2013", "\u2014", "_"):
        y = 0 if ch == "_" else xh * 0.42
        g.stroke([(x0, y), (x1, y)], w)
    elif ch == "/":
        g.stroke([(x0, -abs(desc) * 0.2), (x1, asc)], w)
    elif ch == "\\":
        g.stroke([(x0, asc), (x1, -abs(desc) * 0.2)], w)
    elif ch in ("(", ")"):
        r = (x1 - x0) * 0.9
        if ch == "(":
            g.stroke(arc(x1, asc * 0.38, r, asc * 0.58, 118, 242, 24), w)
        else:
            g.stroke(arc(x0, asc * 0.38, r, asc * 0.58, -62, 62, 24), w)
    elif ch in ("[", "]"):
        top, bot = asc * 0.78, -abs(desc) * 0.34
        if ch == "[":
            g.stroke([(x1 * 0.84, bot), (x0, bot), (x0, top), (x1 * 0.84, top)], w)
        else:
            g.stroke([(x1 - (x1 - x0) * 0.84, bot), (x1, bot), (x1, top),
                      (x1 - (x1 - x0) * 0.84, top)], w)
    elif ch in ("{", "}"):
        top, bot, half = asc * 0.78, -abs(desc) * 0.34, asc * 0.10
        mid_y = (top + bot) / 2
        arm = (x1 - x0) * 0.36
        if ch == "{":
            near, other = x0, x1
        else:
            near, other = x1, x0
        g.stroke([(other, top), (near + arm, top), (near + arm, mid_y + half),
                  (near, mid_y), (near + arm, mid_y - half), (near + arm, bot),
                  (other, bot)], w)
    elif ch == "=":
        bar(xh * 0.30)
        bar(xh * 0.58)
    elif ch == "+":
        bar(xh * 0.44)
        g.stroke([(cx, xh * 0.44 - (x1 - x0) * 0.34), (cx, xh * 0.44 + (x1 - x0) * 0.34)], w)
    elif ch == "<":
        g.stroke([(x1, xh * 0.72), (x0, xh * 0.44), (x1, xh * 0.16)], w)
    elif ch == ">":
        g.stroke([(x0, xh * 0.72), (x1, xh * 0.44), (x0, xh * 0.16)], w)
    elif ch == "*":
        for angle in (90, 210, 330):
            dx = (x1 - x0) * 0.4 * math.cos(math.radians(angle))
            dy = (x1 - x0) * 0.4 * math.sin(math.radians(angle))
            g.stroke([(cx - dx, cap * 0.82 - dy), (cx + dx, cap * 0.82 + dy)], w * 0.8)
    elif ch == "%":
        r = (x1 - x0) * 0.2
        g.stroke(arc(x0 + r, cap * 0.78, r, r, 0, 360, 24) + [(x0 + r * 1.6, cap * 0.78)], w)
        g.stroke(arc(x1 - r, cap * 0.22, r, r, 0, 360, 24) + [(x1 - r * 1.6, cap * 0.22)], w)
        g.stroke([(x1, cap), (x0, 0)], w)
    elif ch == "#":
        for x in (x0 + (x1 - x0) * 0.34, x0 + (x1 - x0) * 0.66):
            g.stroke([(x, -abs(desc) * 0.1), (x, cap * 0.92)], w * 0.85)
        for y in (cap * 0.34, cap * 0.66):
            g.stroke([(x0, y), (x1, y)], w * 0.85)
    elif ch == "&":
        box = x1 - x0
        g.stroke([(x0 + box * 0.95, cap * 0.12), (x0 + box * 0.22, cap * 0.52),
                  (x0 + box * 0.56, cap * 0.66), (x0 + box * 0.60, cap * 0.86),
                  (x0 + box * 0.32, cap), (x0 + box * 0.12, cap * 0.80),
                  (x0 + box * 0.30, cap * 0.50), (x0 + box * 0.78, cap * 0.24),
                  (x0 + box * 0.72, 0), (x0 + box * 0.26, 0), (x0, cap * 0.22)], w)
    elif ch == "@":
        box = x1 - x0
        g.stroke(arc(cx, xh * 0.52, box / 2, xh * 0.62, -25, 335, 44), w * 0.7)
        g.stroke(arc(cx - box * 0.08, xh * 0.5, box * 0.26, xh * 0.26, 40, 380, 24), w * 0.7)
        g.stroke([(cx + box * 0.16, xh * 0.72), (cx + box * 0.16, xh * 0.36)], w * 0.7)
    elif ch in ("\u2018", "\u2019"):
        g.stroke([(cx, cap * 0.94), (cx - w * 0.8, cap * 0.74)], w)
    elif ch == "\u2026":
        for at in (x0, cx, x1):
            g.disc(at, w * 0.9, w * 0.85, 16)
    elif ch == "\u00b7":
        g.disc(cx, xh * 0.5, w * 0.95, 20)
    else:
        g.disc(cx, xh * 0.5, (x1 - x0) * 0.2, 12)
    return g


CHARACTERS = ("ABCDEFGHIJKLMNOPQRSTUVWXYZ"
              "abcdefghijklmnopqrstuvwxyz"
              "0123456789"
              " .,:;!?'\"-_\u2013\u2014/\\()[]{}&=+<>*%#@\u2018\u2019\u2026\u00b7")


# -------------------------------------------------------------------- tables
def glyph_bytes(contours: list[list[tuple[int, int]]]) -> bytes:
    if not contours:
        return b""
    points: list[tuple[int, int]] = []
    ends: list[int] = []
    for contour in contours:
        points.extend(contour)
        ends.append(len(points) - 1)
    xs = [x for x, _ in points]
    ys = [y for _, y in points]
    head = struct.pack(">hhhhh", len(contours), min(xs), min(ys), max(xs), max(ys))
    body = struct.pack(">%dH" % len(ends), *ends) + struct.pack(">H", 0)
    body += bytes([0x01]) * len(points)
    px = py = 0
    for x, _y in points:                      # all x deltas first
        body += struct.pack(">h", x - px)
        px = x
    for _x, y in points:                      # then all y deltas
        body += struct.pack(">h", y - py)
        py = y
    if len(body) % 2:
        body += b"\0"
    return head + body


def cmap_table(mapping: dict[int, int]) -> bytes:
    codes = sorted(code for code in mapping if code < 0xFFFF)
    segments = [(code, code, (mapping[code] - code) & 0xFFFF) for code in codes]
    segments.append((0xFFFF, 0xFFFF, 1))
    count = len(segments)
    power = max(1, 1 << (count.bit_length() - 1))
    search_range = 2 * power
    entry_selector = power.bit_length() - 1
    range_shift = count * 2 - search_range
    body = b"".join(struct.pack(">H", segment[1]) for segment in segments)
    body += b"\0\0"
    body += b"".join(struct.pack(">H", segment[0]) for segment in segments)
    body += b"".join(struct.pack(">H", segment[2]) for segment in segments)
    body += b"\0\0" * count
    length = 16 + 8 * count
    sub = struct.pack(">HHHHHHH", 4, length, 0, count * 2, search_range,
                      entry_selector, range_shift) + body
    return struct.pack(">HHHHI", 0, 1, 3, 1, 12) + sub


def build_font(source: Font, family: str, version: str) -> tuple[bytes, dict]:
    upem = 1000
    xh = round(source.x_height / source.units_per_em * upem) or 460
    cap = round(source.cap_height / source.units_per_em * upem) or 700
    asc = round(source.typo_ascender / source.units_per_em * upem) or 1000
    desc = round(source.typo_descender / source.units_per_em * upem) or -260
    # Some fonts report a line-box ascender that is much taller than their
    # letters.  Draw the tall letters to a sane height and report the same
    # height in the metrics, so that the file agrees with itself.
    asc = max(cap, min(asc, round(cap * 1.25)))
    w = round(upem * (0.030 + 0.00012 * source.weight_class))
    M = {"w": w, "xh": xh, "cap": cap, "asc": asc, "desc": desc}

    glyphs: list[list[list[tuple[int, int]]]] = [[]]          # .notdef
    advances: list[int] = [round(upem * 0.5)]
    names: list[str] = [".notdef"]
    mapping: dict[int, int] = {}

    for ch in CHARACTERS:
        advance = source.advance(ch)
        adv = round((advance if advance else 0.5) * upem)
        glyph = draw(ch, adv, M)
        if not glyph.contours:
            adv = round(upem * (0.26 if ch == " " else 0.4))
        advances.append(adv)
        glyphs.append(glyph.contours)
        names.append("uni%04X" % ord(ch))
        mapping[ord(ch)] = len(glyphs) - 1

    glyf = b""
    loca = [0]
    max_points = max_contours = 0
    for contours in glyphs:
        data = glyph_bytes(contours)
        glyf += data
        if len(glyf) % 4:
            glyf += b"\0" * (4 - len(glyf) % 4)
        loca.append(len(glyf))
        max_points = max(max_points, sum(len(c) for c in contours))
        max_contours = max(max_contours, len(contours))
    loca_table = struct.pack(">%dI" % len(loca), *loca)

    bearings = []
    for contours in glyphs:
        xs = [x for c in contours for x, _ in c] or [0]
        bearings.append(min(xs))
    hmtx = b"".join(struct.pack(">Hh", advance, bearing)
                    for advance, bearing in zip(advances, bearings))

    xs = [x for c in glyphs for contour in c for x, _ in contour] or [0]
    ys = [y for c in glyphs for contour in c for _, y in contour] or [0]

    hhea = struct.pack(">IhhhHhhhhhhhhhhhH", 0x00010000, asc, desc, 0,
                       max(advances), min(bearings), 0, max(xs), 1, 0, 0,
                       0, 0, 0, 0, 0, len(glyphs))
    maxp = struct.pack(">IHHHHHHHHHHHHHH", 0x00010000, len(glyphs), max_points,
                       max_contours, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0)
    now = int(time.time()) + 2082844800
    head = struct.pack(">IIIIHHqqhhhhHHhhh", 0x00010000, 0x00010000, 0, 0x5F0F3CF5,
                       0x000B, upem, now, now, min(xs), min(ys), max(xs), max(ys),
                       0, 8, 2, 1, 0)
    post = struct.pack(">IIhhIIIII", 0x00030000, 0, 0, 0, 0, 0, 0, 0, 0)
    os2 = (struct.pack(">HhHHH", 4, round(sum(advances) / len(advances)), 400, 5, 0)
           + struct.pack(">hhhhhhhhhh", round(upem * 0.65), round(upem * 0.6), 0,
                         round(upem * 0.075), round(upem * 0.65), round(upem * 0.6),
                         0, round(upem * 0.35), round(w * 1.2), round(xh * 0.55))
           + struct.pack(">h", 0) + b"\0" * 10
           + struct.pack(">IIII", 1, 0, 0, 0) + b"LIVM"
           + struct.pack(">HHH", 0x40, min(mapping), max(mapping))
           + struct.pack(">hhh", asc, desc, 0)
           + struct.pack(">HH", max(asc, cap), abs(desc))
           + struct.pack(">II", 1, 0)
           + struct.pack(">hhHHH", xh, cap, 0, 32, 2))
    tables = {
        "cmap": cmap_table(mapping),
        "glyf": glyf,
        "head": head,
        "hhea": hhea,
        "hmtx": hmtx,
        "loca": loca_table,
        "maxp": maxp,
        "name": build_name({
            0: "New outlines, drawn by Tools/font_style.py",
            1: family,
            2: "Regular",
            3: family + " " + version,
            4: family + " Regular",
            5: version,
            6: re.sub(r"\W+", "", family) + "-Regular",
            13: "The letter shapes in this file are new. They were drawn from "
                "stroke descriptions in Tools/font_style.py. No outline comes "
                "from another font. Only the advance widths and the vertical "
                "metrics follow the measured wallpaper font.",
            14: "https://opensource.org/license/mit",
        }),
        "OS/2": os2,
        "post": post,
    }
    info = {"family": family, "version": version, "unitsPerEm": upem,
            "glyphs": len(glyphs), "characters": len(mapping),
            "xHeight": xh, "capHeight": cap, "ascender": asc, "descender": desc,
            "strokeWidth": w, "advanceFrom": source.family}
    return build_sfnt(tables), info


# ---------------------------------------------------------------------- main
def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=OUT / "fonts" / "outfit-latin.woff2")
    parser.add_argument("--out", type=Path, default=OUT / "original")
    parser.add_argument("--family", default="LiveMac Original")
    parser.add_argument("--lookup", dest="lookup", action="store_true", default=True)
    parser.add_argument("--no-lookup", dest="lookup", action="store_false")
    parser.add_argument("--lookup-only", action="store_true")
    parser.add_argument("--limit", type=int, default=LOOKUP_LIMIT)
    args = parser.parse_args()

    source = Font(args.source.read_bytes())
    print("wallpaper font  %s  (%s)" % (source.family, source.full_name))

    matches = []
    if args.lookup:
        try:
            matches = lookup(source, args.limit)
        except Exception as error:  # offline is not an error here
            print("lookup skipped: %s" % error, file=sys.stderr)
        print("\nweb lookup (%d free families measured):" % len(matches))
        for row in matches[:8]:
            print("  %-24s %.3f" % (row["family"], row["distance"]))
        print()

    if args.lookup_only:
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / "lookup.json").write_text(
            json.dumps({"source": source.summary(), "matches": matches}, indent=2) + "\n",
            encoding="utf-8")
        return 0

    version = "Version 1.0 " + datetime.now(timezone.utc).strftime("%Y-%m-%d")
    data, info = build_font(source, args.family, version)
    info["source"] = source.summary()
    info["matches"] = matches[:12]

    args.out.mkdir(parents=True, exist_ok=True)
    path = args.out / "LiveMacOriginal-Regular.ttf"
    path.write_bytes(data)

    check = Font(data)
    missing = [ch for ch in CHARACTERS if ch != " " and ord(ch) not in check.cmap]
    worst = 0.0
    for ch in "Hamburgefontsiv":
        want, got = source.advance(ch), check.advance(ch)
        if want and got:
            worst = max(worst, abs(want - got))
    info["readBack"] = {"family": check.family, "glyphs": check.num_glyphs,
                        "missing": missing, "worstAdvanceDeltaEm": round(worst, 5)}
    (args.out / "original.json").write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")
    (args.out / "original.css").write_text(
        "@font-face {\n  font-family: \"LiveMac Original\";\n"
        "  src: url(\"LiveMacOriginal-Regular.ttf\") format(\"truetype\");\n"
        "  font-weight: 400;\n  font-style: normal;\n  font-display: swap;\n}\n",
        encoding="utf-8")

    print("font     %s" % path)
    print("family   %s  (%d characters, %d glyphs)" % (info["family"], info["characters"], info["glyphs"]))
    print("metrics  x %.0f  cap %.0f  asc %d  desc %d  stroke %.0f" % (
        info["xHeight"], info["capHeight"], info["ascender"], info["descender"],
        info["strokeWidth"]))
    print("readback %s, missing %d, worst width delta %.5f em" % (
        check.family, len(missing), worst))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
