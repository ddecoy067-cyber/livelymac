"""The library state and its file.  No AppKit, so it runs anywhere.

The store holds the list of wallpapers, the active one and the settings.  It
writes them to library.json and tells the engine when they change.
"""

from __future__ import annotations

import json
import os
import shutil
import uuid
from urllib.parse import urlsplit

from . import library
from .models import FIT_MODES, WallpaperItem, kind_for, preset_items, public_host


def default_support_dir() -> str:
    # The old variable name still works, so an update keeps its settings.
    override = os.environ.get("LIVEMAC_SUPPORT_DIR") or os.environ.get("LIVELY_SUPPORT_DIR")
    if override:
        return override
    home = os.path.join(os.path.expanduser("~"), "Library", "Application Support")
    folder = os.path.join(home, "LiveMac")
    old = os.path.join(home, "LivelyMac")
    # An earlier install keeps its wallpaper list.
    if not os.path.exists(folder) and os.path.isdir(old):
        return old
    return folder


class WallpaperStore:
    """Items, the active item and the user settings."""

    def __init__(self, support_dir: str | None = None, login_item=None) -> None:
        self.support_dir = support_dir or default_support_dir()
        self.login_item = login_item
        self.items: list[WallpaperItem] = []
        self.active_id: str | None = None
        self.paused = False
        self.click_through = True
        self.mute_video = True
        self.fit = "fill"
        self.span = False
        self.pause_fullscreen = True
        self.login_unavailable = False
        self.launch_at_login = False
        self.is_loading = True

        # Hooks set by the native shells.
        self.on_apply = None          # callable(item, options)
        self.on_clear = None          # callable()
        self.on_forget = None         # callable(item)

        os.makedirs(self.support_dir, exist_ok=True)
        self.load()
        self.is_loading = False

    # ---------------------------------------------------------- helpers
    @property
    def library_path(self) -> str:
        return os.path.join(self.support_dir, "library.json")

    @property
    def active_item(self) -> WallpaperItem | None:
        return next((row for row in self.items if row.id == self.active_id), None)

    @property
    def built_in_items(self) -> list[WallpaperItem]:
        return [row for row in self.items if row.is_built_in]

    @property
    def imported_items(self) -> list[WallpaperItem]:
        return [row for row in self.items if not row.is_built_in]

    def options(self) -> dict:
        return {
            "paused": self.paused,
            "clickThrough": self.click_through,
            "muted": self.mute_video,
            "fit": self.fit,
            "span": self.span,
            "pauseFullscreen": self.pause_fullscreen,
        }

    # ---------------------------------------------------------- actions
    def _show(self, item: WallpaperItem | None) -> bool:
        """Make an item active and show it.  On failure the old one comes back."""
        previous = self.active_id
        self.active_id = item.id if item else None
        self.save()
        if self.apply():
            return True
        self.active_id = previous
        self.save()
        self.apply()
        return False

    def activate(self, item: WallpaperItem) -> bool:
        """Show an item.  Returns False and keeps the old one when it fails."""
        if self.active_id == item.id:
            # Show it again: the engine may have lost its window, and this
            # is how the user gets the wallpaper back.
            return self.apply()
        return self._show(item)

    def import_file(self, path: str) -> WallpaperItem:
        """Copy one file into the library and show it.  Raises ValueError for a bad file."""
        if not library.supported(path):
            raise ValueError(
                "This format is not supported. Use a video, GIF, picture or web page."
            )
        installed = library.copy_file(path, self.support_dir)
        item = WallpaperItem(
            name=os.path.splitext(os.path.basename(path))[0],
            kind=kind_for(installed),
            source=installed,
        )
        self.items.append(item)
        if not self._show(item):
            # A file that cannot be shown must not stay in the library.
            self.items = [row for row in self.items if row.id != item.id]
            self.save()
            self.remove_cached_files(item)
            raise ValueError("This file cannot be shown. Check that it plays.")
        return item

    def add_web_wallpaper(self, raw: str) -> str | None:
        """Return an error text, or None when the URL was added."""
        text = raw.strip()
        # Only https: a plain http page can be changed by the network.
        if not text or "\\" in text or any(character.isspace() for character in text):
            return "Enter a full https web address."
        parts = urlsplit(text)
        try:
            port = parts.port
        except ValueError:
            # A port outside 1-65535, or not a number.
            return "Enter a full https web address."
        if port is not None and port < 1:
            return "Enter a full https web address."
        if (
            parts.scheme != "https"
            or not parts.hostname
            or parts.username
            or parts.password
            or not public_host(parts.hostname)
        ):
            return "Enter a public https web address. A local address is not allowed."
        # The same page must not sit in the library twice.
        existing = next(
            (row for row in self.items if row.is_remote and row.source == text),
            None,
        )
        if existing is not None:
            if not self.activate(existing):
                return "This web page could not be shown. Check the address."
            return None
        # The path tells two pages on one site apart.
        path = parts.path.rstrip("/")
        name = (parts.hostname + path)[:60]
        item = WallpaperItem(name=name, kind="web", source=text)
        self.items.append(item)
        if not self._show(item):
            self.items = [row for row in self.items if row.id != item.id]
            self.save()
            return "This web page could not be shown. Check the address."
        return None

    def add_imported(self, new_items: list[WallpaperItem]) -> int:
        """Add the imported items and show the first one.

        Returns how many items stayed in the library, so the message to the
        user cannot count one that was dropped.
        """
        if not new_items:
            return 0
        added: list[WallpaperItem] = []
        for item in new_items:
            item.id = str(uuid.uuid4()).upper()
            item.is_built_in = False
            self.items.append(item)
            added.append(item)
        if not self._show(added[0]):
            # Keep the library clean: drop the item that cannot be shown.
            failed = added[0]
            self.items = [row for row in self.items if row.id != failed.id]
            self.save()
            self.remove_cached_files(failed)
            return len(added) - 1
        return len(added)

    def remove(self, item: WallpaperItem) -> None:
        if item.is_built_in:
            return
        index = next((i for i, row in enumerate(self.items) if row.id == item.id), None)
        self.items = [row for row in self.items if row.id != item.id]
        if self.active_id == item.id:
            # Show the neighbour, not always the first wallpaper.
            self.active_id = (
                self.items[min(index or 0, len(self.items) - 1)].id
                if self.items else None
            )
        self.save()
        self.apply()
        if self.on_forget:
            self.on_forget(item)
        self.remove_cached_files(item)

    def remove_cached_files(self, item: WallpaperItem) -> None:
        """Delete only the copy that the importer made."""
        if item.is_remote:
            return
        root = os.path.join(self.support_dir, "Wallpapers")
        root_path = os.path.realpath(root)
        source = os.path.realpath(item.source)
        if not source.startswith(root_path + os.sep):
            return
        relative = source[len(root_path) + 1:]
        name = relative.split(os.sep)[0]
        if not name or name in (".", ".."):
            return
        folder = os.path.join(root_path, name)
        if os.path.dirname(os.path.realpath(folder)) != root_path:
            return
        shutil.rmtree(folder, ignore_errors=True)

    def cycle_next(self) -> None:
        if not self.items:
            return
        index = next((i for i, row in enumerate(self.items) if row.id == self.active_id), -1)
        self.activate(self.items[(index + 1) % len(self.items)])

    # ---------------------------------------------------------- settings
    SETTING_NAMES = (
        "paused", "click_through", "mute_video", "fit", "launch_at_login",
        "span", "pause_fullscreen",
    )

    def set_setting(self, name: str, value) -> None:
        if name not in self.SETTING_NAMES:
            return
        if name == "fit" and value not in FIT_MODES:
            return
        if name != "fit" and not isinstance(value, bool):
            value = bool(value)
        if getattr(self, name, None) == value:
            return
        setattr(self, name, value)
        if self.is_loading:
            return
        if name == "launch_at_login":
            self.sync_login_item()
            return
        self.save()
        self.apply()

    def sync_login_item(self) -> None:
        if not self.login_item:
            # Nothing can register the app, so the switch must not stay on.
            self.launch_at_login = False
            self.login_unavailable = True
            self.save()
            return
        if not self.login_item.set(self.launch_at_login):
            self.launch_at_login = self.login_item.is_enabled()
            self.login_unavailable = True
            self.save()
            return
        self.login_unavailable = False
        self.save()

    # ---------------------------------------------------------- engine
    def apply(self) -> bool:
        """Ask the engine to show the active item.  False when it refused."""
        if self.is_loading:
            return True
        item = self.active_item
        if not item:
            if self.on_clear:
                self.on_clear()
            return True
        if not self.on_apply:
            return True
        return self.on_apply(item, self.options()) is not False

    # ---------------------------------------------------------- file
    def load(self) -> None:
        presets = preset_items()
        try:
            if os.path.getsize(self.library_path) > 8 * 1024 * 1024:
                raise ValueError("the library file is too large")
            with open(self.library_path, "r", encoding="utf-8") as handle:
                snapshot = json.load(handle)
        except ValueError:
            # Keep a copy of a broken file, so the old list is not lost.
            try:
                shutil.copy2(self.library_path, self.library_path + ".corrupt")
            except OSError:
                pass
            self.items = presets
            self.active_id = presets[0].id if presets else None
            self.apply_login_state()
            self.save()
            return
        except OSError:
            self.items = presets
            self.active_id = presets[0].id if presets else None
            self.apply_login_state()
            self.save()          # the lock-screen saver reads this file
            return

        if not isinstance(snapshot, dict):
            snapshot = {}          # a wrong file must not stop the app
        rows = snapshot.get("items", [])
        merged = []
        seen_ids: set[str] = set()
        for row in rows if isinstance(rows, list) else []:
            if not isinstance(row, dict):
                continue
            item = WallpaperItem.from_json(row)
            if not item.source:
                continue
            if item.id in seen_ids:
                # A hand-edited file can repeat an id.  Two cards with one id
                # cannot be told apart, and Remove would delete both rows.
                item.id = str(uuid.uuid4()).upper()
            seen_ids.add(item.id)
            merged.append(item)
        known = {row.source for row in merged if row.is_built_in}
        for row in presets:
            if row.source not in known:
                merged.append(row)
        self.items = merged

        wanted = snapshot.get("activeID")
        self.active_id = (
            wanted if any(row.id == wanted for row in merged)
            else (merged[0].id if merged else None)
        )
        self.paused = bool(snapshot.get("paused", False))
        self.click_through = bool(snapshot.get("clickThrough", True))
        self.mute_video = bool(snapshot.get("muteVideo", True))
        fit = snapshot.get("fit", "fill")
        self.fit = fit if fit in FIT_MODES else "fill"
        self.span = bool(snapshot.get("span", False))
        self.pause_fullscreen = bool(snapshot.get("pauseFullscreen", True))
        self.apply_login_state()
        self.show_preset_when_file_gone()

    def show_preset_when_file_gone(self) -> None:
        """A local file that went away must not leave the desktop empty.

        The item stays in the library, so the user can see it and remove it.
        """
        item = self.active_item
        if item is None or item.is_remote or item.kind == "preset":
            return
        if os.path.exists(item.source):
            return
        first = next((row for row in self.items if row.kind == "preset"), None)
        if first is not None and first.id != self.active_id:
            self.active_id = first.id
            self.save()

    def apply_login_state(self) -> None:
        if not self.login_item:
            return
        if not self.login_item.is_supported():
            # No bundle, or an old macOS: tell the page to disable the switch.
            self.launch_at_login = False
            self.login_unavailable = True
            return
        self.launch_at_login = self.login_item.is_enabled()
        self.login_unavailable = False

    def save(self) -> None:
        snapshot = {
            "items": [row.to_json() for row in self.items],
            "activeID": self.active_id,
            "paused": self.paused,
            "clickThrough": self.click_through,
            "muteVideo": self.mute_video,
            "fit": self.fit,
            "span": self.span,
            "pauseFullscreen": self.pause_fullscreen,
        }
        try:
            os.makedirs(self.support_dir, exist_ok=True)
            temp = self.library_path + ".tmp"
            with open(temp, "w", encoding="utf-8") as handle:
                json.dump(snapshot, handle, indent=2)
            os.replace(temp, self.library_path)
        except OSError as error:
            print(f"LiveMac: could not save library: {error}")
