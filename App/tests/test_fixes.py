"""Checks for the fixes: a bad library file, login support and one-file import."""

from __future__ import annotations

import json
import os
import plistlib
import shutil
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from lively import library
from lively.models import WallpaperItem
from lively.store import WallpaperStore, default_support_dir


class FakeLogin:
    """A stand-in for LoginItem, so the test needs no macOS."""

    def __init__(self, supported: bool, enabled: bool = False) -> None:
        self.supported = supported
        self.enabled = enabled

    def is_supported(self) -> bool:
        return self.supported

    def is_enabled(self) -> bool:
        return self.enabled

    def set(self, enabled: bool) -> bool:
        self.enabled = enabled
        return True


class BrokenLibraryTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)

    def write(self, text: str) -> None:
        with open(os.path.join(self.dir.name, "library.json"), "w", encoding="utf-8") as handle:
            handle.write(text)

    def test_a_json_list_does_not_stop_the_app(self):
        self.write("[]")
        store = WallpaperStore(self.dir.name)
        self.assertEqual(len(store.items), 7)
        self.assertEqual(store.active_item.kind, "preset")

    def test_bad_items_are_skipped(self):
        self.write(json.dumps({"items": [
            "not a row",
            {"name": "x", "kind": "video", "source": ""},
            {"name": "good", "kind": "video", "source": "/tmp/a.mp4", "id": "A"},
        ]}))
        store = WallpaperStore(self.dir.name)
        sources = [row.source for row in store.items if not row.is_built_in]
        self.assertEqual(sources, ["/tmp/a.mp4"])

    def test_a_wrong_active_id_falls_back(self):
        self.write(json.dumps({"items": [], "activeID": "MISSING"}))
        store = WallpaperStore(self.dir.name)
        self.assertIsNotNone(store.active_id)


class MissingFileStartupTests(unittest.TestCase):
    """The app must show a wallpaper at startup, even when a file went away."""

    def write(self, folder: str, row: dict) -> None:
        with open(os.path.join(folder, "library.json"), "w", encoding="utf-8") as handle:
            json.dump(row, handle)

    def test_a_missing_active_file_falls_back_to_a_preset(self):
        with tempfile.TemporaryDirectory() as folder:
            self.write(folder, {"activeID": "G", "items": [
                {"name": "Gone", "kind": "video", "source": "/nope/gone.mp4", "id": "G"},
            ]})
            store = WallpaperStore(folder)
        self.assertEqual(store.active_item.kind, "preset")
        # It stays in the library, so the user can see it and remove it.
        self.assertTrue(any(row.id == "G" for row in store.items))

    def test_an_active_file_that_is_there_stays(self):
        with tempfile.TemporaryDirectory() as folder:
            media = os.path.join(folder, "clip.mp4")
            with open(media, "wb") as handle:
                handle.write(b"video")
            self.write(folder, {"activeID": "C", "items": [
                {"name": "Clip", "kind": "video", "source": media, "id": "C"},
            ]})
            store = WallpaperStore(folder)
        self.assertEqual(store.active_id, "C")


class DuplicateIdTests(unittest.TestCase):
    """Two rows with one id must become two cards that work."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        first = os.path.join(self.dir.name, "a.mp4")
        second = os.path.join(self.dir.name, "b.mp4")
        for path in (first, second):
            with open(path, "wb") as handle:
                handle.write(b"video")
        with open(os.path.join(self.dir.name, "library.json"), "w",
                  encoding="utf-8") as handle:
            json.dump({"activeID": "SAME", "items": [
                {"name": "a", "kind": "video", "source": first, "id": "SAME"},
                {"name": "b", "kind": "video", "source": second, "id": "SAME"},
            ]}, handle)
        self.store = WallpaperStore(self.dir.name)

    def test_each_row_gets_its_own_id(self):
        rows = [row for row in self.store.items if not row.is_built_in]
        self.assertEqual(len(rows), 2)
        self.assertNotEqual(rows[0].id, rows[1].id)
        # The first row keeps the old id, so the active choice still works.
        self.assertEqual(self.store.active_id, rows[0].id)

    def test_removing_one_card_keeps_the_other(self):
        rows = [row for row in self.store.items if not row.is_built_in]
        self.store.remove(rows[0])
        left = [row.name for row in self.store.items if not row.is_built_in]
        self.assertEqual(left, [rows[1].name])


class LoginSupportTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)

    def test_unsupported_login_disables_the_switch(self):
        store = WallpaperStore(self.dir.name, login_item=FakeLogin(False))
        self.assertTrue(store.login_unavailable)
        self.assertFalse(store.launch_at_login)

    def test_supported_login_reads_the_system(self):
        store = WallpaperStore(self.dir.name, login_item=FakeLogin(True, enabled=True))
        self.assertFalse(store.login_unavailable)
        self.assertTrue(store.launch_at_login)


class RemoveTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.store = WallpaperStore(self.dir.name)

    def test_remove_shows_the_neighbour(self):
        for name in ("one", "two", "three"):
            self.store.items.append(
                WallpaperItem(name=name, kind="video", source=f"/tmp/{name}.mp4")
            )
        a, b, c = self.store.items[-3:]
        self.store.active_id = b.id
        self.store.remove(b)
        self.assertEqual(self.store.active_id, c.id)


class ActivateTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)

    def test_a_broken_item_keeps_the_old_one(self):
        store = WallpaperStore(self.dir.name)
        good = store.active_id
        store.items.append(WallpaperItem(name="bad", kind="video", source="/nope.mp4"))
        store.on_apply = lambda item, options: False
        self.assertFalse(store.activate(store.items[-1]))
        self.assertEqual(store.active_id, good)

    def test_a_good_item_becomes_active(self):
        store = WallpaperStore(self.dir.name)
        store.on_apply = lambda item, options: True
        row = store.items[-1]
        self.assertTrue(store.activate(row))
        self.assertEqual(store.active_id, row.id)

    def test_a_second_click_asks_the_engine_again(self):
        # The engine can lose its window.  A second click must show it again.
        store = WallpaperStore(self.dir.name)
        calls = []
        store.on_apply = lambda item, options: calls.append(item.id) or True
        row = store.items[-1]
        store.active_id = row.id
        calls.clear()
        self.assertTrue(store.activate(row))
        self.assertEqual(calls, [row.id])


class SingleFileTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.support = os.path.join(self.dir.name, "support")
        os.makedirs(self.support)

    def make(self, name: str) -> str:
        path = os.path.join(self.dir.name, name)
        with open(path, "wb") as handle:
            handle.write(b"data")
        return path

    def test_a_chosen_file_is_copied(self):
        items, notes = library.import_contents([self.make("clip.mp4")], self.support)
        self.assertEqual(notes, [])
        self.assertEqual(len(items), 1)
        self.assertTrue(items[0].source.startswith(os.path.join(self.support, "Wallpapers")))
        self.assertEqual(items[0].kind, "video")

    def test_the_store_copies_a_file(self):
        path = self.make("photo.png")
        store = WallpaperStore(self.support)
        item = store.import_file(path)
        self.assertTrue(item.source.startswith(os.path.join(self.support, "Wallpapers")))
        self.assertEqual(item.kind, "image")
        self.assertEqual(store.active_id, item.id)

    def test_the_store_refuses_a_bad_file(self):
        with self.assertRaises(ValueError):
            WallpaperStore(self.support).import_file(self.make("notes.txt"))


class FailedShowTests(unittest.TestCase):
    """A wallpaper that cannot be shown leaves the library clean."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.store = WallpaperStore(self.dir.name)
        self.store.on_apply = lambda item, options: False

    def test_a_file_that_cannot_be_shown_is_not_added(self):
        path = os.path.join(self.dir.name, "clip.mp4")
        with open(path, "wb") as handle:
            handle.write(b"not a video")
        before = list(self.store.items)
        active = self.store.active_id
        with self.assertRaises(ValueError):
            self.store.import_file(path)
        self.assertEqual([row.id for row in self.store.items], [row.id for row in before])
        self.assertEqual(self.store.active_id, active)
        copies = os.path.join(self.dir.name, "Wallpapers")
        if os.path.isdir(copies):
            self.assertEqual(os.listdir(copies), [])

    def test_a_web_page_that_cannot_be_shown_is_not_added(self):
        active = self.store.active_id
        error = self.store.add_web_wallpaper("https://example.com")
        self.assertIsNotNone(error)
        self.assertEqual(self.store.active_id, active)
        self.assertFalse(any(row.is_remote for row in self.store.items))

    def test_removing_an_unknown_item_does_not_fail(self):
        row = WallpaperItem(name="gone", kind="video", source="/tmp/gone.mp4")
        self.store.items.append(row)
        self.store.remove(row)
        self.store.remove(row)
        self.assertIsNotNone(self.store.active_item)


class PackFileCountTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.support = os.path.join(self.dir.name, "support")
        os.makedirs(self.support)

    def test_a_folder_with_too_many_files_is_refused(self):
        old = library.MAX_PACK_FILES
        library.MAX_PACK_FILES = 2
        self.addCleanup(setattr, library, "MAX_PACK_FILES", old)

        pack = os.path.join(self.dir.name, "many")
        os.makedirs(pack)
        for name in ("a.mp4", "b.txt", "c.txt"):
            with open(os.path.join(pack, name), "wb") as handle:
                handle.write(b"x")

        items, notes = library.import_contents([pack], self.support)
        self.assertEqual(items, [])
        self.assertIn("too many files", notes[0])
        leftovers = os.path.join(self.support, "Wallpapers")
        if os.path.isdir(leftovers):
            self.assertEqual(os.listdir(leftovers), [])


class SaverInstallTests(unittest.TestCase):
    """A broken leftover saver must not block a new install."""

    def setUp(self):
        from lively import lockscreen

        self.lockscreen = lockscreen
        self.home = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.home, True)

        resources = os.path.join(self.home, "resources")
        bundled = os.path.join(resources, "LiveMac.saver")
        os.makedirs(os.path.join(bundled, "Contents"))
        with open(os.path.join(bundled, "Contents", "Info.plist"), "wb") as handle:
            plistlib.dump({"CFBundleIdentifier": lockscreen.SAVER_ID}, handle)

        self.target = os.path.join(
            self.home, "Library", "Screen Savers", "LiveMac.saver"
        )
        environment = mock.patch.dict(os.environ, {
            "HOME": self.home,
            "LIVEMAC_RESOURCES": resources,
        })
        environment.start()
        self.addCleanup(environment.stop)
        # codesign exists only on macOS.
        signature = mock.patch.object(lockscreen, "_sign", lambda saver: None)
        signature.start()
        self.addCleanup(signature.stop)

    def test_a_broken_leftover_is_replaced(self):
        os.makedirs(self.target)          # no Contents, no Info.plist
        self.assertIsNone(self.lockscreen.install(self.home))
        self.assertTrue(self.lockscreen.is_installed())

    def test_a_plain_file_with_our_name_is_refused(self):
        os.makedirs(os.path.dirname(self.target))
        open(self.target, "wb").close()
        self.assertIsNotNone(self.lockscreen.install(self.home))
        self.assertFalse(self.lockscreen.is_installed())

    def test_another_apps_saver_is_refused(self):
        os.makedirs(os.path.join(self.target, "Contents"))
        with open(os.path.join(self.target, "Contents", "Info.plist"), "wb") as handle:
            plistlib.dump({"CFBundleIdentifier": "com.other.saver"}, handle)
        self.assertIsNotNone(self.lockscreen.install(self.home))
        self.assertEqual(self.lockscreen._identifier(self.target), "com.other.saver")


class ItemRowTests(unittest.TestCase):
    def test_wrong_values_do_not_become_the_text_none(self):
        item = WallpaperItem.from_json({"name": None, "kind": 5, "source": None})
        self.assertEqual(item.name, "Wallpaper")
        self.assertEqual(item.kind, "image")
        self.assertEqual(item.source, "")


class NestedPackTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.support = os.path.join(self.dir.name, "support")
        os.makedirs(self.support)

    def test_a_media_file_in_a_subfolder_keeps_the_pack_files(self):
        import zipfile

        path = os.path.join(self.dir.name, "nested.zip")
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr("pack/project.json", b'{"title": "Nested", "file": "sub/page.html"}')
            archive.writestr("pack/sub/page.html", b"<html></html>")
            archive.writestr("pack/assets/style.css", b"body{}")

        items, notes = library.import_contents([path], self.support)
        self.assertEqual(notes, [])
        self.assertEqual(len(items), 1)
        self.assertTrue(items[0].source.endswith(os.path.join("sub", "page.html")))
        # The copy holds the whole pack, so ../assets still works for the page.
        pack = os.path.dirname(os.path.dirname(items[0].source))
        self.assertTrue(os.path.exists(os.path.join(pack, "assets", "style.css")))


class DataFolderTests(unittest.TestCase):
    """The name changed to LiveMac, but an old folder must keep its work."""

    def setUp(self):
        self.home = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.home, True)
        self.env = {
            "HOME": self.home,
            "LIVEMAC_SUPPORT_DIR": "",
            "LIVELY_SUPPORT_DIR": "",
        }

    def test_the_new_folder_is_used(self):
        with mock.patch.dict(os.environ, self.env):
            folder = default_support_dir()
        self.assertEqual(
            folder,
            os.path.join(self.home, "Library", "Application Support", "LiveMac"),
        )

    def test_an_old_folder_keeps_its_library(self):
        old = os.path.join(
            self.home, "Library", "Application Support", "LivelyMac"
        )
        os.makedirs(old)
        with mock.patch.dict(os.environ, self.env):
            self.assertEqual(default_support_dir(), old)


class SpecialFileTests(unittest.TestCase):
    """A pack must not block the import with a pipe or a device file."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.support = os.path.join(self.dir.name, "support")
        os.makedirs(self.support)

    @unittest.skipUnless(hasattr(os, "mkfifo"), "needs os.mkfifo")
    def test_a_pipe_is_not_imported(self):
        pack = os.path.join(self.dir.name, "pack")
        os.makedirs(pack)
        os.mkfifo(os.path.join(pack, "pipe.mp4"))
        items, notes = library.import_contents([pack], self.support)
        self.assertEqual(items, [])
        self.assertIn("No video", notes[0])


class DotFolderPackTests(unittest.TestCase):
    """A manifest must not pick a file that the copy will skip."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.support = os.path.join(self.dir.name, "support")
        os.makedirs(self.support)

    def test_a_dot_folder_media_file_is_not_chosen(self):
        import zipfile

        path = os.path.join(self.dir.name, "dots.zip")
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr("pack/project.json", b'{"file": ".hidden/clip.mp4"}')
            archive.writestr("pack/.hidden/clip.mp4", b"video")
            archive.writestr("pack/poster.png", b"png")

        items, notes = library.import_contents([path], self.support)
        self.assertEqual(notes, [])
        self.assertEqual(len(items), 1)
        # The hidden clip was skipped, so the picture is used instead.
        self.assertEqual(items[0].kind, "image")
        self.assertTrue(items[0].source.endswith("poster.png"))


class LivelyParityTests(unittest.TestCase):
    """The options that the macOS app copies from Lively."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.store = WallpaperStore(self.dir.name)

    def test_span_and_fullscreen_settings_round_trip(self):
        self.store.set_setting("span", True)
        self.store.set_setting("pause_fullscreen", False)
        again = WallpaperStore(self.dir.name)
        self.assertTrue(again.span)
        self.assertFalse(again.pause_fullscreen)

    def test_a_missing_login_item_turns_the_switch_off(self):
        self.store.set_setting("launch_at_login", True)
        self.assertFalse(self.store.launch_at_login)
        self.assertTrue(self.store.login_unavailable)

    def test_an_import_that_cannot_be_shown_is_not_kept(self):
        self.store.on_apply = lambda item, options: False
        before = [row.id for row in self.store.items]
        kept = self.store.add_imported([
            WallpaperItem(name="bad", kind="video", source="/nope.mp4")
        ])
        self.assertEqual([row.id for row in self.store.items], before)
        # The message to the user must not count the dropped item.
        self.assertEqual(kept, 0)

    def test_the_count_is_the_items_that_stay(self):
        self.store.on_apply = lambda item, options: True
        kept = self.store.add_imported([
            WallpaperItem(name="one", kind="video", source="/tmp/one.mp4"),
            WallpaperItem(name="two", kind="video", source="/tmp/two.mp4"),
        ])
        self.assertEqual(kept, 2)
        self.assertEqual(self.store.active_item.name, "one")


if __name__ == "__main__":
    unittest.main(verbosity=2)
