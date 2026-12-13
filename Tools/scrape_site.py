#!/usr/bin/env python3
"""Scrape https://www.wallpaperengine.io/en and strip every font from the copy.

The copy is written to Tools/out/:

    out/site/        the page, its CSS, JS and images, rewritten to open offline
    out/fonts/       the font files that were taken out of the copy (for analysis)
    out/report.json  what was fetched, what was removed, what was found

Only the Python standard library is used.  The scraper reads robots.txt first,
waits between requests, and never leaves the starting host.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import posixpath
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

BASE = "https://www.wallpaperengine.io"
START = "/en"
HOST = urllib.parse.urlsplit(BASE).netloc
UA = "LiveMac-site-archiver/1.0 (+tools/scrape_site.py)"
FONT_EXT = {".woff", ".woff2", ".ttf", ".otf", ".eot"}
ASSET_EXT = {".css", ".js", ".png", ".jpg", ".jpeg", ".webp", ".svg", ".ico",
             ".avif", ".gif", ".mp4", ".webm", ".json", ".txt"}
MAX_PAGES = 8
DELAY = 0.4

FONT_FILE_RE = re.compile(r"[^\"'()\s]+\.(?:woff2?|ttf|otf|eot)(?:\?[^\"'()\s]*)?", re.I)


def is_font(url: str) -> bool:
    path = urllib.parse.urlsplit(url).path.lower()
    return any(path.endswith(ext) for ext in FONT_EXT)


def rule_matches(path: str, rule: str) -> bool:
    """True when a robots.txt rule blocks this path.

    A rule holds a folder, not a word: "/en" blocks "/en/page", but it must
    not block "/energy".
    """
    if not rule:
        return False
    if "*" in rule or "$" in rule:
        # "*" stands for any text and "$" for the end of the path.
        pattern = ""
        for part in re.split(r"([*$])", rule):
            if part == "*":
                pattern += ".*"
            elif part == "$":
                pattern += "$"
            else:
                pattern += re.escape(part)
        return re.fullmatch(pattern, path) is not None
    rule = urllib.parse.urlsplit(urllib.parse.urljoin(BASE, rule)).path or "/"
    return path == rule or path.startswith(rule.rstrip("/") + "/")


class Fetcher:
    def __init__(self, cache: Path, delay: float) -> None:
        self.cache = cache
        self.cache.mkdir(parents=True, exist_ok=True)
        self.delay = delay
        self.results: dict[str, dict] = {}
        self.last = 0.0
        self.max_bytes = 64 * 1024 * 1024

    def get(self, url: str) -> bytes | None:
        if urllib.parse.urlsplit(url).scheme not in ("http", "https"):
            self.results[url] = {"status": 0, "error": "bad scheme", "bytes": 0}
            return None
        key = hashlib.sha256(url.encode()).hexdigest()[:24]
        blob = self.cache / key
        if blob.exists():
            return blob.read_bytes()
        wait = self.delay - (time.time() - self.last)
        if wait > 0:
            time.sleep(wait)
        request = urllib.request.Request(url, headers={"User-Agent": UA})
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                data = response.read(self.max_bytes + 1)
                status = response.status
                kind = response.headers.get("content-type", "")
                if len(data) > self.max_bytes:
                    self.results[url] = {"status": status, "bytes": 0, "error": "too large"}
                    return None
        except urllib.error.HTTPError as error:
            self.results[url] = {"status": error.code, "bytes": 0}
            return None
        except urllib.error.URLError as error:
            self.results[url] = {"status": 0, "error": str(error.reason), "bytes": 0}
            return None
        finally:
            self.last = time.time()
        blob.write_bytes(data)
        self.results[url] = {"status": status, "bytes": len(data), "type": kind}
        return data

    def allowed(self, url: str) -> bool:
        robots = self.get(urllib.parse.urljoin(BASE, "/robots.txt"))
        if not robots:
            return True
        path = urllib.parse.urlsplit(url).path
        rules = []
        active = False
        for line in robots.decode("utf-8", "replace").splitlines():
            line = line.split("#", 1)[0].strip()
            if not line or ":" not in line:
                continue
            field, value = (part.strip() for part in line.split(":", 1))
            field = field.lower()
            if field == "user-agent":
                active = value in ("*", "livemac-site-archiver", "livelymac-site-archiver")
            elif field == "disallow" and active and value:
                rules.append(value)
        return not any(rule_matches(path, rule) for rule in rules)


def page_rel(url: str) -> str:
    """Path of a same-host URL inside the copy, without a leading slash."""
    path = urllib.parse.unquote(urllib.parse.urlsplit(url).path).lstrip("/")
    if not path or path.endswith("/") or "." not in path.rsplit("/", 1)[-1]:
        path = path.rstrip("/") + ("/" if path else "") + "index.html"
    return path


def local_path(url: str, out: Path) -> Path | None:
    if urllib.parse.urlsplit(url).scheme not in ("http", "https"):
        return None
    target = (out / page_rel(url)).resolve()
    if out.resolve() not in target.parents and target != out.resolve():
        return None
    return target


def strip_fonts(css: str) -> tuple[str, list[str]]:
    """Remove @font-face blocks and any font file reference.  Return families."""
    families: list[str] = []
    for block in re.findall(r"@font-face\s*\{(?:[^{}]|\{[^}]*\})*\}", css):
        match = re.search(r"font-family\s*:\s*([^;}]+)", block)
        if match:
            families.append(match.group(1).strip().strip("'\""))
    css = re.sub(r"@font-face\s*\{(?:[^{}]|\{[^}]*\})*\}", "", css)
    css = re.sub(r"\s*src\s*:[^;}]*;?", "", css)
    css = FONT_FILE_RE.sub("", css)
    for family in set(families):
        pattern = r"(font-family\s*:[^;}]*?)\b" + re.escape(family) + r"\s*,\s*"
        css = re.sub(pattern, r"\1", css, flags=re.I)
        css = re.sub(r"(font-family\s*:\s*)" + re.escape(family) + r"\b",
                     r"\1system-ui", css, flags=re.I)
    # The family name can also sit in a custom property or a shorthand.
    lines = []
    for line in css.split("\n"):
        bare = line.lstrip()
        if families and not bare.startswith(("/*", "*", "//")):
            lowered = line.lower()
            if "font" in lowered and ":" in line:
                for family in set(families):
                    name = re.escape(family)
                    line = re.sub(r"(?<![\w-])" + name + r"\s*,\s*", "", line, flags=re.I)
                    line = re.sub(r"(?<![\w-])" + name + r"(?![\w-])", "system-ui", line, flags=re.I)
        lines.append(line)
    css = "\n".join(lines)

    # Drop format('woff2') left behind by the src removal.
    css = re.sub(r"format\((['\"])(?:woff2?|truetype|opentype|embedded-opentype)\1\)", "", css)
    return css, families


def relative_url(from_file: str, to_path: str) -> str:
    """A link from one file in the copy to another file in the copy."""
    start = posixpath.dirname(from_file) or "."
    return posixpath.relpath(to_path, start)


def css_assets(css: str, css_url: str) -> list[str]:
    """Same-host files that the CSS points at, so the copy can fetch them."""
    found: list[str] = []
    for match in re.finditer(r"url\(\s*(['\"]?)([^)'\"]+)\1\s*\)", css):
        target = match.group(2).strip()
        if target.startswith("data:"):
            continue
        absolute = urllib.parse.urljoin(css_url, target)
        parts = urllib.parse.urlsplit(absolute)
        if parts.scheme in ("http", "https") and parts.netloc == HOST and not is_font(absolute):
            found.append(absolute)
    return found


def rewrite_css(css: str, css_url: str, page_depth: int) -> str:
    del page_depth
    here = page_rel(css_url)

    def repl(match: re.Match[str]) -> str:
        target = match.group(2).strip()
        absolute = urllib.parse.urljoin(css_url, target)
        parts = urllib.parse.urlsplit(absolute)
        if parts.scheme not in ("http", "https"):
            return match.group(0)
        if parts.netloc != HOST:
            return match.group(0)
        return f'url("{relative_url(here, page_rel(absolute))}")'

    return re.sub(r"url\(\s*(['\"]?)([^)'\"]+)\1\s*\)", repl, css)


def rewrite_srcset(value: str, page_url: str) -> tuple[str, list[str]]:
    if "data:" in value:          # a comma inside a data URL is not a separator
        return value, []
    assets: list[str] = []
    entries: list[str] = []
    for part in value.split(","):
        bits = part.strip().split()
        if not bits:
            continue
        target = bits[0]
        absolute = urllib.parse.urljoin(page_url, target)
        parts = urllib.parse.urlsplit(absolute)
        if parts.scheme in ("http", "https") and parts.netloc == HOST and not is_font(absolute):
            assets.append(absolute)
            link = relative_url(page_rel(page_url), page_rel(absolute))
            entries.append(" ".join([link] + bits[1:]))
        else:
            entries.append(part.strip())
    return ", ".join(entries), assets


def rewrite_html(html: str, page_url: str, page_depth: int) -> tuple[str, list[str], list[str]]:
    removed: list[str] = []
    assets: list[str] = []

    def link_repl(match: re.Match[str]) -> str:
        tag = match.group(0)
        if re.search(r'as=["\']?font', tag, re.I) or is_font(tag):
            url = re.search(r'href=["\']([^"\']+)', tag)
            if url:
                removed.append(urllib.parse.urljoin(page_url, url.group(1)))
            return ""
        return tag

    html = re.sub(r"<link\b[^>]*>", link_repl, html, flags=re.I)

    def attr_repl(match: re.Match[str]) -> str:
        name, quote, value = match.group(1), match.group(2), match.group(3)
        if is_font(value):
            removed.append(urllib.parse.urljoin(page_url, value))
            return ""
        if re.match(r"^(?:https?:)?//", value) or value.startswith(("data:", "#", "mailto:", "tel:")):
            return match.group(0)
        absolute = urllib.parse.urljoin(page_url, value)
        if urllib.parse.urlsplit(absolute).netloc != HOST:
            return match.group(0)
        return f'{name}={quote}{relative_url(page_rel(page_url), page_rel(absolute))}{quote}'

    del page_depth
    html = re.sub(r'\b(src|href|poster)=(["\'])([^"\']*)\2', attr_repl, html, flags=re.I)

    def srcset_repl(match: re.Match[str]) -> str:
        quote = match.group(1)
        value, found = rewrite_srcset(match.group(2), page_url)
        assets.extend(found)
        return f"srcset={quote}{value}{quote}"

    html = re.sub(r'\bsrcset=(["\'])([^"\']*)\1', srcset_repl, html, flags=re.I)
    html = re.sub(r"<style\b[^>]*>(.*?)</style>",
                  lambda m: "<style>" + strip_fonts(m.group(1))[0] + "</style>",
                  html, flags=re.S | re.I)
    return html, removed, assets


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent / "out")
    parser.add_argument("--start", default=START)
    parser.add_argument("--delay", type=float, default=DELAY)
    parser.add_argument("--max-bytes", type=int, default=8 * 1024 * 1024,
                        help="skip a file larger than this (default 8 MiB)")
    args = parser.parse_args()

    site = args.out / "site"
    fonts = args.out / "fonts"
    site.mkdir(parents=True, exist_ok=True)
    fonts.mkdir(parents=True, exist_ok=True)

    start_url = urllib.parse.urljoin(BASE, args.start)
    start_parts = urllib.parse.urlsplit(start_url)
    if start_parts.scheme != "https" or start_parts.netloc != HOST:
        parser.error("--start must be a path on https://%s" % HOST)

    fetcher = Fetcher(Path(__file__).resolve().parent / ".cache", args.delay)
    queue = [start_url]
    seen: set[str] = set()
    pages: list[str] = []
    removed_fonts: dict[str, dict] = {}
    stripped_families: set[str] = set()
    saved: list[str] = []

    if not fetcher.allowed(queue[0]):
        print("robots.txt does not allow this path", file=sys.stderr)
        return 2

    while queue and len(pages) < MAX_PAGES:
        url = queue.pop(0)
        if url in seen:
            continue
        seen.add(url)
        depth = page_rel(url).count("/")
        html_bytes = fetcher.get(url)
        if not html_bytes:
            continue
        pages.append(url)
        html = html_bytes.decode("utf-8", "replace")
        html, gone, page_assets = rewrite_html(html, url, max(depth, 0))
        for font in gone:
            removed_fonts[font] = {"page": url}
        target = local_path(url, site)
        if target is None:
            # A page that falls outside the copy is skipped, not a crash.
            print("skip %s: the path is not inside the copy" % url, file=sys.stderr)
            continue
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(html, encoding="utf-8")
        saved.append(str(target.relative_to(args.out)))

        for link in re.findall(r'<a\b[^>]*href=["\']([^"\']+)', html):
            absolute = urllib.parse.urljoin(url, link)
            parts = urllib.parse.urlsplit(absolute)
            if parts.netloc != HOST or parts.scheme not in ("http", "https"):
                continue
            if absolute.split("#")[0] in seen or not parts.path.startswith("/en"):
                continue
            if re.search(r"\.(woff2?|ttf|otf|zip|exe)$", parts.path, re.I):
                continue
            if absolute not in queue:
                queue.append(absolute)

        css_asset_urls: list[str] = []
        for css_url in re.findall(r'<link\b[^>]*href=["\']([^"\']+\.css[^"\']*)', html):
            absolute = urllib.parse.urljoin(url, css_url)
            css_bytes = fetcher.get(absolute)
            if not css_bytes:
                continue
            raw = css_bytes.decode("utf-8", "replace")
            for font in FONT_FILE_RE.findall(raw):
                removed_fonts[urllib.parse.urljoin(absolute, font)] = {"page": url}
            clean, families = strip_fonts(raw)
            stripped_families.update(families)
            css_asset_urls.extend(css_assets(clean, absolute))
            clean = rewrite_css(clean, absolute, max(depth, 0))
            css_target = local_path(absolute, site)
            if css_target is None:
                continue
            css_target.parent.mkdir(parents=True, exist_ok=True)
            css_target.write_text(clean, encoding="utf-8")
            saved.append(str(css_target.relative_to(args.out)))

        for asset in page_assets + css_asset_urls + re.findall(r'(?:src|href|poster)=["\']([^"\']+)', html):
            absolute = urllib.parse.urljoin(url, asset)
            if urllib.parse.urlsplit(absolute).netloc != HOST:
                continue
            if is_font(absolute):
                removed_fonts.setdefault(absolute, {"page": url})
                continue
            suffix = Path(urllib.parse.urlsplit(absolute).path).suffix.lower()
            if suffix == ".css" or suffix not in ASSET_EXT:
                continue  # CSS is cleaned in the loop above; do not overwrite it.
            data = fetcher.get(absolute)
            if not data or len(data) > args.max_bytes:
                continue
            asset_target = local_path(absolute, site)
            if asset_target is None:
                continue
            asset_target.parent.mkdir(parents=True, exist_ok=True)
            asset_target.write_bytes(data)
            saved.append(str(asset_target.relative_to(args.out)))

    # Keep the removed fonts for the recogniser, not for the copy.
    for font_url, meta in removed_fonts.items():
        data = fetcher.get(font_url)
        if not data:
            meta["fetched"] = False
            continue
        name = Path(urllib.parse.urlsplit(font_url).path).name
        name = re.sub(r"[^A-Za-z0-9._-]", "_", name)
        if name in ("", ".", ".."):
            meta["fetched"] = False
            continue
        (fonts / name).write_bytes(data)
        meta.update({
            "fetched": True,
            "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
            "local": str((fonts / name).relative_to(args.out)),
        })

    report = {
        "start": urllib.parse.urljoin(BASE, args.start),
        "host": HOST,
        "pages": pages,
        "saved": sorted(set(saved)),
        "strippedFamilies": sorted(stripped_families),
        "removedFonts": removed_fonts,
        "requests": fetcher.results,
    }
    (args.out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"pages {len(pages)}, files {len(set(saved))}, fonts removed {len(removed_fonts)}")
    for font in sorted(removed_fonts):
        print("  -", font)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
