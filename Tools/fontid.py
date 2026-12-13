#!/usr/bin/env python3
"""A small font reader and font recogniser, written from scratch.

It reads TrueType, OpenType, WOFF and WOFF2 files (no font library), takes the
name table, the metrics and the glyph widths, and builds a fingerprint.  The
fingerprint is compared with a reference set of fonts to say which family a
file belongs to.  It still works when the name table is removed, because the
widths and the metrics alone are usually enough.

    python3 Tools/fontid.py --build-db            # download the reference set
    python3 Tools/fontid.py --identify FILE...    # say what the file is
    python3 Tools/fontid.py --identify --no-names FILE
"""

from __future__ import annotations

import argparse
import json
import math
import re
import struct
import sys
import urllib.parse
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE / "out"
DB = OUT / "font-db.json"

# Families used as the reference set.  All are open fonts on Google Fonts.
REFERENCE = [
    "Outfit", "Inter", "Roboto", "Open Sans", "Lato", "Montserrat", "Poppins",
    "Nunito Sans", "Raleway", "Work Sans", "Manrope", "DM Sans", "Space Grotesk",
    "Source Sans 3", "Mulish", "Rubik", "Karla", "Fira Sans", "Barlow", "Sora",
    "Urbanist", "Plus Jakarta Sans", "Archivo", "Figtree", "Hanken Grotesk",
    "Instrument Sans", "Arimo", "Titillium Web", "Jost", "Cabin",
]

# Characters used for the fingerprint.  Lower case letters show the most.
SAMPLE = "HamburgefontsivxWkaoegjmy0123456789"

KNOWN_TAGS = [
    "cmap", "head", "hhea", "hmtx", "maxp", "name", "OS/2", "post",
    "cvt ", "fpgm", "glyf", "loca", "prep", "CFF ", "VORG", "EBDT",
    "EBLC", "gasp", "hdmx", "kern", "LTSH", "PCLT", "VDMX", "vhea",
    "vmtx", "BASE", "GDEF", "GPOS", "GSUB", "EBSC", "JSTF", "MATH",
    "CBDT", "CBLC", "COLR", "CPAL", "SVG ", "sbix", "acnt", "avar",
    "bdat", "bloc", "bsln", "cvar", "fdsc", "feat", "fmtx", "fvar",
    "gvar", "hsty", "just", "lcar", "mort", "morx", "opbd", "prop",
    "trak", "Zapf", "Silf", "Glat", "Gloc", "Feat", "Sill",
]


class FontError(Exception):
    pass


MAX_FONT_BYTES = 64 * 1024 * 1024
MAX_CMAP_CODES = 100_000


# ---------------------------------------------------------------- containers

def _sfnt_tables(data: bytes) -> dict[str, bytes]:
    if len(data) < 12:
        raise FontError("file is too short")
    count = struct.unpack(">H", data[4:6])[0]
    if count == 0 or count > 512 or 12 + count * 16 > len(data):
        raise FontError("bad table count")
    tables: dict[str, bytes] = {}
    for index in range(count):
        record = data[12 + index * 16: 28 + index * 16]
        if len(record) < 16:
            raise FontError("cut table directory")
        tag, _sum, offset, length = struct.unpack(">4sIII", record)
        if offset + length > len(data):
            raise FontError("table outside the file")
        tables[tag.decode("latin-1")] = data[offset:offset + length]
    return tables


def _woff_tables(data: bytes) -> dict[str, bytes]:
    import zlib
    if len(data) < 44:
        raise FontError("short WOFF")
    count = struct.unpack(">H", data[12:14])[0]
    if count == 0 or 44 + count * 20 > len(data):
        raise FontError("bad WOFF directory")
    tables: dict[str, bytes] = {}
    for index in range(count):
        entry = data[44 + index * 20: 64 + index * 20]
        tag, offset, comp_len, orig_len, _sum = struct.unpack(">4sIIII", entry)
        if offset > len(data) or comp_len > len(data) - offset or orig_len > 64 * 1024 * 1024:
            raise FontError("WOFF table outside the file")
        blob = data[offset:offset + comp_len]
        if comp_len < orig_len:
            try:
                blob = zlib.decompress(blob)
            except zlib.error as error:
                raise FontError("bad WOFF compression") from error
        tables[tag.decode("latin-1")] = blob
    return tables


def _base128(data: bytes, pos: int) -> tuple[int, int]:
    value = 0
    for _ in range(5):
        if pos >= len(data):
            raise FontError("cut UIntBase128")
        byte = data[pos]
        pos += 1
        value = (value << 7) | (byte & 0x7F)
        if not byte & 0x80:
            return value, pos
    raise FontError("bad UIntBase128")


def _woff2_tables(data: bytes) -> dict[str, bytes]:
    try:
        import brotli
    except ImportError as error:  # pragma: no cover - depends on the machine
        raise FontError("WOFF2 needs the 'brotli' module to unpack") from error
    if len(data) < 48:
        raise FontError("short WOFF2")
    count = struct.unpack(">H", data[12:14])[0]
    compressed_size = struct.unpack(">I", data[20:24])[0]
    if count == 0 or count > 512:
        raise FontError("bad WOFF2 table count")
    pos = 48
    entries = []
    for _ in range(count):
        if pos >= len(data):
            raise FontError("cut WOFF2 directory")
        flags = data[pos]
        pos += 1
        index = flags & 0x3F
        if index == 63:
            if pos + 4 > len(data):
                raise FontError("cut WOFF2 tag")
            tag = data[pos:pos + 4].decode("latin-1")
            pos += 4
        else:
            if index >= len(KNOWN_TAGS):
                raise FontError("bad WOFF2 tag index")
            tag = KNOWN_TAGS[index]
        version = flags >> 6
        orig_len, pos = _base128(data, pos)
        transformed = (tag in ("glyf", "loca") and version == 0) or (tag == "hmtx" and version == 1)
        trans_len = None
        if transformed:
            trans_len, pos = _base128(data, pos)
        entries.append((tag, version, orig_len, trans_len))
    if pos + compressed_size > len(data):
        raise FontError("cut WOFF2 data")
    declared = sum(
        (trans_len if trans_len is not None else orig_len)
        for _tag, _version, orig_len, trans_len in entries
    )
    if declared > MAX_FONT_BYTES:
        raise FontError("WOFF2 tables are too large")
    try:
        stream = brotli.decompress(data[pos:pos + compressed_size])
    except Exception as error:  # the brotli module raises its own error type
        raise FontError("bad WOFF2 compression") from error
    tables: dict[str, bytes] = {}
    offset = 0
    for tag, version, orig_len, trans_len in entries:
        length = trans_len if trans_len is not None else orig_len
        if offset + length > len(stream):
            raise FontError("WOFF2 table outside the stream")
        tables[tag] = stream[offset:offset + length]
        offset += length
        tables["%s@t" % tag] = str(version).encode()
    return tables


# --------------------------------------------------------------------- tables

def _name_records(blob: bytes) -> dict[int, str]:
    if len(blob) < 6:
        return {}
    _format, count, string_offset = struct.unpack(">HHH", blob[:6])
    out: dict[int, str] = {}
    for index in range(count):
        record = blob[6 + index * 12: 18 + index * 12]
        if len(record) < 12:
            break
        platform, encoding, language, name_id, length, offset = struct.unpack(">HHHHHH", record)
        raw = blob[string_offset + offset: string_offset + offset + length]
        try:
            if platform == 3 or platform == 0:
                text = raw.decode("utf-16-be", "replace")
            elif platform == 1:
                text = raw.decode("mac_roman", "replace")
            else:
                text = raw.decode("utf-8", "replace")
        except LookupError:
            continue
        if name_id not in out or language in (0x409, 0):
            out[name_id] = text
    return out


def _cmap_map(blob: bytes) -> dict[int, int]:
    if len(blob) < 4:
        return {}
    count = struct.unpack(">H", blob[2:4])[0]
    best: tuple[int, bytes] | None = None
    for index in range(count):
        platform, encoding, offset = struct.unpack(">HHI", blob[4 + index * 8: 12 + index * 8])
        rank = {(3, 10): 3, (0, 4): 3, (0, 6): 3, (3, 1): 2, (0, 3): 2}.get((platform, encoding), 0)
        if rank and (best is None or rank > best[0]):
            best = (rank, blob[offset:])
    if best is None:
        return {}
    sub = best[1]
    if len(sub) < 4:
        return {}
    fmt = struct.unpack(">H", sub[:2])[0]
    table: dict[int, int] = {}
    if fmt == 4:
        if len(sub) < 16:
            return {}
        seg_count = struct.unpack(">H", sub[6:8])[0] // 2
        if seg_count == 0 or len(sub) < 16 + seg_count * 8:
            return {}
        ends = struct.unpack(">%dH" % seg_count, sub[14:14 + seg_count * 2])
        starts_at = 16 + seg_count * 2
        starts = struct.unpack(">%dH" % seg_count, sub[starts_at:starts_at + seg_count * 2])
        deltas = struct.unpack(">%dh" % seg_count, sub[starts_at + seg_count * 2:starts_at + seg_count * 4])
        range_offset_at = starts_at + seg_count * 4
        offsets = struct.unpack(">%dH" % seg_count, sub[range_offset_at:range_offset_at + seg_count * 2])
        for segment in range(seg_count):
            end, start = ends[segment], starts[segment]
            if start > end or end == 0xFFFF:
                continue
            for code in range(start, min(end, 0xFFFF) + 1):
                if offsets[segment] == 0:
                    glyph = (code + deltas[segment]) & 0xFFFF
                else:
                    at = range_offset_at + segment * 2 + offsets[segment] + (code - start) * 2
                    if at + 2 > len(sub):
                        continue
                    glyph = struct.unpack(">H", sub[at:at + 2])[0]
                    if glyph:
                        glyph = (glyph + deltas[segment]) & 0xFFFF
                if glyph:
                    table[code] = glyph
                    if len(table) >= MAX_CMAP_CODES:
                        return table
    elif fmt == 12:
        if len(sub) < 16:
            return {}
        groups = struct.unpack(">I", sub[12:16])[0]
        pos = 16
        for _ in range(min(groups, 0x10000)):
            if pos + 12 > len(sub):
                break
            start, end, glyph = struct.unpack(">III", sub[pos:pos + 12])
            pos += 12
            if end < start or end - start > 0xFFFF:
                continue        # a real font never holds a range this wide
            for code in range(start, min(end, 0x10FFFF) + 1):
                table[code] = glyph + (code - start)
                if len(table) >= MAX_CMAP_CODES:
                    return table
    elif fmt == 6:
        if len(sub) < 10:
            return {}
        first, count_ = struct.unpack(">HH", sub[6:10])
        if len(sub) < 10 + count_ * 2:
            return {}
        glyphs = struct.unpack(">%dH" % count_, sub[10:10 + count_ * 2])
        for index, glyph in enumerate(glyphs):
            if glyph:
                table[first + index] = glyph
    elif fmt == 0:
        for code, glyph in enumerate(sub[6:262]):
            if glyph:
                table[code] = glyph
    return table


def _hmtx(blob: bytes, num_metrics: int, num_glyphs: int, tables: dict[str, bytes]) -> list[int]:
    """Glyph advance widths, from a plain or a WOFF2-transformed hmtx."""
    if num_metrics <= 0 or num_glyphs <= 0:
        return []
    advanced = b"1" == tables.get("hmtx@t", b"0")
    if advanced:
        if len(blob) < 1 + num_metrics * 2:
            return []
        flags = blob[0]
        pos = 1
        widths = list(struct.unpack(">%dH" % num_metrics, blob[pos:pos + num_metrics * 2]))
        pos += num_metrics * 2
        if not flags & 1:
            pos += num_metrics * 2          # lsb[] is present, but is not needed
        return widths + [widths[-1]] * (num_glyphs - num_metrics) if widths else []
    widths = []
    for index in range(num_glyphs):
        at = min(index, num_metrics - 1) * 4
        if at + 2 > len(blob):
            break
        widths.append(struct.unpack(">H", blob[at:at + 2])[0])
    return widths


class Font:
    """The parts of a font file that the recogniser needs."""

    def __init__(self, data: bytes) -> None:
        signature = data[:4]
        if signature == b"wOF2":
            self.tables = _woff2_tables(data)
            self.container = "woff2"
        elif signature == b"wOFF":
            self.tables = _woff_tables(data)
            self.container = "woff"
        elif signature in (b"\x00\x01\x00\x00", b"true", b"OTTO"):
            self.tables = _sfnt_tables(data)
            self.container = "sfnt"
        elif signature == b"ttcf":
            raise FontError("TrueType collections (.ttc) are not supported; give one font file")
        else:
            raise FontError("not a font file: %r" % signature)

        head = self.tables.get("head", b"")
        if len(head) < 54:
            raise FontError("no head table")
        self.units_per_em = struct.unpack(">H", head[18:20])[0] or 1000
        self.mac_style = struct.unpack(">H", head[44:46])[0]

        hhea = self.tables.get("hhea", b"")
        if len(hhea) < 36:
            raise FontError("no hhea table")
        self.ascender, self.descender, self.line_gap = struct.unpack(">hhh", hhea[4:10])
        self.num_metrics = struct.unpack(">H", hhea[34:36])[0]

        maxp = self.tables.get("maxp", b"")
        self.num_glyphs = struct.unpack(">H", maxp[4:6])[0] if len(maxp) >= 6 else 0
        self.os2_version = 0
        self.weight_class = 400
        self.width_class = 5
        self.typo_ascender = self.ascender
        self.typo_descender = self.descender
        self.typo_line_gap = self.line_gap
        self.cap_height = 0
        self.x_height = 0
        os2 = self.tables.get("OS/2", b"")
        if len(os2) >= 78:
            (self.os2_version, _avg, self.weight_class, self.width_class,
             _fs_type) = struct.unpack(">HhHHH", os2[:10])
            self.typo_ascender, self.typo_descender, self.typo_line_gap = struct.unpack(">hhh", os2[68:74])
            if self.os2_version >= 2 and len(os2) >= 90:
                self.x_height, self.cap_height = struct.unpack(">hh", os2[86:90])

        self.names = _name_records(self.tables.get("name", b""))
        self.cmap = _cmap_map(self.tables.get("cmap", b""))
        self.widths = _hmtx(self.tables.get("hmtx", b""), self.num_metrics,
                            self.num_glyphs, self.tables)

        self.variable_axes = self._read_fvar(self.tables.get("fvar", b""))
        self.family = self.names.get(16) or self.names.get(1) or "?"
        self.style = self.names.get(17) or self.names.get(2) or "?"
        self.full_name = self.names.get(4) or "?"
        self.version = self.names.get(5) or ""
        self.license = self.names.get(13) or ""

    # -- facts ---------------------------------------------------------
    def advance(self, char: str) -> float | None:
        glyph = self.cmap.get(ord(char))
        if glyph is None or glyph >= len(self.widths):
            return None
        return self.widths[glyph] / self.units_per_em

    @staticmethod
    def _read_fvar(blob: bytes) -> dict[str, tuple[float, float, float]]:
        """Axis ranges of a variable font: tag -> (min, default, max)."""
        if len(blob) < 16:
            return {}
        axes_at, axis_count, axis_size = struct.unpack(">HHH", blob[4:10])
        axes: dict[str, tuple[float, float, float]] = {}
        for index in range(axis_count):
            at = axes_at + index * axis_size
            if at + 20 > len(blob):
                break
            tag = blob[at:at + 4].decode("latin-1")
            low, default, high = (value / 65536.0 for value in struct.unpack(">iii", blob[at + 4:at + 16]))
            axes[tag] = (low, default, high)
        return axes

    def width_of(self, text: str) -> float:
        total = 0.0
        for char in text:
            total += self.advance(char) or 0.0
        return total

    def features(self) -> dict[str, float]:
        """Format-independent numbers.  All lengths are in em units."""
        upem = self.units_per_em
        data: dict[str, float] = {
            "capHeight": (self.cap_height or 0.7 * upem) / upem,
            "xHeight": (self.x_height or 0.5 * upem) / upem,
            "ascender": self.typo_ascender / upem,
            "descender": self.typo_descender / upem,
            "lineGap": self.typo_line_gap / upem,
            "weight": self.weight_class / 400.0,
            "widthClass": self.width_class / 5.0,
        }
        for char in SAMPLE:
            value = self.advance(char)
            if value is not None:
                data["w:" + char] = round(value, 5)
        return data

    def summary(self) -> dict:
        return {
            "container": self.container,
            "family": self.family,
            "style": self.style,
            "fullName": self.full_name,
            "version": self.version,
            "license": self.license,
            "unitsPerEm": self.units_per_em,
            "weightClass": self.weight_class,
            "widthClass": self.width_class,
            "glyphs": self.num_glyphs,
            "variableAxes": {tag: list(axis) for tag, axis in self.variable_axes.items()},
            "mappedCharacters": len(self.cmap),
            "capHeight": self.cap_height,
            "xHeight": self.x_height,
            "ascender": self.typo_ascender,
            "descender": self.typo_descender,
            "lineGap": self.typo_line_gap,
        }


# ---------------------------------------------------------------- recogniser

# The width of one letter says little; the width of a letter against another
# letter says a lot.  These pairs are the strongest part of the fingerprint.
PAIRS = [("W", "H"), ("o", "H"), ("a", "o"), ("g", "o"), ("m", "H"),
         ("i", "H"), ("l", "i"), ("1", "H"), ("4", "H"), ("x", "o")]


def shape_vector(features: dict[str, float]) -> dict[str, float]:
    vector = {}
    for left, right in PAIRS:
        a, b = features.get("w:" + left), features.get("w:" + right)
        if a and b:
            vector["%s/%s" % (left, right)] = a / b
    for key in ("capHeight", "xHeight", "ascender", "descender", "lineGap", "weight", "widthClass"):
        if key in features:
            vector[key] = features[key]
    return vector


def distance(a: dict[str, float], b: dict[str, float]) -> float:
    keys = set(a) & set(b)
    if not keys:
        return math.inf
    total = 0.0
    for key in keys:
        if key == "weight":
            total += ((a[key] - b[key]) * 2.0) ** 2
        elif key == "widthClass":
            total += ((a[key] - b[key]) * 3.0) ** 2
        else:
            total += ((a[key] - b[key]) * 10.0) ** 2
    return math.sqrt(total / len(keys))


def identify(font: Font, db: list[dict], limit: int = 5) -> list[dict]:
    target = shape_vector(font.features())
    scored = []
    for entry in db:
        score = distance(target, entry["vector"])
        scored.append({"family": entry["family"], "source": entry["source"], "distance": round(score, 4)})
    scored.sort(key=lambda row: row["distance"])
    return scored[:limit]


# ----------------------------------------------------------------- reference

def google_css(family: str) -> str:
    url = "https://fonts.googleapis.com/css2?family=" + family.replace(" ", "+") + ":wght@400;700"
    request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/4.0 (compatible)"})
    with urllib.request.urlopen(request, timeout=30) as response:
        return response.read().decode("utf-8", "replace")


MAX_DOWNLOAD = 64 * 1024 * 1024


def fetch(url: str) -> bytes:
    if urllib.parse.urlsplit(url).scheme != "https":
        raise ValueError("only https downloads are allowed")
    request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/4.0 (compatible)"})
    with urllib.request.urlopen(request, timeout=30) as response:
        data = response.read(MAX_DOWNLOAD + 1)
        if len(data) > MAX_DOWNLOAD:
            raise ValueError("download is larger than 64 MB")
        return data


def build_db(families: list[str]) -> list[dict]:
    cache = HERE / ".cache" / "fonts"
    cache.mkdir(parents=True, exist_ok=True)
    db = []
    for family in families:
        try:
            css = google_css(family)
        except Exception as error:  # network, 400 for a missing family
            print("skip %-22s %s" % (family, error), file=sys.stderr)
            continue
        blocks = re.findall(r"@font-face\s*\{([^}]*)\}", css)
        for block in blocks:
            style = re.search(r"font-style:\s*(\w+)", block)
            weight = re.search(r"font-weight:\s*(\d+)", block)
            ranges = re.search(r"unicode-range:\s*([^;]+)", block)
            if style and style.group(1) != "normal":
                continue
            if ranges and "U+0000-00FF" not in ranges.group(1).replace(" ", ""):
                continue
            src = re.search(r"url\((https://[^)]+)\)", block)
            if not src:
                continue
            url = src.group(1)
            blob_path = cache / (re.sub(r"\W+", "-", family + "-" + (weight.group(1) if weight else "400") + url[-8:]) + Path(url.split("?")[0]).suffix)
            if not blob_path.exists():
                try:
                    blob_path.write_bytes(fetch(url))
                except Exception as error:
                    print("skip %-22s %s" % (family, error), file=sys.stderr)
                    continue
            try:
                font = Font(blob_path.read_bytes())
            except FontError as error:
                print("skip %-22s %s" % (family, error), file=sys.stderr)
                continue
            db.append({
                "family": family,
                "source": "Google Fonts",
                "weight": int(weight.group(1)) if weight else 400,
                "vector": shape_vector(font.features()),
                "metrics": {key: font.features()[key] for key in ("capHeight", "xHeight", "ascender", "descender")},
            })
            print("read  %-22s %s" % (family, blob_path.name))
            break
    return db


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="*", type=Path)
    parser.add_argument("--build-db", action="store_true")
    parser.add_argument("--identify", action="store_true")
    parser.add_argument("--no-names", action="store_true",
                        help="hide the name table before the test")
    parser.add_argument("--report", type=Path, default=OUT / "font-report.json")
    args = parser.parse_args()

    if args.build_db:
        db = build_db(REFERENCE)
        DB.parent.mkdir(parents=True, exist_ok=True)
        DB.write_text(json.dumps(db, indent=1) + "\n", encoding="utf-8")
        print("wrote %s with %d faces" % (DB, len(db)))
        if not args.files:
            return 0

    if not args.files:
        parser.error("give at least one font file")

    db = json.loads(DB.read_text(encoding="utf-8")) if DB.exists() else []
    report = []
    for path in args.files:
        font = Font(path.read_bytes())
        if args.no_names:
            font.family = font.style = font.full_name = "?"
        matches = identify(font, db) if db else []
        row = {"file": str(path), **font.summary(), "features": font.features(), "matches": matches}
        report.append(row)
        print("\n%s  (%s)" % (path.name, font.container))
        print("  family   %s  %s" % (font.family, font.style))
        print("  upem %d  glyphs %d  weight %d  width %d" % (
            font.units_per_em, font.num_glyphs, font.weight_class, font.width_class))
        print("  cap %.3f  x %.3f  asc %.3f  desc %.3f  gap %.3f" % (
            font.features()["capHeight"], font.features()["xHeight"],
            font.features()["ascender"], font.features()["descender"],
            font.features()["lineGap"]))
        for match in matches:
            print("  match    %-22s %.3f" % (match["family"], match["distance"]))

    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print("\nwrote %s" % args.report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
