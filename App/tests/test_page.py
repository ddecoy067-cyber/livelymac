"""Checks that the page and the Python side still agree.

These need no macOS and no browser, so they run on Linux.  They catch the
broken-button class of bug: a page id that was renamed or removed, a command
that Python does not handle, or a setting name that the store refuses.
"""

from __future__ import annotations

import os
import re
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "App"))

from lively.store import WallpaperStore  # noqa: E402


class PageTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.html = (ROOT / "App" / "ui" / "index.html").read_text(encoding="utf-8")
        cls.js = (ROOT / "App" / "ui" / "app.js").read_text(encoding="utf-8")
        cls.ui = (ROOT / "App" / "lively" / "ui.py").read_text(encoding="utf-8")
        cls.store = (ROOT / "App" / "lively" / "store.py").read_text(encoding="utf-8")

    def ids(self, text: str) -> set[str]:
        return set(re.findall(r'\bid="([^"]+)"', text))

    def test_every_id_the_page_looks_up_exists(self):
        used = set(re.findall(r'\$\("([A-Za-z0-9_-]+)"\)', self.js))
        used |= set(re.findall(r'getElementById\("([A-Za-z0-9_-]+)"\)', self.js))
        # The toast helper creates its own nodes; it has no id.
        missing = sorted(used - self.ids(self.html))
        self.assertEqual(missing, [], "the page looks up ids that are not in index.html")

    def test_every_command_has_a_handler(self):
        sent = set(re.findall(r'cmd:\s*"([A-Za-z]+)"', self.js))
        handled = set(re.findall(r'command == "([A-Za-z]+)"', self.ui))
        self.assertIn("ready", sent)
        self.assertEqual(sorted(sent - handled), [], "the page sends commands that Python ignores")

    def test_every_setting_name_is_known(self):
        sent = set(re.findall(
            r'cmd:\s*"setting",\s*name:\s*"([a-z_]+)"', self.js, re.S
        ))
        self.assertTrue(sent)
        self.assertEqual(sorted(sent - set(WallpaperStore.SETTING_NAMES)), [])

    def test_the_page_has_one_message_handler_name(self):
        self.assertIn('messageHandlers.lively', self.js)
        self.assertIn('"lively"', self.ui)


if __name__ == "__main__":
    unittest.main(verbosity=2)
