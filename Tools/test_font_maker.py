"""Tests for Tools/font_maker.py: pictures in, a font out."""

import http.server
import os
import struct
import sys
import tempfile
import threading
import unittest
import zlib
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "Tools"))

import font_maker  # noqa: E402
from fontid import Font  # noqa: E402

SHAPES = {
    "A": ["01110", "10001", "10001", "11111", "10001", "10001", "10001"],
    "B": ["11110", "10001", "10001", "11110", "10001", "10001", "11110"],
    "C": ["01111", "10000", "10000", "10000", "10000", "10000", "01111"],
}


def png(gray: bytes, width: int, height: int) -> bytes:
    """A grey PNG, filter 0 on every line.  No library."""
    raw = b"".join(b"\0" + gray[y * width:(y + 1) * width] for y in range(height))
    def chunk(kind: bytes, body: bytes) -> bytes:
        return (struct.pack(">I", len(body)) + kind + body
                + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF))
    head = struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head)
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


def line_of(text: str, scale: int = 6, gap: int = 10) -> font_maker.Picture:
    """Draw blocky letters, left to right, on a white picture."""
    width = 0
    for char in text:
        width += len(SHAPES[char][0]) * scale + gap
    height = 7 * scale + 20
    gray = bytearray([255]) * (width * height)
    left = gap
    for char in text:
        rows = SHAPES[char]
        for row, bits in enumerate(rows):
            for column, bit in enumerate(bits):
                if bit != "1":
                    continue
                for dy in range(scale):
                    for dx in range(scale):
                        x = left + column * scale + dx
                        y = 10 + row * scale + dy
                        gray[y * width + x] = 0
        left += len(rows[0]) * scale + gap
    return font_maker.Picture(width, height, bytes(gray))


class KindTest(unittest.TestCase):
    def test_kind_comes_from_the_bytes(self):
        self.assertEqual(font_maker.sniff_kind(b"\x89PNG\r\n\x1a\n" + b"\0" * 8), "png")
        self.assertEqual(font_maker.sniff_kind(b"\xff\xd8\xff\xe0" + b"\0" * 8), "jpeg")
        self.assertEqual(font_maker.sniff_kind(b"GIF89a" + b"\0" * 8), "gif")
        self.assertEqual(font_maker.sniff_kind(b"RIFF\0\0\0\0WEBPVP8 "), "webp")
        self.assertEqual(font_maker.sniff_kind(b"BM" + b"\0" * 8), "bmp")
        self.assertEqual(font_maker.sniff_kind(b"hello"), "unknown")


class PictureTest(unittest.TestCase):
    def test_png_without_a_library(self):
        body = bytes(range(4)) * 16
        picture = font_maker.load_png(png(body, 8, 8))
        self.assertEqual((picture.width, picture.height), (8, 8))
        self.assertEqual(picture.gray, body)

    def test_no_text_in_a_plain_block(self):
        gray = bytearray([255]) * (60 * 60)
        for y in range(20, 40):
            for x in range(20, 40):
                gray[y * 60 + x] = 0
        picture = font_maker.Picture(60, 60, bytes(gray))
        parts = font_maker.components(font_maker.ink_mask(picture), 60, 60)
        self.assertEqual(len(parts), 1)
        self.assertEqual(font_maker.text_lines(parts, picture), [])

    def test_finds_a_line_of_letters(self):
        picture = line_of("ABC")
        parts = font_maker.components(font_maker.ink_mask(picture),
                                      picture.width, picture.height)
        self.assertEqual(len(parts), 3)
        lines = font_maker.text_lines(parts, picture)
        self.assertEqual(len(lines), 1)
        self.assertEqual([part.x0 for part in lines[0]],
                         sorted(part.x0 for part in parts))


class ShapeTest(unittest.TestCase):
    def test_rectangles_merge_vertically(self):
        block = font_maker.Part(0, 0, 3, 2, [(x, y) for y in range(3) for x in range(4)])
        self.assertEqual(font_maker.rectangles(block), [(0, 0, 4, 3)])

    def test_rectangles_keep_a_hole_open(self):
        points = [(x, y) for y in range(3) for x in range(3) if (x, y) != (1, 1)]
        part = font_maker.Part(0, 0, 2, 2, points)
        self.assertEqual(len(font_maker.rectangles(part)), 4)

    def test_outline_sits_on_its_own_baseline(self):
        block = font_maker.Part(0, 90, 5, 107, [(x, y) for y in range(90, 108) for x in range(6)])
        block.baseline = 108            # the edge below the last row of pixels
        contours = font_maker.outline(block, 20.0, 60)
        self.assertEqual(len(contours), 1)
        corners = contours[0]
        self.assertEqual(min(y for _x, y in corners), -1)      # one unit of overlap
        self.assertEqual(max(y for _x, y in corners), 361)     # 18 rows of 20 units

    def test_learn_pairs_letters_with_shapes(self):
        known, tallest = font_maker.learn(line_of("AB"), "AB")
        self.assertEqual(sorted(known), ["A", "B"])
        self.assertGreater(tallest, 30)

    def test_learn_refuses_the_wrong_count(self):
        with self.assertRaises(font_maker.PictureError):
            font_maker.learn(line_of("AB"), "ABC")

    def test_same_shape_has_no_distance(self):
        known, _ = font_maker.learn(line_of("AB"), "AB")
        self.assertLess(font_maker.distance(known["A"], known["A"]), 0.01)
        self.assertGreater(font_maker.distance(known["A"], known["B"]), 0.05)


class FontTest(unittest.TestCase):
    def test_font_holds_the_letters_it_found(self):
        sample = line_of("ABC")
        known, tallest = font_maker.learn(sample, "ABC")
        base = max(part.y1 for part in known.values()) + 1
        for part in known.values():
            part.baseline = base
        data, info = font_maker.build_font(known, "Test Traced", 700.0 / tallest,
                                           780, -220, 470,
                                           {char: "sample.png" for char in known})
        self.assertTrue(data.startswith(b"\x00\x01\x00\x00"))
        font = Font(data)
        self.assertEqual(font.family, "Test Traced")
        for char in "ABC":
            self.assertIn(ord(char), font.cmap)
        self.assertIn(0x20, font.cmap)
        self.assertEqual(info["characters"], " ABC")

    def test_missing_letters_get_an_empty_box(self):
        known, tallest = font_maker.learn(line_of("A"), "A")
        known["A"].baseline = max(part.y1 for part in known.values()) + 1
        data, info = font_maker.build_font(known, "Box Test", 700.0 / tallest,
                                           780, -220, 470, {"A": "a.png"})
        self.assertEqual(info["glyphs"], 3)          # .notdef, space, A
        self.assertEqual(Font(data).advance("X"), None)

    def test_font_names_its_sources(self):
        known, tallest = font_maker.learn(line_of("A"), "A")
        data, _info = font_maker.build_font(known, "One Letter", 700.0 / tallest,
                                            780, -220, 470, {"A": "wallpaper.jpg"})
        names = Font(data).tables["name"].decode("utf-16-be", "replace")
        self.assertIn("wallpaper.jpg", names)


class PipelineTest(unittest.TestCase):
    def test_letters_travel_from_one_picture_to_another(self):
        sample = line_of("ABC")
        known, tallest = font_maker.learn(sample, "ABC")
        other = line_of("ABC")
        parts = font_maker.components(font_maker.ink_mask(other),
                                      other.width, other.height)
        lines = font_maker.text_lines(parts, other)
        self.assertEqual(len(lines), 1)
        found = []
        for part in lines[0]:
            best = min(known, key=lambda char: font_maker.distance(part, known[char]))
            self.assertLess(font_maker.distance(part, known[best]), font_maker.ACCEPT)
            found.append(best)
        self.assertEqual("".join(found), "ABC")
        self.assertGreater(tallest, 0)


class Server:
    """A local web server for the tests.

    `routes` maps a path to its answers: a list of (HTTP code, body) pairs.
    The last answer repeats, so one pair means the same answer every time.
    `paths` records what the tool asked for, in order.
    """

    def __init__(self, routes: dict[str, list[tuple[int, bytes]]]):
        self.routes = routes
        self.paths: list[str] = []
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                outer.paths.append(self.path)
                answers = outer.routes.get(self.path)
                if not answers:
                    code, body = 404, b""
                elif len(answers) > 1:
                    code, body = answers.pop(0)
                else:
                    code, body = answers[0]
                self.send_response(code)
                self.send_header("Content-Length", str(len(body)))
                if code != 200:
                    self.send_header("Retry-After", "1")
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    @property
    def url(self) -> str:
        return "http://127.0.0.1:%d" % self.server.server_port

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *args):
        self.server.shutdown()
        self.server.server_close()


class PageReaderTest(unittest.TestCase):
    """The page reader must wait out a busy site and take a saved copy."""

    def test_two_busy_answers_then_the_page(self):
        page = b'<img src="/shot">'
        routes = {"/page": [(429, b""), (429, b""), (200, page)]}
        with Server(routes) as site:
            with mock.patch("font_maker.time.sleep") as sleep:
                html = font_maker.read_page(site.url + "/page")
            self.assertEqual(len(site.paths), 3)        # two refusals, then the page
            self.assertEqual(sleep.call_args_list, [mock.call(1), mock.call(1)])
        self.assertEqual(html, page.decode())

    def test_a_page_that_stays_busy_is_an_error(self):
        with Server({"/page": [(429, b"")]}) as site:
            with mock.patch("font_maker.time.sleep"):
                with self.assertRaises(font_maker.PictureError):
                    font_maker.read_page(site.url + "/page")
        self.assertEqual(len(site.paths), 3)            # it stops after three tries

    def test_saved_page_is_read_without_the_network(self):
        html = '<img src="/shot">'
        with tempfile.TemporaryDirectory() as folder:
            saved = Path(folder) / "saved.html"
            saved.write_text(html, encoding="utf-8")
            # No server listens on port 1.  A network read would fail.
            self.assertEqual(font_maker.page_html("http://127.0.0.1:1/page", saved), html)

    def test_from_site_uses_a_saved_page(self):
        picture = line_of("ABC")
        raw = png(picture.gray, picture.width, picture.height)
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            saved = root / "saved.html"
            saved.write_text('<img src="/shot">', encoding="utf-8")
            # The saved copy means the page is never asked for, only the picture.
            with Server({"/shot": [(200, raw)]}) as site:
                found = font_maker.from_site(site.url + "/page", 4, 400,
                                             out=root / "out", saved=saved)
                self.assertEqual(site.paths, ["/shot"])  # no page request
        self.assertEqual(len(found), 1)
        self.assertTrue(found[0][0].endswith("/shot"))
        self.assertGreater(found[0][1].width, 10)


def fake_ego_browser(folder: Path, print_text: str = '<img src="/shot">',
                     fail: bool = False) -> tuple[Path, Path]:
    """Write a stand-in for the ego-browser command, so the test needs no
    browser.  It saves the script it gets, then prints the page."""
    binary = folder / "ego-browser"
    log = folder / "script.txt"
    binary.write_text(
        "#!/usr/bin/env python3\n"
        "import os, sys\n"
        "open(os.environ['FAKE_EGO_LOG'], 'w').write(sys.stdin.read())\n"
        + ("sys.exit('ego lite is not running')\n" if fail
           else "print(%r)\n" % print_text),
        encoding="utf-8")
    binary.chmod(0o755)
    return binary, log


class BrowserFallbackTest(unittest.TestCase):
    """When the plain read fails, the tool tries the ego lite browser.  It must
    say how to fix the problem when there is no browser."""

    def test_a_busy_page_is_read_in_the_browser(self):
        page_text = '<img src="/shot">'
        with tempfile.TemporaryDirectory() as folder:
            binary, log = fake_ego_browser(Path(folder))
            path = str(binary.parent) + os.pathsep + os.environ.get("PATH", "")
            with Server({"/page": [(429, b"")]}) as site:
                with mock.patch.dict(os.environ,
                                     {"PATH": path, "FAKE_EGO_LOG": str(log)}):
                    with mock.patch("font_maker.time.sleep"):
                        html = font_maker.page_html(site.url + "/page")
                self.assertEqual(len(site.paths), 3)  # the plain read gave up
                self.assertEqual(html, page_text)
            script = log.read_text(encoding="utf-8")
        self.assertIn(site.url + "/page", script)     # it opened that page

    def test_a_missing_browser_says_how_to_add_one(self):
        with tempfile.TemporaryDirectory() as folder:
            with Server({"/page": [(429, b"")]}) as site:
                # An empty PATH has no ego-browser command.
                with mock.patch.dict(os.environ, {"PATH": folder}):
                    with mock.patch("font_maker.time.sleep"):
                        with self.assertRaises(font_maker.PictureError) as caught:
                            font_maker.page_html(site.url + "/page")
        message = str(caught.exception)
        self.assertIn("https://github.com/citrolabs/ego-lite", message)
        self.assertIn("--page saved.html", message)

    def test_a_browser_that_stops_says_how_to_fix_it(self):
        with tempfile.TemporaryDirectory() as folder:
            binary, log = fake_ego_browser(Path(folder), fail=True)
            path = str(binary.parent) + os.pathsep + os.environ.get("PATH", "")
            with Server({"/page": [(429, b"")]}) as site:
                with mock.patch.dict(os.environ,
                                     {"PATH": path, "FAKE_EGO_LOG": str(log)}):
                    with mock.patch("font_maker.time.sleep"):
                        with self.assertRaises(font_maker.PictureError) as caught:
                            font_maker.page_html(site.url + "/page")
        self.assertIn("https://github.com/citrolabs/ego-lite", str(caught.exception))


class SiteTest(unittest.TestCase):
    """A page that links to pictures with no extension in the name."""

    def test_picture_kind_comes_from_the_bytes(self):
        picture = line_of("ABC")
        raw = png(picture.gray, picture.width, picture.height)
        page = b'<img src="/shot">'
        routes = {"/index.html": [(200, page)], "/shot": [(200, raw)]}
        with tempfile.TemporaryDirectory() as folder:
            with Server(routes) as site:
                found = font_maker.from_site(site.url + "/index.html", 4, 400,
                                             out=Path(folder) / "out")
        self.assertEqual(len(found), 1)
        self.assertTrue(found[0][0].endswith("/shot"))
        self.assertGreater(found[0][1].width, 10)


if __name__ == "__main__":
    unittest.main()
