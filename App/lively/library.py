"""Catalogue links and the pack importer.  No AppKit, so it runs anywhere.

The importer is the only part that writes wallpaper files.  It copies a pack
into Application Support and refuses paths, links and archives that could
leave the pack folder or fill the disk.
"""

from __future__ import annotations

import json
import os
import shutil
import tempfile
import uuid
import zipfile

from .models import (
    IMAGE_EXT,
    VIDEO_EXT,
    WEB_EXT,
    WallpaperItem,
    kind_for,
)

MAX_PACK_BYTES = 4 * 1024 * 1024 * 1024
MAX_PACK_FILES = 20_000
MAX_ZIP_ENTRIES = MAX_PACK_FILES
MAX_ZIP_RATIO = 200
MAX_MANIFEST_BYTES = 4 * 1024 * 1024
MANIFESTS = ("project.json", "LivelyInfo.json", "livelyinfo.json")
MANIFEST_KEYS = ("file", "File", "FileName", "filename")


class ImportError_(ValueError):
    """A pack could not be installed.  The text is shown to the user."""


CATALOGUES = (
    {
        "id": "lively",
        "name": "Lively Wallpaper",
        "summary": "91 animated wallpapers made for Lively. Download them with the Lively app, then install the pack here.",
        "symbol": "sparkles",
        "browse": "https://livelywallpaper.net/wallpapers/",
        "links": (
            ("All wallpapers", "https://livelywallpaper.net/wallpapers/"),
            ("Games", "https://livelywallpaper.net/categories/games/"),
            ("Space", "https://livelywallpaper.net/categories/space/"),
            ("Nature", "https://livelywallpaper.net/categories/nature/"),
            ("Abstract", "https://livelywallpaper.net/categories/abstract/"),
            ("Minimal", "https://livelywallpaper.net/categories/minimal/"),
            ("Cozy", "https://livelywallpaper.net/categories/cozy/"),
            ("Pixel Art", "https://livelywallpaper.net/categories/pixels/"),
            ("3D", "https://livelywallpaper.net/categories/3d/"),
            ("Neon", "https://livelywallpaper.net/categories/neon/"),
            ("Dark", "https://livelywallpaper.net/categories/dark/"),
            ("Cute", "https://livelywallpaper.net/categories/cute/"),
            ("Productivity", "https://livelywallpaper.net/categories/productivity/"),
        ),
    },
    {
        "id": "engineSpace",
        "name": "Wallpaper Engine Space",
        "summary": "A catalogue of Steam Workshop wallpapers. Subscribe in Steam to get the files.",
        "symbol": "square.grid.2x2",
        "browse": "https://www.wallpaperengine.space/wallpaper",
        "links": (
            ("Discover", "https://www.wallpaperengine.space/wallpaper"),
            ("Popular", "https://www.wallpaperengine.space/wallpaper?sort=popular"),
            ("Trending", "https://www.wallpaperengine.space/wallpaper?sort=trending"),
            ("New", "https://www.wallpaperengine.space/wallpaper?sort=added"),
            ("Categories", "https://www.wallpaperengine.space/categories"),
            ("Collections", "https://www.wallpaperengine.space/collections"),
        ),
    },
    {
        "id": "engineOfficial",
        "name": "Wallpaper Engine",
        "summary": "The Windows app and the Steam Workshop. Wallpapers are free to subscribe.",
        "symbol": "pc",
        "browse": "https://www.wallpaperengine.io/en",
        "links": (
            ("Official site", "https://www.wallpaperengine.io/en"),
            ("Steam Workshop", "https://steamcommunity.com/app/431960/workshop/"),
            ("Get the app on Steam", "https://store.steampowered.com/app/431960/"),
            ("Android app", "https://www.wallpaperengine.io/android/en"),
        ),
    },
)


def _inside(base: str, target: str) -> bool:
    base = os.path.realpath(base)
    target = os.path.realpath(target)
    return target == base or target.startswith(base + os.sep)


def confined(relative: str, folder: str) -> str | None:
    """Join a manifest path to its pack, or refuse a path outside the pack."""
    if not relative or "\0" in relative or os.path.isabs(relative):
        return None
    target = os.path.join(folder, relative)
    if not _inside(folder, target) or os.path.islink(target):
        return None
    real_parent = os.path.realpath(os.path.dirname(target))
    if not _inside(folder, real_parent):
        return None
    return target


def _safe_name(name: str) -> bool:
    if not name or "\0" in name or name.startswith(("/", "\\")) or ":" in name:
        return False
    parts = name.replace("\\", "/").split("/")
    return not any(part in ("..", ".") for part in parts)


def free_bytes(folder: str | None = None) -> int:
    """Free space on the disk that holds a folder, or -1 when unknown."""
    try:
        return shutil.disk_usage(folder or tempfile.gettempdir()).free
    except OSError:
        return -1


def validate_zip(path: str) -> int:
    """Read the zip index before extraction.  Return the unpacked size.

    Unsafe content is refused here, before anything is written.
    """
    try:
        with zipfile.ZipFile(path) as archive:
            infos = archive.infolist()
            if len(infos) > MAX_ZIP_ENTRIES:
                raise ImportError_("The .zip file holds too many files.")
            total = 0
            compressed = 0
            for info in infos:
                if not _safe_name(info.filename):
                    raise ImportError_("The .zip file holds an unsafe path. It was not opened.")
                if info.flag_bits & 0x1:
                    raise ImportError_("The .zip file is encrypted. It was not opened.")
                mode = (info.external_attr >> 16) & 0xF000
                if mode == 0xA000:
                    raise ImportError_("The .zip file holds a link. It was not opened.")
                if info.file_size < 0 or info.compress_size < 0:
                    raise ImportError_("The .zip file is not valid. It was not opened.")
                total += info.file_size
                compressed += info.compress_size
                if total > MAX_PACK_BYTES:
                    raise ImportError_("This pack is larger than 4 GB.")
                # Check each entry as well: one small file can hide a bomb.
                if info.compress_size > 0 and info.file_size // info.compress_size > MAX_ZIP_RATIO:
                    raise ImportError_("The .zip file expands too much. It was not opened.")
                if compressed > 0 and total // compressed > MAX_ZIP_RATIO:
                    raise ImportError_("The .zip file expands too much. It was not opened.")
            return total
    except zipfile.BadZipFile as error:
        raise ImportError_("The .zip file could not be opened.") from error


def copy_folder(source: str, support_dir: str) -> str:
    """Copy the real files of a pack.  Links are skipped, size is capped.

    One walk only: the size is counted while the files are copied.
    """
    destination = os.path.join(support_dir, "Wallpapers", str(uuid.uuid4()).upper())
    os.makedirs(destination, exist_ok=True)
    copied_bytes = 0
    copied_files = 0
    try:
        for root, dirs, files in os.walk(source, followlinks=False):
            # A linked folder is skipped here, before os.walk can enter it.
            dirs[:] = [
                name for name in dirs
                if not name.startswith(".")
                and not os.path.islink(os.path.join(root, name))
            ]
            relative = os.path.relpath(root, source)
            target_dir = destination if relative == "." else os.path.join(destination, relative)
            os.makedirs(target_dir, exist_ok=True)
            for name in files:
                full = os.path.join(root, name)
                if name.startswith(".") or os.path.islink(full) or not os.path.isfile(full):
                    continue        # a link or a special file is not copied
                # Count the real file again while copying: a file can grow
                # after the first size check.
                copied_bytes += os.path.getsize(full)
                if copied_bytes > MAX_PACK_BYTES:
                    raise ImportError_("This pack is larger than 4 GB.")
                copied_files += 1
                if copied_files > MAX_PACK_FILES:
                    raise ImportError_("This pack holds too many files.")
                shutil.copy2(full, os.path.join(target_dir, name))
    except Exception:
        shutil.rmtree(destination, ignore_errors=True)
        raise
    return destination


def _detect_pack(folder: str) -> tuple[str | None, str] | None:
    for manifest_name in MANIFESTS:
        manifest = os.path.join(folder, manifest_name)
        try:
            # A huge manifest must not fill the memory.
            if os.path.getsize(manifest) > MAX_MANIFEST_BYTES:
                continue
            with open(manifest, "r", encoding="utf-8") as handle:
                row = json.load(handle)
        except (OSError, ValueError):
            continue
        if not isinstance(row, dict):
            continue

        title = row.get("title") or row.get("Title")
        candidates: list[str] = []
        for key in MANIFEST_KEYS:
            value = row.get(key)
            if isinstance(value, str):
                candidates.append(value)
        names = row.get("FileNames")
        if isinstance(names, list):
            candidates.extend(str(value) for value in names if isinstance(value, str))

        for candidate in candidates[:200]:
            parts = candidate.replace("\\", "/").split("/")
            if any(part.startswith(".") for part in parts):
                continue        # the copy skips dot files and dot folders
            media = confined(candidate, folder)
            if media and os.path.isfile(media):
                return (title if isinstance(title, str) else None, media)
    return None


def _find_media(folder: str) -> str | None:
    fallback = None
    base_depth = folder.rstrip(os.sep).count(os.sep)
    for root, dirs, files in os.walk(folder):
        dirs[:] = [
            name for name in dirs
            if not name.startswith(".")
            and not os.path.islink(os.path.join(root, name))
        ][:32]
        if root.count(os.sep) - base_depth >= 3:
            dirs[:] = []
        for name in files:
            if name.startswith("."):
                continue        # the copy skips dot files
            full = os.path.join(root, name)
            if os.path.islink(full) or not os.path.isfile(full):
                continue        # a link or a special file is not copied
            ext = os.path.splitext(name)[1].lstrip(".").lower()
            if ext in VIDEO_EXT:
                return full
            if fallback is None and ext in (WEB_EXT | IMAGE_EXT):
                fallback = full
    return fallback


def read_root(media: str) -> str:
    """The folder a local page may read: its own pack root, when it has one.

    The importer copies the whole pack, and a page in a subfolder still needs
    the files next to the manifest (`../assets/style.css`).  A folder with no
    manifest gives the page folder only.
    """
    folder = os.path.dirname(media)
    if not folder:
        return media
    for _ in range(4):
        parent = os.path.dirname(folder)
        if not parent or parent == folder:
            break
        if any(os.path.isfile(os.path.join(parent, name)) for name in MANIFESTS):
            folder = parent
        else:
            break
    return folder


def supported(path: str) -> bool:
    """True when this file is a video, picture or web page we can show."""
    ext = os.path.splitext(path)[1].lstrip(".").lower()
    return ext in (VIDEO_EXT | WEB_EXT | IMAGE_EXT)


def copy_file(source: str, support_dir: str) -> str:
    """Copy one media file into the library, so it stays when the original moves."""
    try:
        if not os.path.isfile(source):
            raise ImportError_("This file cannot be read.")
        if os.path.getsize(source) > MAX_PACK_BYTES:
            raise ImportError_("This file is larger than 4 GB.")
    except OSError as error:
        raise ImportError_(f"This file cannot be read: {error.strerror or 'error'}") from error

    folder = os.path.join(support_dir, "Wallpapers", str(uuid.uuid4()).upper())
    os.makedirs(folder, exist_ok=True)
    try:
        target = os.path.join(folder, os.path.basename(source))
        shutil.copy2(source, target)
        # The file can grow while it is copied, so check the copy again.
        if os.path.getsize(target) > MAX_PACK_BYTES:
            raise ImportError_("This file is larger than 4 GB.")
    except ImportError_:
        shutil.rmtree(folder, ignore_errors=True)
        raise
    except OSError:
        shutil.rmtree(folder, ignore_errors=True)
        raise
    return target


def _install_pack(media: str, title: str | None, fallback_name: str | None,
                  support_dir: str, pack_root: str | None = None) -> WallpaperItem:
    if not supported(media):
        raise ImportError_(
            "This format is not supported. A Wallpaper Engine scene.pkg cannot be played. "
            "Use a video, web page or picture wallpaper."
        )
    # Copy the whole pack, not one folder: a page in a subfolder still needs
    # its files from the pack root.
    root = pack_root or os.path.dirname(media)
    destination = copy_folder(root, support_dir)
    installed = os.path.join(destination, os.path.relpath(media, root))
    name = (title or "").strip() or fallback_name or os.path.splitext(os.path.basename(media))[0]
    return WallpaperItem(name=name, kind=kind_for(installed), source=installed)


def _packs_in(folder: str) -> list[tuple[str, tuple[str | None, str], str]]:
    """The packs in the folders directly under this folder."""
    children = []
    try:
        for entry in os.scandir(folder):
            if entry.name.startswith(".") or not entry.is_dir(follow_symlinks=False):
                continue
            pack = _detect_pack(entry.path)
            if pack:
                children.append((entry.path, pack, entry.name))
    except OSError:
        return []
    return children


def _install_folder(folder: str, fallback_name: str | None, support_dir: str,
                    notes: list[str]) -> list[WallpaperItem]:
    found: list[WallpaperItem] = []
    children = _packs_in(folder)
    if not children:
        # A .zip often holds one top folder, and the packs sit inside it.
        # Look one level deeper before the folder is treated as one pack.
        try:
            for entry in os.scandir(folder):
                if entry.name.startswith(".") or not entry.is_dir(follow_symlinks=False):
                    continue
                children.extend(_packs_in(entry.path))
        except OSError:
            pass

    # One pack in a .zip takes the name of the zip file, not the name of the
    # folder inside it.  A folder of several packs keeps the child names.
    fallback = fallback_name if len(children) == 1 else None
    for path, (title, media), child_name in children:
        try:
            found.append(_install_pack(media, title, fallback or child_name,
                                       support_dir, path))
        except ImportError_ as error:
            notes.append(f"{child_name}: {error}")
        except OSError as error:
            notes.append(f"{child_name}: {error.strerror or 'could not be copied'}")

    if found:
        return found

    pack = _detect_pack(folder)
    if pack:
        found.append(_install_pack(pack[1], pack[0], fallback_name, support_dir, folder))
        return found

    media = _find_media(folder)
    if not media:
        raise ImportError_("No video, picture or web page was found in this folder.")
    found.append(_install_pack(media, None, fallback_name, support_dir, folder))
    return found


def import_contents(paths: list[str], support_dir: str) -> tuple[list[WallpaperItem], list[str]]:
    """Install downloads and folders.  Returns the items and user-facing notes."""
    items: list[WallpaperItem] = []
    notes: list[str] = []

    for path in paths:
        name = os.path.basename(path.rstrip(os.sep))
        try:
            if os.path.isdir(path):
                items.extend(_install_folder(path, None, support_dir, notes))
            elif os.path.splitext(path)[1].lower() == ".zip":
                total = validate_zip(path)
                # The pack is unpacked and then copied, so it needs about
                # twice its size.  Refuse now, not halfway through.
                free = min(free_bytes(), free_bytes(support_dir))
                if free >= 0 and total * 2 + 32 * 1024 * 1024 > free:
                    raise ImportError_(
                        "Not enough free disk space. This pack needs about twice its size."
                    )
                temp = tempfile.mkdtemp(prefix="LiveMac-")
                try:
                    with zipfile.ZipFile(path) as archive:
                        archive.extractall(temp)
                    items.extend(
                        _install_folder(temp, os.path.splitext(name)[0], support_dir, notes)
                    )
                finally:
                    shutil.rmtree(temp, ignore_errors=True)
            elif supported(path):
                installed = copy_file(path, support_dir)
                items.append(
                    WallpaperItem(
                        name=os.path.splitext(os.path.basename(path))[0],
                        kind=kind_for(installed),
                        source=installed,
                    )
                )
            else:
                raise ImportError_(
                    "This format is not supported. Use a video, web page or picture wallpaper."
                )
        except ImportError_ as error:
            notes.append(f"{name}: {error}")
        except (OSError, zipfile.BadZipFile) as error:
            notes.append(f"{name}: {error}")

    return items, notes
