"""Checks for the screen saver installer.

`lockscreen.py` uses only the standard library, so these tests run on Linux.
`codesign` does not exist there; the installer ignores that.
"""

from __future__ import annotations

import os
import plistlib
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "App"))

from lively import lockscreen  # noqa: E402


class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.home = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.home, True)

        self.support = os.path.join(self.home, "Support")
        os.makedirs(self.support)
        with open(os.path.join(self.support, "library.json"), "w", encoding="utf-8") as handle:
            handle.write('{"items": [], "activeID": null}')

        # A stand-in for the saver inside the app bundle.
        self.resources = os.path.join(self.home, "Resources")
        self.source = os.path.join(self.resources, lockscreen.SAVER_NAME)
        os.makedirs(os.path.join(self.source, "Contents", "Resources"))
        with open(os.path.join(self.source, "Contents", "Info.plist"), "wb") as handle:
            plistlib.dump({"CFBundleIdentifier": lockscreen.SAVER_ID}, handle)

        self.env = mock.patch.dict(os.environ, {
            "HOME": self.home,
            "LIVEMAC_RESOURCES": self.resources,
        })
        self.env.start()
        self.addCleanup(self.env.stop)

    def target(self) -> str:
        return lockscreen.saver_folder()

    def write_identifier(self, folder: str, identifier: str) -> None:
        os.makedirs(os.path.join(folder, "Contents"), exist_ok=True)
        with open(os.path.join(folder, "Contents", "Info.plist"), "wb") as handle:
            plistlib.dump({"CFBundleIdentifier": identifier}, handle)

    def test_install_copies_the_saver_and_the_library(self):
        self.assertIsNone(lockscreen.install(self.support))
        self.assertTrue(lockscreen.is_installed())
        copied = os.path.join(self.target(), "Contents", "Resources", "library.json")
        self.assertTrue(os.path.exists(copied))

    def test_a_second_install_updates_it(self):
        self.assertIsNone(lockscreen.install(self.support))
        self.assertIsNone(lockscreen.install(self.support))
        self.assertTrue(lockscreen.is_installed())

    def test_a_foreign_saver_is_not_overwritten(self):
        self.write_identifier(self.target(), "com.example.other")
        error = lockscreen.install(self.support)
        self.assertIsNotNone(error)
        self.assertEqual(
            lockscreen._identifier(self.target()), "com.example.other"
        )

    def test_a_missing_bundle_gives_a_message(self):
        shutil.rmtree(self.source)
        error = lockscreen.install(self.support)
        self.assertIn("Run Scripts/build.sh", error)


if __name__ == "__main__":
    unittest.main(verbosity=2)
