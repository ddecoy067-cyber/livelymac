#!/usr/bin/env python3
"""Build a replica of the site font: same metrics, open outlines.

The site sets all its text in Outfit.  The fonts were taken out of the copy, so
this tool makes a stand-in:

  * it reads the real font with Tools/fontid.py (custom reader, no library),
  * it takes the outlines of Arimo (Apache 2.0, a free font) as the body,
  * it copies every advance width and every vertical metric from the real font,
  * it renames the result, so no reserved name is used.

Line breaks and block heights then match the real font exactly, which is what
matters for a layout.  The letter shapes stay Arimo's; they are not copied.

    python3 Tools/font_replica.py
"""

from __future__ import annotations

import argparse
import json
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fontid import Font, fetch, google_css  # noqa: E402  (local tool, same folder)

HERE = Path(__file__).resolve().parent
OUT = HERE / "out"
NAME = "Lively Metric Replica"


def checksum(data: bytes) -> int:
    data = data + b"\0" * ((4 - len(data) % 4) % 4)
    return sum(struct.unpack(">%dI" % (len(data) // 4), data)) & 0xFFFFFFFF


def build_name(entries: dict[int, str]) -> bytes:
    records, strings = [], b""
    for name_id in sorted(entries):
        raw = entries[name_id].encode("utf-16-be")
        records.append(struct.pack(">HHHHHH", 3, 1, 0x409, name_id, len(raw), len(strings)))
        strings += raw
    header = struct.pack(">HHH", 0, len(records), 6 + 12 * len(records))
    return header + b"".join(records) + strings


def build_sfnt(tables: dict[str, bytes], version: bytes = b"\x00\x01\x00\x00") -> bytes:
    tags = sorted(tables)
    count = len(tags)
    entry_selector = max(count, 2).bit_length() - 1
    search_range = (1 << entry_selector) * 16
    header = struct.pack(">IHHHH", 0x00010000, count, search_range,
                         entry_selector, count * 16 - search_range)
    offset = 12 + 16 * count
    records, body = b"", b""
    offsets: dict[str, int] = {}
    for tag in tags:
        data = tables[tag]
        records += struct.pack(">4sIII", tag.encode("latin-1"), checksum(data), offset, len(data))
        offsets[tag] = offset
        padding = b"\0" * ((4 - len(data) % 4) % 4)
        body += data + padding
        offset += len(data) + len(padding)
    font = bytearray(header + records + body)
    adjust = (0xB1B0AFBA - checksum(bytes(font))) & 0xFFFFFFFF
    head_at = offsets["head"]
    font[head_at + 8:head_at + 12] = struct.pack(">I", adjust)
    del version
    return bytes(font)


def base_font(cache: Path) -> bytes:
    found = sorted(cache.glob("Arimo-*.ttf"))
    if found:
        return found[0].read_bytes()
    css = google_css("Arimo")
    import re
    url = re.search(r"url\((https://[^)]+)\)", css)
    if not url:
        raise SystemExit("cannot download the base font Arimo")
    data = fetch(url.group(1))
    (cache / "Arimo-base.ttf").write_bytes(data)
    return data


def hmtx_pairs(blob: bytes, metrics: int, glyphs: int) -> list[tuple[int, int]]:
    pairs = []
    for index in range(glyphs):
        at = min(index, metrics - 1) * 4
        if at + 4 > len(blob):
            break
        pairs.append(struct.unpack(">Hh", blob[at:at + 4]))
    return pairs


def make_replica(source_path: Path, base_path: Path | None, out: Path) -> dict:
    source = Font(source_path.read_bytes())
    base_bytes = base_path.read_bytes() if base_path else base_font(HERE / ".cache" / "fonts")
    base = Font(base_bytes)

    upem = base.units_per_em
    factor = upem / source.units_per_em
    target = {}
    for char in map(chr, source.cmap):
        width = source.advance(char)
        if width:
            target[char] = round(width * upem)

    tables = {tag: base.tables[tag] for tag in
              ("head", "hhea", "maxp", "OS/2", "post", "cmap", "glyf", "loca", "name", "hmtx")
              if tag in base.tables}
    for tag in base.tables:
        if tag not in tables and "@" not in tag:
            tables[tag] = base.tables[tag]

    pairs = hmtx_pairs(tables["hmtx"], base.num_metrics, base.num_glyphs)
    reverse = {}
    for code, glyph in sorted(base.cmap.items()):
        reverse.setdefault(glyph, chr(code))

    advances, bearings, copied, kept = [], [], 0, 0
    for glyph in range(base.num_glyphs):
        old_advance, old_bearing = pairs[glyph] if glyph < len(pairs) else (0, 0)
        char = reverse.get(glyph)
        if char is not None and char in target:
            advances.append(target[char])
            copied += 1
        else:
            advances.append(old_advance)
            kept += 1
        bearings.append(old_bearing)

    hmtx = b"".join(struct.pack(">Hh", advance, bearing) for advance, bearing in zip(advances, bearings))
    tables["hmtx"] = hmtx

    hhea = bytearray(tables["hhea"])
    struct.pack_into(">hhh", hhea, 4, round(source.typo_ascender * factor),
                     round(source.typo_descender * factor), round(source.typo_line_gap * factor))
    struct.pack_into(">H", hhea, 34, base.num_glyphs)
    tables["hhea"] = bytes(hhea)

    if "OS/2" in tables and len(tables["OS/2"]) >= 90:
        os2 = bytearray(tables["OS/2"])
        struct.pack_into(">H", os2, 4, 400)                     # weight class
        struct.pack_into(">hhh", os2, 68, round(source.typo_ascender * factor),
                         round(source.typo_descender * factor), round(source.typo_line_gap * factor))
        struct.pack_into(">hh", os2, 86, round(source.x_height * factor),
                         round(source.cap_height * factor))
        tables["OS/2"] = bytes(os2)

    tables["name"] = build_name({
        0: "Lively Metric Replica",
        1: NAME,
        2: "Regular",
        3: "LiveMac tools: metric replica of Outfit",
        4: NAME + " Regular",
        5: "Version 1.0",
        6: "LivelyMetricReplica-Regular",
        13: "Outlines: Arimo, Copyright 2015 Google Inc., Apache License 2.0. "
            "Advance widths and vertical metrics: Outfit, Copyright 2021 Smartsheet Inc., "
            "SIL Open Font License 1.1. This file is a modified build; it uses no reserved name.",
        14: "https://www.apache.org/licenses/LICENSE-2.0",
    })
    head = bytearray(tables["head"])
    struct.pack_into(">I", head, 8, 0)                          # checkSumAdjustment
    struct.pack_into(">H", head, 44, 0)                         # macStyle
    tables["head"] = bytes(head)

    out.mkdir(parents=True, exist_ok=True)
    result = build_sfnt(tables)
    target_path = out / "LivelyMetricReplica-Regular.ttf"
    target_path.write_bytes(result)

    # Read the result back with the same reader, to prove the widths landed.
    check = Font(result)
    rows, worst = [], 0
    for char in "Hamburgefontsiv xohWa0123456789":
        want = source.advance(char)
        got = check.advance(char)
        if want is None or got is None:
            continue
        delta = abs(want - got)
        worst = max(worst, delta)
        rows.append({"char": char, "source": round(want, 5), "replica": round(got, 5),
                     "deltaEm": round(delta, 6)})

    return {
        "source": str(source_path),
        "sourceFamily": source.family,
        "base": "Arimo (Apache License 2.0)",
        "replica": str(target_path),
        "unitsPerEm": upem,
        "glyphs": base.num_glyphs,
        "widthsCopied": copied,
        "widthsKept": kept,
        "worstDeltaEm": round(worst, 6),
        "advances": rows,
        "metrics": {
            "source": {"ascender": source.typo_ascender, "descender": source.typo_descender,
                       "lineGap": source.typo_line_gap, "capHeight": source.cap_height,
                       "xHeight": source.x_height, "unitsPerEm": source.units_per_em},
            "replica": {"ascender": check.typo_ascender, "descender": check.typo_descender,
                        "lineGap": check.typo_line_gap, "capHeight": check.cap_height,
                        "xHeight": check.x_height, "unitsPerEm": check.units_per_em},
        },
    }


def write_css(out: Path) -> Path:
    css = """/* Replica of the site type.  No file from the site is used here. */
@font-face {
  font-family: "Lively Replica";
  src: url("LivelyMetricReplica-Regular.ttf") format("truetype");
  font-weight: 100 900;
  font-display: swap;
}

:root {
  --font-replica: "Lively Replica", ui-sans-serif, system-ui, -apple-system,
    "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
}
"""
    path = out / "replica.css"
    path.write_text(css, encoding="utf-8")
    return path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=OUT / "fonts" / "outfit-latin.woff2")
    parser.add_argument("--base", type=Path, default=None)
    parser.add_argument("--out", type=Path, default=OUT / "replica")
    args = parser.parse_args()

    info = make_replica(args.source, args.base, args.out)
    write_css(args.out)
    (args.out / "replication.json").write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")
    print("replica  %s" % info["replica"])
    print("widths   %d copied, %d kept, worst delta %.6f em" % (
        info["widthsCopied"], info["widthsKept"], info["worstDeltaEm"]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
