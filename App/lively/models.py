"""Data for the wallpaper library.  No AppKit here, so it runs anywhere."""

from __future__ import annotations

import ipaddress
import os
import uuid
from dataclasses import dataclass, field

VIDEO_EXT = {"mp4", "mov", "m4v", "mpg", "mpeg", "avi"}
WEB_EXT = {"webm", "html", "htm"}
IMAGE_EXT = {"png", "jpg", "jpeg", "gif", "heic", "webp", "bmp", "tif", "tiff"}


def public_host(hostname: str) -> bool:
    """False for a local or private name, which a wallpaper must not load."""
    name = hostname.rstrip(".").lower()
    if name in ("localhost", "0.0.0.0", "::1", "::"):
        return False
    if name.endswith((".localhost", ".local", ".internal", ".home.arpa")):
        return False
    # A name of digits and dots is a short form of an address: "127.1" and
    # "2130706433" both reach this Mac.  A real name has a letter in it.
    if all(character.isdigit() or character == "." for character in name):
        return False
    try:
        address = ipaddress.ip_address(name)
    except ValueError:
        return True                 # a normal name; the network resolves it
    return not (address.is_private or address.is_loopback or address.is_link_local
                or address.is_reserved or address.is_multicast
                or address.is_unspecified)


@dataclass
class WallpaperItem:
    """One wallpaper: a preset, a video, a picture or a web page."""

    name: str
    kind: str                      # preset | video | web | image
    source: str                    # file path, http(s) URL or preset id
    is_built_in: bool = False
    id: str = field(default_factory=lambda: str(uuid.uuid4()).upper())

    def to_json(self) -> dict:
        return {
            "id": self.id,
            "name": self.name,
            "kind": self.kind,
            "source": self.source,
            "isBuiltIn": self.is_built_in,
        }

    @classmethod
    def from_json(cls, row: dict) -> "WallpaperItem":
        name = row.get("name")
        kind = row.get("kind")
        source = row.get("source")
        return cls(
            # A wrong value must not become the text "None" on a card.
            name=name.strip() if isinstance(name, str) and name.strip() else "Wallpaper",
            kind=kind if isinstance(kind, str) and kind else "image",
            source=source if isinstance(source, str) else "",
            is_built_in=bool(row.get("isBuiltIn", False)),
            id=str(row.get("id") or uuid.uuid4()).upper(),
        )

    @property
    def is_remote(self) -> bool:
        return self.source.lower().startswith(("http://", "https://"))

    @property
    def url(self) -> str | None:
        if self.kind == "preset":
            return None
        return self.source

    @property
    def symbol(self) -> str:
        return {"preset": "sparkles", "video": "film", "web": "globe", "image": "photo"}.get(
            self.kind, "photo"
        )


def kind_for(path: str) -> str:
    if path.lower().startswith(("http://", "https://")):
        return "web"
    ext = os.path.splitext(path)[1].lstrip(".").lower()
    if ext in VIDEO_EXT:
        return "video"
    if ext in WEB_EXT:
        return "web"
    if ext in IMAGE_EXT:
        return "image"
    return "web"


FIT_MODES = ("fill", "fit", "stretch")
FIT_LABELS = {"fill": "Fill", "fit": "Fit", "stretch": "Stretch"}


@dataclass(frozen=True)
class Preset:
    """A built-in animated scene and the colours its card uses."""

    id: str
    name: str
    summary: str
    colors: tuple[int, ...]
    symbol: str


PRESETS: tuple[Preset, ...] = (
    Preset("aurora", "Aurora", "Slow northern lights over a dark sky.",
           (0x020B10, 0x0B4A3F, 0x38E0A8, 0x7B6BFF), "sparkles"),
    Preset("starfield", "Starfield", "Drifting stars in deep space.",
           (0x02030A, 0x111A36, 0x8FB6FF), "moon.stars"),
    Preset("nebula", "Nebula", "Colour clouds turning very slowly.",
           (0x06020E, 0x4B1B7A, 0xD14AFF, 0x2B7BFF), "cloud.moon"),
    Preset("rain", "Rain", "Fine rain on a dark window.",
           (0x05080C, 0x1C2A33, 0x9FC4D6), "cloud.rain"),
    Preset("snow", "Snow", "Light snow with a soft wind.",
           (0x0A1018, 0x2A3B4D, 0xE8F2FF), "snowflake"),
    Preset("bokeh", "Bokeh", "Warm out-of-focus light circles.",
           (0x0C0704, 0x4A2A12, 0xFFC46B, 0xFF7A5C), "circle.dotted"),
    Preset("lava", "Lava", "Slow glowing embers from below.",
           (0x0A0302, 0x4B1108, 0xFF6A1F, 0xFFCF6B), "flame"),
)


def preset(preset_id: str) -> Preset | None:
    return next((row for row in PRESETS if row.id == preset_id), None)


def preset_items() -> list[WallpaperItem]:
    return [
        WallpaperItem(name=row.name, kind="preset", source=row.id, is_built_in=True)
        for row in PRESETS
    ]
