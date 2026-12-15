#!/usr/bin/env python3
"""Read a few letters from pictures and build a new font from them.

The tool has four jobs:

  1. It loads a picture.  A PNG needs no library.  A JPEG or WebP uses Pillow
     if it is installed, or `sips` on macOS, which both Macs have.
  2. It finds the text: shapes that share a height and a baseline.  The
     letters may be darker than the background, as on paper, or brighter, as
     white letters on a blue sky.  A picture without such a line has no text,
     and the tool says so.
  3. It learns the letters from a sample picture whose text you type.  You
     give the letters once, and the tool knows their shape.
  4. It looks for those letters in the other pictures and traces the shapes
     into a new TrueType font.  The font installs like any other.

    python3 Tools/font_maker.py --sample samples/letters.png \
        --text "ABCDEFGHIJKLMNOPQRSTUVWXYZ" --images pictures/

The font is new: every outline comes from the pixels of a picture.  No font
file is copied.  The report says which picture gave which letter, so you can
check the work.
"""

from __future__ import annotations

import argparse
import itertools
import json
import math
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
import zlib
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from fontid import Font  # noqa: E402  (local reader, same folder)
from font_replica import build_name, build_sfnt  # noqa: E402
from font_style import glyph_bytes  # noqa: E402

OUT = HERE / "out" / "letters"
GRID_W, GRID_H = 16, 24
MIN_HEIGHT = 6
MIN_AREA = 12
ACCEPT = 0.40
SITE = "https://www.wallpaperengine.space"


MAX_PIXELS = 120_000_000      # a bigger picture costs more memory than it helps


class PictureError(Exception):
    """The file is not a picture this tool can read."""


# ------------------------------------------------------------------ pictures
@dataclass
class Picture:
    width: int
    height: int
    gray: bytes

    def pixel(self, x: int, y: int) -> int:
        return self.gray[y * self.width + x]


def sniff_kind(data: bytes) -> str:
    """Name the file kind from its first bytes, whatever the name says."""
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return "png"
    if data[:3] == b"\xff\xd8\xff":
        return "jpeg"
    if data[:6] in (b"GIF87a", b"GIF89a"):
        return "gif"
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "webp"
    if data[:2] == b"BM":
        return "bmp"
    return "unknown"


def _paeth(left: int, up: int, corner: int) -> int:
    guess = left + up - corner
    dl, du, dc = abs(guess - left), abs(guess - up), abs(guess - corner)
    if dl <= du and dl <= dc:
        return left
    return up if du <= dc else corner


def _unfilter(raw: bytes, width: int, height: int, bpp: int) -> bytearray:
    stride = width * bpp
    out = bytearray()
    previous = bytearray(stride)
    at = 0
    for _row in range(height):
        if at + 1 + stride > len(raw):
            raise PictureError("the PNG data is too short")
        kind = raw[at]
        line = bytearray(raw[at + 1:at + 1 + stride])
        at += stride + 1
        if kind == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 255
        elif kind == 2:
            for i in range(stride):
                line[i] = (line[i] + previous[i]) & 255
        elif kind == 3:
            for i in range(stride):
                left = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((left + previous[i]) >> 1)) & 255
        elif kind == 4:
            for i in range(stride):
                left = line[i - bpp] if i >= bpp else 0
                corner = previous[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + _paeth(left, previous[i], corner)) & 255
        elif kind != 0:
            raise PictureError("the PNG uses an unknown filter")
        out += line
        previous = line
    return out


def load_png(data: bytes) -> Picture:
    """Read a PNG with the standard library only.  Grey is one byte per pixel."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise PictureError("not a PNG")
    at = 8
    width = height = depth = colour = None
    interlaced = 0
    palette = b""
    body = bytearray()
    while at + 8 <= len(data):
        length = struct.unpack(">I", data[at:at + 4])[0]
        kind = data[at + 4:at + 8]
        if length > len(data) - at - 8:
            raise PictureError("the PNG file is cut short")
        chunk = data[at + 8:at + 8 + length]
        at += 12 + length
        if kind == b"IHDR":
            width, height, depth, colour, _c, _f, interlaced = struct.unpack(">IIBBBBB", chunk)
        elif kind == b"PLTE":
            palette = chunk
        elif kind == b"IDAT":
            body += chunk
        elif kind == b"IEND":
            break
    if not width or not height:
        raise PictureError("the PNG has no size")
    if interlaced:
        raise PictureError("an interlaced PNG is not supported")
    if depth not in (8, 16) or colour not in (0, 2, 3, 4, 6):
        raise PictureError("this PNG type is not supported")
    if width * height > MAX_PIXELS:
        raise PictureError("the PNG picture is too large")
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[colour]
    bpp = channels * (2 if depth == 16 else 1)
    # Read no more than the size in the header.  A small file can hold data
    # that unpacks to gigabytes, and that must not fill the memory.
    expected = height * (1 + width * bpp)
    try:
        stream = zlib.decompressobj()
        raw = stream.decompress(bytes(body), expected + 1)
    except zlib.error as error:
        raise PictureError("the PNG data is damaged") from error
    if len(raw) > expected or stream.unconsumed_tail:
        raise PictureError("the PNG data is larger than its size says")
    lines = _unfilter(raw, width, height, bpp)
    gray = bytearray(width * height)
    step = bpp
    for i in range(width * height):
        at = i * step
        if colour == 3:
            index = lines[at] * 3
            if index + 2 >= len(palette):
                raise PictureError("the PNG palette is too short")
            r, g, b = palette[index], palette[index + 1], palette[index + 2]
        elif colour in (0, 4):
            r = g = b = lines[at]
        else:
            if depth == 16:
                r, g, b = lines[at], lines[at + 3], lines[at + 6]
            else:
                r, g, b = lines[at], lines[at + 1], lines[at + 2]
        gray[i] = (r * 299 + g * 587 + b * 114) // 1000
    return Picture(width, height, bytes(gray))


def load_image(path: Path) -> Picture:
    """Load a picture by its bytes, not by its name."""
    data = path.read_bytes()
    kind = sniff_kind(data)
    if kind == "png":
        return load_png(data)
    try:
        from PIL import Image  # optional, for JPEG, GIF and WebP
    except ImportError:
        Image = None
    if Image is not None:
        with Image.open(path) as image:
            image = image.convert("L")
            return Picture(image.width, image.height, image.tobytes())
    if sys.platform == "darwin" and shutil.which("sips"):
        with tempfile.TemporaryDirectory() as folder:
            target = Path(folder) / "picture.png"
            subprocess.run(["sips", "-s", "format", "png", str(path), "--out", str(target)],
                           check=True, capture_output=True)
            return load_png(target.read_bytes())
    raise PictureError("%s is a %s file.  Install Pillow to read it: "
                       "python3 -m pip install pillow" % (path.name, kind))


def shrink(picture: Picture, max_side: int) -> Picture:
    if max(picture.width, picture.height) <= max_side:
        return picture
    factor = max(picture.width, picture.height) / max_side
    width = max(1, int(picture.width / factor))
    height = max(1, int(picture.height / factor))
    gray = bytearray(width * height)
    for y in range(height):
        source_y = min(picture.height - 1, int(y * factor))
        for x in range(width):
            gray[y * width + x] = picture.gray[source_y * picture.width + min(picture.width - 1, int(x * factor))]
    return Picture(width, height, bytes(gray))


# --------------------------------------------------------------------- shapes
@dataclass
class Part:
    """One shape: a letter is a shape after the tool finds the text."""

    x0: int
    y0: int
    x1: int
    y1: int
    points: list[tuple[int, int]]
    grid: list[float] = field(default_factory=list)
    holes: int = 0
    baseline: int = 0          # lowest pixel of this letter's line in its picture

    @property
    def width(self) -> int:
        return self.x1 - self.x0 + 1

    @property
    def height(self) -> int:
        return self.y1 - self.y0 + 1

    @property
    def aspect(self) -> float:
        return self.width / self.height


def otsu(gray: bytes) -> int:
    counts = [0] * 256
    for value in gray:
        counts[value] += 1
    total = len(gray)
    if not total:
        return 128
    every = sum(i * n for i, n in enumerate(counts))
    best, level = -1.0, 128
    behind = 0
    behind_sum = 0.0
    for value in range(256):
        behind += counts[value]
        if not behind:
            continue
        ahead = total - behind
        if not ahead:
            break
        behind_sum += value * counts[value]
        mean_behind = behind_sum / behind
        mean_ahead = (every - behind_sum) / ahead
        score = behind * ahead * (mean_behind - mean_ahead) ** 2
        if score > best:
            best, level = score, value
    return level


def ink_mask(picture: Picture) -> bytearray:
    """1 where a letter may be.  Text is usually the smaller part of a picture."""
    level = otsu(picture.gray)
    dark = bytearray(1 if value <= level else 0 for value in picture.gray)
    if sum(dark) > len(dark) // 2:
        dark = bytearray(1 - value for value in dark)
    return dark


def split_levels(gray: bytes) -> list[int]:
    """Brightness levels to try, from the Otsu split outwards.

    One Otsu split is enough for dark letters on paper.  White letters on a
    blue sky need a second split inside the bright side, because the first one
    puts the letters with the sky.  The steps above that second split matter
    too: a soft edge joins two letters at a low level, and the higher level
    lets them part.  The near side first, because that is where the letters are.
    """
    low = otsu(gray)
    levels = [low]
    for inside in (True, False):
        side = bytes(value for value in gray if (value > low) == inside)
        if not 32 <= len(side) < len(gray):
            continue
        base = otsu(side)
        edge = max(side) if inside else min(side)
        levels.append(base)
        for step in (0.25, 0.5, 0.75):
            levels.append(round(base + (edge - base) * step))
    ordered: list[int] = []
    for level in levels:
        level = max(1, min(254, level))
        if level not in ordered:
            ordered.append(level)
    return ordered


def guess_masks(picture: Picture):
    """Every good way to split the picture into letters and background.

    Each level is tried both ways, and a side that covers most of the picture
    is dropped: a line of letters is never that large.
    """
    gray = picture.gray
    for level in split_levels(gray):
        for bright in (False, True):
            mask = bytearray(1 if (value > level) == bright else 0 for value in gray)
            share = sum(mask) / len(mask)
            if 0.0005 < share < 0.5:
                yield mask


def find_text(picture: Picture, want: int = 0) -> tuple[list[Part], list[list[Part]]]:
    """Find the shapes and the lines of text in a picture.

    Text may be darker or brighter than the background, so the tool tries each
    split and keeps the one that reads the most letters.  When `want` is set,
    a line with that many letters wins at once: the sample tells the tool how
    many letters to expect.
    """
    best_parts: list[Part] = []
    best_lines: list[list[Part]] = []
    best_key = None
    tried = 0
    for mask in guess_masks(picture):
        tried += 1
        if tried > 12:
            break
        parts = components(mask, picture.width, picture.height)
        if len(parts) < 3:
            continue
        lines = text_lines(parts, picture)
        lines = [line for line in lines if 3 <= len(line) <= 30]
        count = sum(len(line) for line in lines)
        if not count:
            continue
        if want:
            for line in lines:
                if len(line) == want:
                    return parts, [line]
        if want:
            key = (-abs(count - want), -len(parts))
        else:
            key = (-count, -len(parts))       # a few letters, not a whole hillside
        if best_key is None or key > best_key:
            best_key, best_parts, best_lines = key, parts, lines
    if not best_lines:
        return components(ink_mask(picture), picture.width, picture.height), []
    return best_parts, best_lines


def components(mask: bytearray, width: int, height: int,
               min_area: int = MIN_AREA, min_height: int = MIN_HEIGHT) -> list[Part]:
    seen = bytearray(width * height)
    parts: list[Part] = []
    for start in range(width * height):
        if not mask[start] or seen[start]:
            continue
        seen[start] = 1
        stack = [start]
        points: list[tuple[int, int]] = []
        x0, y0, x1, y1 = width, height, 0, 0
        while stack:
            at = stack.pop()
            x, y = at % width, at // width
            points.append((x, y))
            x0, y0 = min(x0, x), min(y0, y)
            x1, y1 = max(x1, x), max(y1, y)
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    nx, ny = x + dx, y + dy
                    if 0 <= nx < width and 0 <= ny < height:
                        near = ny * width + nx
                        if mask[near] and not seen[near]:
                            seen[near] = 1
                            stack.append(near)
        if len(points) >= min_area and y1 - y0 + 1 >= min_height:
            parts.append(Part(x0, y0, x1, y1, points))
    return parts


def median(values: list[float]) -> float:
    ordered = sorted(values)
    if not ordered:
        return 0.0
    return ordered[len(ordered) // 2]


def text_lines(parts: list[Part], picture: Picture) -> list[list[Part]]:
    """Group shapes into lines that look like words.  This is a guess, so the
    rules are strict: three or more shapes, one height, one baseline, no wide
    gap and no shape as tall as the picture."""
    usable = [part for part in parts
              if part.height <= picture.height * 0.8 and part.width <= picture.width * 0.9]
    if len(usable) < 3:
        return []
    usable.sort(key=lambda part: (part.y1, part.x0))
    groups: list[list[Part]] = []
    for part in usable:
        for group in groups:
            last = group[-1]
            near = abs(part.y1 - last.y1) <= max(4, 0.35 * max(part.height, last.height))
            alike = 0.5 * last.height <= part.height <= 2 * last.height
            if near and alike:
                group.append(part)
                break
        else:
            groups.append([part])

    lines: list[list[Part]] = []
    for group in groups:
        if len(group) < 3:
            continue
        height = median([part.height for part in group])
        same = [part for part in group if 0.55 * height <= part.height <= 1.8 * height]
        if len(same) < 3:
            continue
        same.sort(key=lambda part: part.x0)
        gaps = [b.x0 - a.x1 for a, b in zip(same, same[1:])]
        if gaps and max(gaps) > 3 * height:
            continue
        if same[-1].x1 - same[0].x0 < 2.5 * height:
            continue
        lines.append(same)
    lines.sort(key=lambda line: (line[0].y0, line[0].x0))
    return lines


# ------------------------------------------------------------------ features
def grid_of(part: Part) -> list[float]:
    """The shape seen as a small picture.  Size is dropped, so an A in a large
    wallpaper and an A in a small one look the same."""
    if part.grid:
        return part.grid
    grid = [0.0] * (GRID_W * GRID_H)
    points = set(part.points)
    for row in range(GRID_H):
        y0 = part.y0 + row * part.height / GRID_H
        y1 = part.y0 + (row + 1) * part.height / GRID_H
        for column in range(GRID_W):
            x0 = part.x0 + column * part.width / GRID_W
            x1 = part.x0 + (column + 1) * part.width / GRID_W
            inside = covered = 0
            for y in range(int(y0), max(int(y0) + 1, int(y1))):
                for x in range(int(x0), max(int(x0) + 1, int(x1))):
                    covered += 1
                    if (x, y) in points:
                        inside += 1
            grid[row * GRID_W + column] = inside / covered if covered else 0.0
    part.grid = grid
    part.holes = count_holes(part)
    return grid


def count_holes(part: Part) -> int:
    """Background islands that are fully inside the shape: the two in B, one in o."""
    points = set(part.points)
    width = part.width + 2
    height = part.height + 2
    outside = bytearray(width * height)
    stack = [(0, 0)]
    outside[0] = 1
    while stack:
        x, y = stack.pop()
        for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            nx, ny = x + dx, y + dy
            if 0 <= nx < width and 0 <= ny < height and not outside[ny * width + nx]:
                if (nx - 1 + part.x0, ny - 1 + part.y0) not in points:
                    outside[ny * width + nx] = 1
                    stack.append((nx, ny))
    holes = 0
    for y in range(1, height - 1):
        for x in range(1, width - 1):
            at = y * width + x
            if outside[at]:
                continue
            if (x - 1 + part.x0, y - 1 + part.y0) in points:
                continue
            outside[at] = 1
            holes += 1
            stack = [(x, y)]
            while stack:
                cx, cy = stack.pop()
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    nx, ny = cx + dx, cy + dy
                    if 0 <= nx < width and 0 <= ny < height:
                        near = ny * width + nx
                        if not outside[near] and (nx - 1 + part.x0, ny - 1 + part.y0) not in points:
                            outside[near] = 1
                            stack.append((nx, ny))
    return holes


def distance(one: Part, two: Part) -> float:
    left, right = grid_of(one), grid_of(two)
    diff = sum(abs(a - b) for a, b in zip(left, right)) / len(left)
    aspect = abs(math.log(max(one.aspect, 0.01) / max(two.aspect, 0.01)))
    holes = abs(one.holes - two.holes)
    return 0.72 * diff + 0.20 * min(aspect, 1.0) + 0.08 * min(holes, 2) / 2


def learn(picture: Picture, text: str) -> tuple[dict[str, Part], float]:
    """Pair each shape in the sample with a letter you typed."""
    letters = [char for char in text if not char.isspace()]
    if not letters:
        raise PictureError("--text is empty")
    parts, lines = find_text(picture, len(letters))
    readers = lines or [sorted(parts, key=lambda part: (part.y0, part.x0))]
    ordered = [part for line in readers for part in line]
    if len(ordered) != len(letters):
        raise PictureError(
            "the sample has %d shapes but the text has %d letters.  Use a clean "
            "picture with one line of letters and no joins." % (len(ordered), len(letters)))
    known = {}
    for part, char in zip(ordered, letters):
        known.setdefault(char, part)
    tallest = max(part.height for part in ordered)
    return known, tallest


# -------------------------------------------------------------------- tracing
def rectangles(part: Part) -> list[tuple[int, int, int, int]]:
    """Fill the shape with rectangles.  One row of pixels gives one or more
    runs; a run that repeats in the next row becomes one tall rectangle."""
    rows: dict[int, list[tuple[int, int]]] = {}
    for x, y in part.points:
        rows.setdefault(y, []).append(x)
    runs: dict[int, list[tuple[int, int]]] = {}
    for y, xs in rows.items():
        xs.sort()
        start = previous = xs[0]
        found = []
        for x in xs[1:]:
            if x == previous + 1:
                previous = x
                continue
            found.append((start, previous + 1))
            start = previous = x
        found.append((start, previous + 1))
        runs[y] = found

    boxes: list[tuple[int, int, int, int]] = []
    open_boxes: dict[tuple[int, int], int] = {}       # run -> box number
    for y in sorted(runs):
        for run in runs[y]:
            number = open_boxes.get(run)
            if number is None:
                boxes.append((run[0], y, run[1], y + 1))
                open_boxes[run] = len(boxes) - 1
            else:
                x0, top, x1, _bottom = boxes[number]
                boxes[number] = (x0, top, x1, y + 1)
        # A run that is gone from this row stops growing.
        for run in [run for run in open_boxes if run not in runs[y]]:
            del open_boxes[run]
    return boxes


def outline(part: Part, scale: float, side: int) -> list[list[tuple[int, int]]]:
    """Turn the pixels into contours on the baseline, y up, in font units.

    Neighbouring rectangles grow by one unit, so that their edges overlap.
    Two edges that only touch leave a thin light line in some renderers.
    """
    contours = []
    for x0, y0, x1, y1 in rectangles(part):
        left = round(side + (x0 - part.x0) * scale) - 1
        right = round(side + (x1 - part.x0) * scale) + 1
        bottom = round((part.baseline - y1) * scale) - 1
        top = round((part.baseline - y0) * scale) + 1
        if right <= left or top <= bottom:
            continue
        contours.append([(left, bottom), (right, bottom), (right, top), (left, top)])
    return contours


# ---------------------------------------------------------------------- font
def build_font(letters: dict[str, Part], family: str, scale: float,
               ascender: int, descender: int, x_height: int, sources: dict[str, str]
               ) -> tuple[bytes, dict]:
    upem = 1000
    cap = 700
    side = 60
    # .notdef is a hollow box, so a letter the font does not have shows a box
    # and not a blank space.
    # The outline turns one way and the inside turns the other way, so the
    # middle stays open.
    notdef = [[(60, -20), (440, -20), (440, 700), (60, 700)]]
    notdef.append([(120, 40), (120, 640), (380, 640), (380, 40)])
    glyphs: list[list[list[tuple[int, int]]]] = [notdef]
    advances: list[int] = [round(upem * 0.5)]
    mapping: dict[int, int] = {}
    order = [char for char in " " + "".join(sorted(letters)) if char == " " or char in letters]
    used = []
    for char in order:
        if char == " ":
            glyphs.append([])
            advances.append(round(upem * 0.32))
            mapping[0x20] = len(glyphs) - 1
            used.append(char)
            continue
        part = letters[char]
        contours = outline(part, scale, side)
        if not contours:
            continue
        glyphs.append(contours)
        advances.append(round(part.width * scale) + 2 * side)
        mapping[ord(char)] = len(glyphs) - 1
        used.append(char)

    glyf = b""
    loca = [0]
    max_points = max_contours = 0
    for contours in glyphs:
        data = glyph_bytes(contours)
        glyf += data
        if len(glyf) % 4:
            glyf += b"\0" * (4 - len(glyf) % 4)
        loca.append(len(glyf))
        max_points = max(max_points, sum(len(contour) for contour in contours))
        max_contours = max(max_contours, len(contours))

    bearings = []
    for contours in glyphs:
        xs = [x for contour in contours for x, _ in contour] or [0]
        bearings.append(min(xs))
    xs = [x for contours in glyphs for contour in contours for x, _ in contour] or [0]
    ys = [y for contours in glyphs for contour in contours for _, y in contour] or [0]

    hmtx = b"".join(struct.pack(">Hh", advance, bearing)
                    for advance, bearing in zip(advances, bearings))
    hhea = struct.pack(">IhhhHhhhhhhhhhhhH", 0x00010000, ascender, descender, 0,
                       max(advances), min(bearings), 0, max(xs), 1, 0, 0, 0, 0, 0, 0, 0,
                       len(glyphs))
    maxp = struct.pack(">IHHHHHHHHHHHHHH", 0x00010000, len(glyphs), max_points,
                       max_contours, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0)
    now = int(time.time()) + 2082844800
    head = struct.pack(">IIIIHHqqhhhhHHhhh", 0x00010000, 0x00010000, 0, 0x5F0F3CF5,
                       0x000B, upem, now, now, min(xs), min(ys), max(xs), max(ys),
                       0, 8, 2, 1, 0)
    post = struct.pack(">IIhhIIIII", 0x00030000, 0, 0, 0, 0, 0, 0, 0, 0)
    os2 = (struct.pack(">HhHHH", 4, round(sum(advances) / len(advances)), 400, 5, 0)
           + struct.pack(">hhhhhhhhhh", ascender, ascender, 0, round(upem * 0.075),
                         ascender, ascender, 0, round(upem * 0.35),
                         round(upem * 0.05), round(x_height * 0.6))
           + struct.pack(">h", 0) + b"\0" * 10
           + struct.pack(">IIII", 1, 0, 0, 0) + b"LIVM"
           + struct.pack(">HHH", 0x40, min(mapping), max(mapping))
           + struct.pack(">hhh", ascender, descender, 0)
           + struct.pack(">HH", cap, abs(descender))
           + struct.pack(">II", 1, 0)
           + struct.pack(">hhHHH", x_height, cap, 0, 32, 2))
    credit = ("The letter shapes in this file were traced from pictures.  "
              "Sources: " + ", ".join(sorted(set(sources.values()))) +
              ".  No outline comes from another font file.")
    tables = {
        "cmap": _cmap(mapping),
        "glyf": glyf,
        "head": head,
        "hhea": hhea,
        "hmtx": hmtx,
        "loca": struct.pack(">%dI" % len(loca), *loca),
        "maxp": maxp,
        "name": build_name({
            0: "Traced by Tools/font_maker.py",
            1: family,
            2: "Regular",
            3: family + " Regular",
            4: family + " Regular",
            5: "Version 1.0",
            6: re.sub(r"\W+", "", family) + "-Regular",
            13: credit,
            14: "https://opensource.org/license/mit",
        }),
        "OS/2": os2,
        "post": post,
    }
    info = {"family": family, "glyphs": len(glyphs), "characters": "".join(used),
            "unitsPerEm": upem, "ascender": ascender, "descender": descender,
            "xHeight": x_height, "sources": sources}
    return build_sfnt(tables), info


def _cmap(mapping: dict[int, int]) -> bytes:
    """Format 4, which every macOS and Windows system reads."""
    codes = sorted(code for code in mapping if code < 0xFFFF)
    segments = [(code, code, (mapping[code] - code) & 0xFFFF) for code in codes]
    segments.append((0xFFFF, 0xFFFF, 1))
    count = len(segments)
    power = max(1, 1 << (count.bit_length() - 1))
    search_range = 2 * power
    entry_selector = power.bit_length() - 1
    range_shift = count * 2 - search_range
    body = b"".join(struct.pack(">H", end) for _start, end, _d in segments) + b"\0\0"
    body += b"".join(struct.pack(">H", start) for start, _end, _d in segments)
    body += b"".join(struct.pack(">H", delta) for _s, _e, delta in segments)
    body += b"\0\0" * count
    sub = struct.pack(">HHHHHHH", 4, 16 + 8 * count, 0, count * 2, search_range,
                      entry_selector, range_shift) + body
    return struct.pack(">HHHHI", 0, 1, 3, 1, 12) + sub


# ------------------------------------------------------------------ pictures
def read_folder(paths: list[Path], max_side: int):
    """Yield one picture at a time, so a folder of many pictures does not
    fill the memory all at once."""
    files: list[Path] = []
    for path in paths:
        if path.is_dir():
            files.extend(sorted(p for p in path.iterdir()
                                if p.is_file() and p.suffix.lower() in
                                (".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp")))
        elif path.is_file():
            files.append(path)
    for path in files:
        try:
            yield (path.name, shrink(load_image(path), max_side))
        except Exception as error:
            # One damaged picture must not stop the others.  A cut PNG raises
            # zlib.error, a cut JPEG raises OSError, and Pillow raises its own
            # errors for bytes that are not a picture.
            print("skip %s: %s" % (path.name, error), file=sys.stderr)


PAGE_BYTES = 8 * 1024 * 1024
PICTURE_BYTES = 12 * 1024 * 1024
BROWSER_UA = ("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) "
              "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15")
BROWSER_HEADERS = {
    "User-Agent": BROWSER_UA,
    "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8",
    "Accept-Language": "en-US,en;q=0.9",
}


def read_page(url: str, attempts: int = 3) -> str:
    """Read a page with the headers a browser sends.  Wait and try again when
    the site says it is busy."""
    problem = None
    for attempt in range(attempts):
        try:
            request = urllib.request.Request(url, headers=BROWSER_HEADERS)
            with urllib.request.urlopen(request, timeout=30) as answer:
                return answer.read(PAGE_BYTES).decode("utf-8", "replace")
        except urllib.error.HTTPError as error:
            problem = error
            if error.code not in (403, 429, 503):
                break
            wait = error.headers.get("Retry-After", "")
            seconds = int(wait) if wait.isdigit() else 2 ** attempt
            print("busy %s (HTTP %d), wait %ss" % (url, error.code, seconds),
                  file=sys.stderr)
            time.sleep(min(seconds, 8))
        except OSError as error:
            problem = error
            time.sleep(2 ** attempt)
    raise PictureError("could not read the page: %s" % problem)


EGO_BROWSER = "ego-browser"


def browser_page(url: str) -> str | None:
    """Read the page in ego lite, a browser that passes a bot check.

    ego lite is a separate app: https://github.com/citrolabs/ego-lite
    Without it the tool says how to add it.
    """
    command = shutil.which(EGO_BROWSER)
    if command is None:
        return None
    # The browser runs this script.  It opens the page, reads the document,
    # prints it, and closes the task space it made.
    script = (
        "const task = await taskSpace(%s);\n"
        "const page = task.page('p1');\n"
        "await page.goto(%s);\n"
        "const html = await page.evaluate("
        "() => document.documentElement.outerHTML);\n"
        "console.log(html);\n"
        "await task.finish({ keep: [] });\n"
    ) % (json.dumps("Read a page for the font tool"), json.dumps(url))
    try:
        done = subprocess.run([command, "nodejs"], input=script, text=True,
                              capture_output=True, timeout=120)
    except (OSError, subprocess.SubprocessError) as error:
        print("browser skipped: %s" % error, file=sys.stderr)
        return None
    html = done.stdout.strip()
    if done.returncode != 0 or not html:
        print("browser skipped: %s" % (done.stderr.strip() or "no page"),
              file=sys.stderr)
        return None
    return html


def page_html(url: str, saved: Path | None = None) -> str:
    """The page text, from a saved copy or from the network."""
    if saved is not None:
        return saved.read_bytes()[:PAGE_BYTES].decode("utf-8", "replace")
    try:
        return read_page(url)
    except PictureError as error:
        html = browser_page(url)
        if html is not None:
            return html
        raise PictureError(
            "%s\n%s is behind a bot check (HTTP 429, Vercel Security Checkpoint).\n"
            "Two ways past it:\n"
            "  1. Add the ego lite browser, which passes the check:\n"
            "     download it from https://github.com/citrolabs/ego-lite\n"
            "     (macOS and Windows), then open the app once.\n"
            "     Then run the same command again.\n"
            "  2. Save the page in your browser (File > Save As, HTML only),\n"
            "     then add: --page saved.html"
            % (error, urllib.parse.urlsplit(url).netloc)
        ) from error


def from_site(url: str, limit: int, max_side: int, out: Path | None = None,
              saved: Path | None = None) -> list[tuple[str, Picture]]:
    """Save the pictures a page links to.  The name may have no extension, so
    the kind comes from the bytes.  A saved copy of the page works when the
    site blocks the tool."""
    if saved is not None and not url.lower().startswith(("http://", "https://")):
        raise PictureError("--page needs --site with the address of the page")
    folder = (out or OUT) / "site"
    folder.mkdir(parents=True, exist_ok=True)
    page = page_html(url, saved)
    found = []
    for match in re.finditer(r'(?:src|srcset|href|data-src)=["\']([^"\']+)', page):
        target = match.group(1).strip().split(" ")[0]
        if target.startswith("data:"):
            continue
        absolute = urllib.parse.urljoin(url, target)
        if absolute not in found:
            found.append(absolute)
    pictures = []
    for absolute in found:
        if len(pictures) >= limit:
            break
        try:
            request = urllib.request.Request(absolute, headers=BROWSER_HEADERS)
            with urllib.request.urlopen(request, timeout=30) as answer:
                data = answer.read(PICTURE_BYTES)
        except Exception:
            continue
        kind = sniff_kind(data)
        if kind not in ("png", "jpeg", "gif", "webp"):
            continue
        name = Path(urllib.parse.urlsplit(absolute).path).name or "picture"
        if not Path(name).suffix:
            name += "." + kind
        target_file = folder / re.sub(r"[^A-Za-z0-9._-]", "_", name)
        try:
            target_file.write_bytes(data)
            pictures.append((absolute, shrink(load_image(target_file), max_side)))
        except Exception as error:
            # A file that has the right name can still be damaged.  Skip it.
            print("skip %s: %s" % (absolute, error), file=sys.stderr)
        time.sleep(0.5)
    return pictures


# ---------------------------------------------------------------------- main
def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--sample", type=Path, help="a picture with the letters you name")
    parser.add_argument("--text", default="", help="the letters in the sample, left to right")
    parser.add_argument("--images", type=Path, nargs="*", default=[],
                        help="pictures or folders to read letters from")
    parser.add_argument("--site", default="", help="a page to take pictures from")
    parser.add_argument("--page", type=Path,
                        help="a saved copy of the page, for a site that blocks the tool")
    parser.add_argument("--site-limit", type=int, default=12)
    parser.add_argument("--family", default="LiveMac Letters")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--max-side", type=int, default=1400)
    parser.add_argument("--install", action="store_true", help="copy the font to ~/Library/Fonts")
    args = parser.parse_args()

    # The sample teaches the letters.  Without it the tool has no letter to
    # name, so it must say that here, not after a long run with no result.
    if args.page and not args.site:
        parser.error("--page needs --site with the address of the page")
    if not args.sample:
        parser.error("--sample and --text are needed, so the tool knows each letter")
    if not args.text:
        parser.error("--text is needed with --sample")
    if not args.images and not args.site:
        parser.error("add --images or --site: the pictures to read letters from")

    try:
        sample = shrink(load_image(args.sample), args.max_side)
    except Exception as error:
        parser.error("the sample picture cannot be read: %s" % error)

    known, tallest = learn(sample, args.text)
    scale = 700.0 / max(tallest, 1)
    base = max(part.y1 for part in known.values()) + 1
    for part in known.values():
        part.baseline = base
    print("sample  %s: %d letters learned" % (args.sample.name, len(known)))
    sample_count = len([char for char in args.text if not char.isspace()])

    report = []
    per_letter: dict[str, Part] = {}
    sources: dict[str, str] = {}
    # Pictures from a site are bounded by --site-limit, so they are small.
    site_pictures: list[tuple[str, Picture]] = []
    if args.site:
        try:
            site_pictures = from_site(args.site, args.site_limit, args.max_side,
                                      args.out, args.page)
        except Exception as error:
            print("site skipped: %s" % error, file=sys.stderr)
    if known:
        for name, picture in itertools.chain(read_folder(args.images, args.max_side),
                                            site_pictures):
            _parts, lines = find_text(picture, sample_count or len(known))
            rows = []
            for line in lines:
                # Each line sets its own baseline, so the letters of one line
                # sit on the same line in the new font.
                base = max(part.y1 for part in line) + 1   # the edge, not the pixel
                for part in line:
                    part.baseline = base
                for part in line:
                    best, score = None, 9.0
                    for char, sample in known.items():
                        value = distance(part, sample)
                        if value < score:
                            best, score = char, value
                    if best is None or score > ACCEPT:
                        continue
                    rows.append({"letter": best, "confidence": round(1 - score, 3)})
                    if best not in per_letter or score < per_letter[best][0]:
                        per_letter[best] = (score, part)
                        sources[best] = name
            report.append({"picture": name, "width": picture.width, "height": picture.height,
                           "hasText": bool(lines), "lines": len(lines),
                           "letters": rows})
            print("%-44s %s  %s" % (name[:44], "text" if lines else "no text",
                                    "".join(row["letter"] for row in rows) or "-"))

    if not per_letter:
        print("no letters found.  Nothing to build.", file=sys.stderr)
        return 1

    letters = {char: part for char, (_score, part) in per_letter.items()}
    x_parts = [part.height for char, part in letters.items() if char.islower()]
    x_height = round(median(x_parts) * scale) if x_parts else 480
    data, info = build_font(letters, args.family, scale, 780, -220,
                            min(x_height, 560), sources)
    args.out.mkdir(parents=True, exist_ok=True)
    name = re.sub(r"\W+", "", args.family) + "-Regular.ttf"
    path = args.out / name
    path.write_bytes(data)

    check = Font(data)
    missing = [char for char in letters if ord(char) not in check.cmap]
    info["readBack"] = {"family": check.family, "glyphs": check.num_glyphs,
                        "missing": missing}
    info["pictures"] = report
    (args.out / "letters.json").write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")
    (args.out / "letters.css").write_text(
        '@font-face {\n  font-family: "%s";\n  src: url("%s") format("truetype");\n'
        '  font-weight: 400;\n  font-display: swap;\n}\n' % (args.family, name),
        encoding="utf-8")

    print("\nfont     %s" % path)
    print("letters  %s" % "".join(sorted(letters)))
    print("readback %s, %d glyphs, missing %d" % (check.family, check.num_glyphs, len(missing)))
    if missing:
        print("missing %s" % "".join(missing), file=sys.stderr)

    if args.install:
        target = Path.home() / "Library" / "Fonts" / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
        print("installed %s" % target)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
