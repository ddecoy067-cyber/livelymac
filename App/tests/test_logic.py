"""Checks for the parts that need no macOS frameworks."""

from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
import zipfile

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from lively import library
from lively.models import WallpaperItem, kind_for, preset_items
from lively.store import WallpaperStore


class StoreTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.store = WallpaperStore(self.dir.name)

    def test_presets_are_loaded_and_saved(self):
        self.assertEqual(len(self.store.items), 7)
        self.assertEqual(self.store.active_item.kind, "preset")
        with open(self.store.library_path, encoding="utf-8") as handle:
            row = json.load(handle)
        self.assertEqual(row["activeID"], self.store.active_id)
        self.assertTrue(row["clickThrough"])

    def test_settings_round_trip(self):
        self.store.set_setting("fit", "fit")
        self.store.set_setting("mute_video", False)
        again = WallpaperStore(self.dir.name)
        self.assertEqual(again.fit, "fit")
        self.assertFalse(again.mute_video)
        self.assertEqual(again.active_id, self.store.active_id)

    def test_remove_only_deletes_the_copy(self):
        media = os.path.join(self.dir.name, "Wallpapers", "pack", "clip.mp4")
        os.makedirs(os.path.dirname(media))
        open(media, "wb").close()
        item = WallpaperItem(name="x", kind="video", source=media)
        self.store.items.append(item)
        self.store.save()

        outside = os.path.join(self.dir.name, "keep.mp4")
        open(outside, "wb").close()
        self.store.remove_cached_files(WallpaperItem(name="y", kind="video", source=outside))
        self.assertTrue(os.path.exists(outside), "a user file must never be deleted")

        self.store.remove_cached_files(item)
        self.assertFalse(os.path.exists(os.path.dirname(media)))

    def test_web_address_is_checked(self):
        for bad in ("file:///etc/passwd", "javascript:alert(1)", "example.com",
                    "https://", "http://example.com", "https://localhost:8080/",
                    "https://127.0.0.1/", "https://[::1]/", "https://router.local/",
                    "https://192.168.1.1/", "https://example.com:99999/",
                    "https://example.com:0/", "https://example.com:abc/",
                    "https://127.1/", "https://2130706433/", "https://10.1/"):
            self.assertIsNotNone(self.store.add_web_wallpaper(bad), bad)
        self.assertIsNone(self.store.add_web_wallpaper("https://example.com/wall"))
        self.assertEqual(self.store.active_item.kind, "web")
        # The name shows the page, not just the site.
        self.assertEqual(self.store.active_item.name, "example.com/wall")

    def test_the_same_web_page_is_added_once(self):
        for _ in range(2):
            self.assertIsNone(self.store.add_web_wallpaper("https://example.com/wall"))
        pages = [row for row in self.store.items if row.is_remote]
        self.assertEqual(len(pages), 1)
        self.assertEqual(self.store.active_id, pages[0].id)

    def test_two_pages_on_one_site_are_two_cards(self):
        self.assertIsNone(self.store.add_web_wallpaper("https://example.com/one"))
        self.assertIsNone(self.store.add_web_wallpaper("https://example.com/two"))
        pages = sorted(row.name for row in self.store.items if row.is_remote)
        self.assertEqual(pages, ["example.com/one", "example.com/two"])


class ImporterTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.support = os.path.join(self.dir.name, "support")
        os.makedirs(self.support)

    def make_zip(self, name: str, files: dict[str, bytes]) -> str:
        path = os.path.join(self.dir.name, name)
        with zipfile.ZipFile(path, "w") as archive:
            for entry, data in files.items():
                archive.writestr(entry, data)
        return path

    def test_good_pack_is_installed(self):
        path = self.make_zip("good.zip", {
            "pack/project.json": b'{"title": "Sea", "file": "sea.mp4"}',
            "pack/sea.mp4": b"video",
        })
        items, notes = library.import_contents([path], self.support)
        self.assertEqual(notes, [])
        self.assertEqual(len(items), 1)
        self.assertEqual(items[0].name, "Sea")
        self.assertEqual(items[0].kind, "video")
        self.assertTrue(os.path.exists(items[0].source))
        self.assertTrue(items[0].source.startswith(os.path.join(self.support, "Wallpapers")))

    def test_path_traversal_zip_is_refused(self):
        path = self.make_zip("bad.zip", {"../evil.mp4": b"x"})
        items, notes = library.import_contents([path], self.support)
        self.assertEqual(items, [])
        self.assertIn("unsafe path", notes[0])

    def test_zip_with_link_is_refused(self):
        path = os.path.join(self.dir.name, "link.zip")
        with zipfile.ZipFile(path, "w") as archive:
            info = zipfile.ZipInfo("pack/link")
            info.external_attr = 0o120777 << 16
            archive.writestr(info, "/etc/passwd")
        items, notes = library.import_contents([path], self.support)
        self.assertEqual(items, [])
        self.assertIn("link", notes[0])

    def test_manifest_cannot_leave_the_pack(self):
        path = self.make_zip("escape.zip", {
            "pack/project.json": b'{"title": "Bad", "file": "../../../etc/passwd"}',
            "pack/ok.png": b"png",
        })
        items, notes = library.import_contents([path], self.support)
        # The manifest path is refused, so the picture is used instead.
        self.assertEqual(len(items), 1)
        self.assertEqual(items[0].kind, "image")
        self.assertEqual(notes, [])

    def test_folder_pack_does_not_follow_links(self):
        outside = os.path.join(self.dir.name, "secret.mp4")
        with open(outside, "wb") as handle:
            handle.write(b"private")

        pack = os.path.join(self.dir.name, "pack")
        os.makedirs(os.path.join(pack, "assets"))
        with open(os.path.join(pack, "clip.mp4"), "wb") as handle:
            handle.write(b"video")
        os.symlink(outside, os.path.join(pack, "assets", "secret.mp4"))

        items, notes = library.import_contents([pack], self.support)
        self.assertEqual(notes, [])
        self.assertEqual(len(items), 1)
        copied = os.path.dirname(items[0].source)
        self.assertFalse(os.path.exists(os.path.join(copied, "assets", "secret.mp4")))

    def test_folder_pack_skips_linked_folder(self):
        outside = os.path.join(self.dir.name, "private")
        os.makedirs(outside)
        with open(os.path.join(outside, "id_rsa"), "wb") as handle:
            handle.write(b"key")

        pack = os.path.join(self.dir.name, "pack2")
        os.makedirs(pack)
        with open(os.path.join(pack, "clip.mp4"), "wb") as handle:
            handle.write(b"video")
        os.symlink(outside, os.path.join(pack, "assets"))

        items, notes = library.import_contents([pack], self.support)
        self.assertEqual(notes, [])
        self.assertEqual(len(items), 1)
        copied = os.path.dirname(items[0].source)
        self.assertFalse(os.path.exists(os.path.join(copied, "assets")))

    def test_folder_size_cap(self):
        old = library.MAX_PACK_BYTES
        library.MAX_PACK_BYTES = 3
        self.addCleanup(setattr, library, "MAX_PACK_BYTES", old)

        pack = os.path.join(self.dir.name, "big")
        os.makedirs(pack)
        with open(os.path.join(pack, "a.mp4"), "wb") as handle:
            handle.write(b"more than three bytes")

        items, notes = library.import_contents([pack], self.support)
        self.assertEqual(items, [])
        self.assertIn("4 GB", notes[0])
        leftovers = os.path.join(self.support, "Wallpapers")
        if os.path.isdir(leftovers):
            self.assertEqual(os.listdir(leftovers), [], "a refused pack leaves no copy")

    def test_zip_ratio_is_refused(self):
        path = os.path.join(self.dir.name, "bomb.zip")
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
            archive.writestr("pack/a.mp4", b"\0" * (1024 * 1024))
        items, notes = library.import_contents([path], self.support)
        self.assertEqual(items, [])
        self.assertIn("expands too much", notes[0])

    def test_confined_paths(self):
        self.assertIsNone(library.confined("../x.mp4", self.dir.name))
        self.assertIsNone(library.confined("/etc/passwd", self.dir.name))
        self.assertIsNotNone(library.confined("inside.mp4", self.dir.name))

    def test_missing_media_gives_a_note(self):
        folder = os.path.join(self.dir.name, "empty")
        os.makedirs(folder)
        items, notes = library.import_contents([folder], self.support)
        self.assertEqual(items, [])
        self.assertIn("No video", notes[0])

    def test_size_cap(self):
        old = library.MAX_PACK_BYTES
        library.MAX_PACK_BYTES = 1
        self.addCleanup(setattr, library, "MAX_PACK_BYTES", old)
        path = self.make_zip("big.zip", {"pack/a.mp4": b"x" * 10})
        items, notes = library.import_contents([path], self.support)
        self.assertEqual(items, [])
        self.assertIn("4 GB", notes[0])


class PackNameTests(unittest.TestCase):
    """A pack must get a name the user can read."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.support = os.path.join(self.dir.name, "support")
        os.makedirs(self.support)

    def test_one_pack_in_a_zip_takes_the_zip_name(self):
        path = os.path.join(self.dir.name, "Sea Wallpaper.zip")
        with zipfile.ZipFile(path, "w") as archive:
            # No manifest, and the folder inside has a dull name.
            archive.writestr("pack/clip.mp4", b"video")
        items, notes = library.import_contents([path], self.support)
        self.assertEqual(notes, [])
        self.assertEqual(len(items), 1)
        self.assertEqual(items[0].name, "Sea Wallpaper")

    def test_two_packs_in_a_zip_keep_their_folder_names(self):
        path = os.path.join(self.dir.name, "Two.zip")
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr("pack/Sun/project.json",
                             b'{"title": "Sun", "file": "sun.mp4"}')
            archive.writestr("pack/Sun/sun.mp4", b"video")
            archive.writestr("pack/Moon/project.json",
                             b'{"title": "Moon", "file": "moon.mp4"}')
            archive.writestr("pack/Moon/moon.mp4", b"video")
        items, notes = library.import_contents([path], self.support)
        self.assertEqual(notes, [])
        self.assertEqual(sorted(row.name for row in items), ["Moon", "Sun"])


class ReadRootTests(unittest.TestCase):
    """A page inside a pack may read the files at the pack root."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.pack = os.path.join(self.dir.name, "pack")
        os.makedirs(os.path.join(self.pack, "sub"))

    def test_a_page_in_a_subfolder_uses_the_pack_root(self):
        with open(os.path.join(self.pack, "project.json"), "w", encoding="utf-8") as handle:
            handle.write("{}")
        page = os.path.join(self.pack, "sub", "page.html")
        open(page, "wb").close()
        self.assertEqual(library.read_root(page), self.pack)

    def test_a_page_without_a_manifest_keeps_its_folder(self):
        page = os.path.join(self.pack, "sub", "page.html")
        open(page, "wb").close()
        self.assertEqual(library.read_root(page), os.path.dirname(page))

    def test_the_highest_manifest_is_the_root(self):
        for folder in (self.pack, os.path.join(self.pack, "sub")):
            with open(os.path.join(folder, "project.json"), "w", encoding="utf-8") as handle:
                handle.write("{}")
        page = os.path.join(self.pack, "sub", "page.html")
        open(page, "wb").close()
        self.assertEqual(library.read_root(page), self.pack)


class CatalogueTests(unittest.TestCase):
    HOSTS = (
        "livelywallpaper.net", "wallpaperengine.space", "wallpaperengine.io",
        "steamcommunity.com", "steampowered.com",
    )

    def test_every_link_is_https_on_a_known_host(self):
        from urllib.parse import urlsplit

        for row in library.CATALOGUES:
            urls = [row["browse"]] + [url for _title, url in row["links"]]
            for url in urls:
                parts = urlsplit(url)
                self.assertEqual(parts.scheme, "https", url)
                self.assertTrue(
                    any(parts.hostname == host or parts.hostname.endswith("." + host)
                        for host in self.HOSTS),
                    url,
                )


class ModelTests(unittest.TestCase):
    def test_kind_for(self):
        self.assertEqual(kind_for("a.MP4"), "video")
        self.assertEqual(kind_for("a.html"), "web")
        self.assertEqual(kind_for("a.webp"), "image")
        self.assertEqual(kind_for("https://example.com"), "web")
        self.assertEqual(kind_for("a.unknown"), "web")

    def test_presets(self):
        rows = preset_items()
        self.assertEqual(len(rows), 7)
        self.assertTrue(all(row.kind == "preset" and row.is_built_in for row in rows))


if __name__ == "__main__":
    unittest.main(verbosity=2)
