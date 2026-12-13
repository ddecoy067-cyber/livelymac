"""Entry point: the menu bar, the library window and the wallpaper engine."""

from __future__ import annotations

import sys

# AppKit and PyObjC exist only on macOS.  Say so, do not show a traceback.
if sys.platform != "darwin":
    raise SystemExit("LiveMac needs macOS 13 or later. It cannot run on Linux or Windows.")

import objc
from AppKit import (
    NSApplication,
    NSApplicationActivationPolicyRegular,
    NSMenu,
    NSMenuItem,
)
from Foundation import NSObject

from .engine import WallpaperEngine
from .login import LoginItem
from .store import WallpaperStore
from .ui import LibraryUI


class AppDelegate(NSObject):
    """The app delegate.  It must be an NSObject to receive the selectors."""

    def applicationDidFinishLaunching_(self, notification):
        self.engine = WallpaperEngine()
        self.engine.start()

        self.store = WallpaperStore(login_item=LoginItem)
        self.store.on_apply = self.engine.apply
        self.store.on_clear = self.engine.clear
        self.ui = LibraryUI(self.store, self.engine)
        self.ui.show()
        self.store.apply()

    def applicationShouldTerminateAfterLastWindowClosed_(self, application):
        return False

    def applicationShouldHandleReopen_hasVisibleWindows_(self, application, visible):
        # A click on the Dock icon brings the closed library window back.
        self.ui.show()
        return True

    def applicationSupportsSecureRestorableState_(self, application):
        return True

    def showLibrary_(self, sender):
        self.ui.show()

    def nextWallpaper_(self, sender):
        self.store.cycle_next()

    def togglePause_(self, sender):
        self.store.set_setting("paused", not self.store.paused)



def _item(menu, title, action, key, target=None):
    row = NSMenuItem.alloc().initWithTitle_action_keyEquivalent_(title, action, key)
    if target is not None:
        row.setTarget_(target)
    menu.addItem_(row)
    return row


def build_menu(delegate) -> None:
    bar = NSMenu.alloc().init()
    application = NSApplication.sharedApplication()

    app_row = NSMenuItem.alloc().init()
    bar.addItem_(app_row)
    app_menu = NSMenu.alloc().init()
    app_row.setSubmenu_(app_menu)
    _item(app_menu, "About LiveMac", "orderFrontStandardAboutPanel:", "")
    app_menu.addItem_(NSMenuItem.separatorItem())
    _item(app_menu, "Hide LiveMac", "hide:", "h")
    _item(app_menu, "Quit LiveMac", "terminate:", "q")

    # Without an Edit menu, Cmd+V does not paste into the web address field.
    edit_row = NSMenuItem.alloc().init()
    bar.addItem_(edit_row)
    edit_menu = NSMenu.alloc().init()
    edit_row.setSubmenu_(edit_menu)
    _item(edit_menu, "Undo", "undo:", "z")
    _item(edit_menu, "Redo", "redo:", "Z")
    edit_menu.addItem_(NSMenuItem.separatorItem())
    _item(edit_menu, "Cut", "cut:", "x")
    _item(edit_menu, "Copy", "copy:", "c")
    _item(edit_menu, "Paste", "paste:", "v")
    _item(edit_menu, "Select All", "selectAll:", "a")

    wallpaper_row = NSMenuItem.alloc().init()
    bar.addItem_(wallpaper_row)
    wallpaper_menu = NSMenu.alloc().init()
    wallpaper_row.setSubmenu_(wallpaper_menu)
    _item(wallpaper_menu, "Show Library", "showLibrary:", "l", delegate)
    _item(wallpaper_menu, "Next Wallpaper", "nextWallpaper:", "]", delegate)
    _item(wallpaper_menu, "Pause or Resume", "togglePause:", "p", delegate)

    window_row = NSMenuItem.alloc().init()
    bar.addItem_(window_row)
    window_menu = NSMenu.alloc().init()
    window_row.setSubmenu_(window_menu)
    _item(window_menu, "Minimize", "performMiniaturize:", "m")
    _item(window_menu, "Close", "performClose:", "w")
    application.setWindowsMenu_(window_menu)

    application.setMainMenu_(bar)


def main() -> int:
    application = NSApplication.sharedApplication()
    application.setActivationPolicy_(NSApplicationActivationPolicyRegular)

    delegate = AppDelegate.alloc().init()
    application.setDelegate_(delegate)
    build_menu(delegate)

    application.run()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
