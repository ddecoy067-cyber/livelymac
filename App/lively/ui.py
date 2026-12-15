"""The library window: a web view for the interface, Python for the actions.

The page is local.  It talks to Python through one script message handler and
receives fresh state back.  No network page runs in this window.
"""

from __future__ import annotations

import base64
import json
import os
import threading
from urllib.parse import urlsplit

import objc
from AppKit import (
    NSApp,
    NSBackingStoreBuffered,
    NSBitmapImageFileTypeJPEG,
    NSBitmapImageRep,
    NSImage,
    NSImageCompressionFactor,
    NSMakeRect,
    NSMakeSize,
    NSOpenPanel,
    NSWindow,
    NSWindowStyleMaskClosable,
    NSWindowStyleMaskMiniaturizable,
    NSWindowStyleMaskResizable,
    NSWindowStyleMaskTitled,
    NSWorkspace,
)
from AVFoundation import AVAsset, AVAssetImageGenerator
from CoreMedia import CMTimeMake
from Foundation import NSObject, NSURL
from PyObjCTools import AppHelper
from WebKit import WKWebView, WKWebViewConfiguration

from . import library, lockscreen
from .models import FIT_LABELS, PRESETS

try:                                   # ImageIO makes small pictures cheap
    from Quartz import (
        CGImageSourceCreateThumbnailAtIndex,
        CGImageSourceCreateWithURL,
        kCGImageSourceCreateThumbnailFromImageAlways,
        kCGImageSourceThumbnailMaxPixelSize,
    )
except ImportError:                    # an old PyObjC without ImageIO
    CGImageSourceCreateThumbnailAtIndex = None
    CGImageSourceCreateWithURL = None

THUMB_MAX = 480                        # pixels of the long side of a preview
THUMBS_PER_MESSAGE = 1                 # one decode per turn keeps the window live

ALLOWED_LINK_HOSTS = (
    "livelywallpaper.net",
    "wallpaperengine.space",
    "wallpaperengine.io",
    "steamcommunity.com",
    "steampowered.com",
)


class Bridge(NSObject):
    """Receives the page messages and the load event."""

    def initWithUI_(self, ui):
        self = objc.super(Bridge, self).init()
        self._ui = ui
        return self

    def userContentController_didReceiveScriptMessage_(self, controller, message):
        try:
            body = message.body()
        except Exception:
            return
        if isinstance(body, dict):
            self._ui.handle(dict(body))

    def webView_didFinishNavigation_(self, web_view, navigation):
        self._ui.page_loaded()

    def webView_decidePolicyForNavigationAction_decisionHandler_(
        self, web_view, navigation_action, decision_handler
    ):
        # Keep the library page local.  A remote page would receive the
        # message handler and could send commands.
        request = navigation_action.request()
        url = request.URL() if request is not None else None
        decision_handler(1 if self._ui.allow_navigation(url) else 0)

    def webView_webContentProcessDidTerminate_(self, web_view, _extra=None):
        # A crashed page would leave an empty window.  Load it again.
        # PyObjC reads this selector as "webView:webContentProcessDidTerminate:"
        # and asks for two arguments.  The system sends one, so the last one is
        # optional.
        self._ui.reload_page()


class LibraryUI:
    """The library window: the page, the bridge and the file panels."""

    def __init__(self, store, engine) -> None:
        self.store = store
        self.engine = engine
        self.thumbnails: dict[str, str | None] = {}
        self.sent_thumbs: set[str] = set()
        self.failed_thumbs: set[str] = set()
        self.importing = False
        self.installing_saver = False
        self.page_ready = False
        self.pending_toast: str | None = None
        self._key_cache: dict[str, str | None] | None = None
        self._pump_scheduled = False

        configuration = WKWebViewConfiguration.alloc().init()
        self.bridge = Bridge.alloc().initWithUI_(self)
        configuration.userContentController().addScriptMessageHandler_name_(
            self.bridge, "lively"
        )

        style = (
            NSWindowStyleMaskTitled
            | NSWindowStyleMaskClosable
            | NSWindowStyleMaskMiniaturizable
            | NSWindowStyleMaskResizable
        )
        window = NSWindow.alloc().initWithContentRect_styleMask_backing_defer_(
            NSMakeRect(0, 0, 1040, 760), style, NSBackingStoreBuffered, False
        )
        window.setTitle_("LiveMac")
        window.setReleasedWhenClosed_(False)

        self.web = WKWebView.alloc().initWithFrame_configuration_(
            window.contentLayoutRect(), configuration
        )
        self.web.setNavigationDelegate_(self.bridge)
        self.web.setAutoresizingMask_(18)      # width and height sizable
        window.setContentView_(self.web)
        window.center()
        # The page needs room: two columns of cards and room for the footer.
        window.setContentMinSize_(NSMakeSize(720, 520))
        # The window comes back at the size the user left it.
        window.setFrameAutosaveName_("LivelyLibraryWindow")
        self.window = window
        self.engine.on_error = self.toast

        page = os.path.join(
            os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "ui", "index.html"
        )
        self.page_root = os.path.dirname(page)
        url = NSURL.fileURLWithPath_(page)
        self.web.loadFileURL_allowingReadAccessToURL_(
            url, url.URLByDeletingLastPathComponent()
        )

    # ---------------------------------------------------------- window
    def show(self) -> None:
        self.window.makeKeyAndOrderFront_(None)
        NSApp.activateIgnoringOtherApps_(True)
        self.send_state()

    def reload_page(self) -> None:
        """Load the page again after its web process stopped."""
        # Nothing is listening until the new page is ready, so send every
        # preview again.  This also recovers the ones a crash lost.
        self.page_ready = False
        self.sent_thumbs.clear()
        self.failed_thumbs.clear()
        self.web.reload()

    def page_loaded(self) -> None:
        """The page can take messages again."""
        if not self.page_ready:
            # A fresh page holds no previews, so send them again.
            self.sent_thumbs.clear()
        self.page_ready = True
        if self.pending_toast:
            text, self.pending_toast = self.pending_toast, None
            self.toast(text)
        self.send_state()

    def allow_navigation(self, url) -> bool:
        """True only for a file inside the page folder."""
        try:
            if url is None or not url.isFileURL():
                return False
            path = os.path.realpath(url.path() or "")
            root = os.path.realpath(self.page_root)
            return path == root or path.startswith(root + os.sep)
        except Exception:
            return False

    # ---------------------------------------------------------- messages
    def handle(self, body: dict) -> None:
        """Run one page command.  A failure becomes a message, not a crash."""
        try:
            self._run(body)
        except Exception as error:
            print(f"LiveMac: {error}")
            self.toast("That action did not finish. Please try again.")

    def _run(self, body: dict) -> None:
        command = body.get("cmd")

        if command == "ready":
            self.page_loaded()
        elif command == "activate":
            item = self.find(body.get("id"))
            if item and not self.store.activate(item):
                self.toast(f'Could not show "{item.name}". Check the address or the file.')
            self.send_state()
        elif command == "remove":
            item = self.find(body.get("id"))
            if item:
                self.store.remove(item)
            self.send_state()
        elif command == "setting":
            name = body.get("name")
            if isinstance(name, str):
                self.store.set_setting(name, body.get("value"))
            self.send_state()
        elif command == "pause":
            self.store.set_setting("paused", not self.store.paused)
            self.send_state()
        elif command == "next":
            self.store.cycle_next()
            self.send_state()
        elif command == "addFile":
            self.add_file()
        elif command == "addWeb":
            error = self.store.add_web_wallpaper(str(body.get("url", "")))
            if error:
                self.toast(error)
            self.send_state()
        elif command == "importPack":
            self.import_pack(str(body.get("mode", "both")))
        elif command == "openLink":
            self.open_link(str(body.get("url", "")))
        elif command == "installSaver":
            self.install_saver()
        elif command == "quit":
            NSApp.terminate_(None)

    def find(self, identifier):
        return next((row for row in self.store.items if row.id == identifier), None)

    # ---------------------------------------------------------- actions
    def add_file(self) -> None:
        panel = NSOpenPanel.openPanel()
        panel.setAllowsMultipleSelection_(False)
        panel.setCanChooseFiles_(True)
        panel.setCanChooseDirectories_(False)
        if panel.runModal() != 1:              # NSModalResponseOK
            return
        urls = panel.URLs()
        if not urls:
            return
        try:
            self.store.import_file(str(urls[0].path()))
        except ValueError as error:
            self.toast(str(error))
            return
        except OSError as error:
            self.toast(f"Could not copy this file: {error.strerror or error}")
            return
        self.send_state()

    def import_pack(self, mode: str = "both") -> None:
        # Ask first: the user must not pick files that this run cannot copy.
        if self.importing:
            self.toast("An install is already running. Wait for it to finish.")
            return
        panel = NSOpenPanel.openPanel()
        panel.setAllowsMultipleSelection_(True)
        panel.setCanChooseFiles_(mode != "folders")
        panel.setCanChooseDirectories_(mode != "files")
        panel.setMessage_(
            "Choose a Lively .zip pack." if mode == "files"
            else "Choose a Wallpaper Engine project folder." if mode == "folders"
            else "Choose a Lively .zip pack, or a Wallpaper Engine project folder."
        )
        if panel.runModal() != 1:
            return

        paths = [str(url.path()) for url in panel.URLs()]
        if not paths:
            return
        # The copy can take a long time.  Do it off the main thread, or the
        # window does not draw and looks frozen.
        self.importing = True
        self.toast("Installing… A large pack can take a while.")
        threading.Thread(
            target=self._import_worker, args=(paths,), daemon=True
        ).start()

    def _import_worker(self, paths: list[str]) -> None:
        try:
            items, notes = library.import_contents(paths, self.store.support_dir)
        except Exception as error:
            items, notes = [], [str(error)]
        AppHelper.callAfter(self._finish_import, items, notes)

    def _finish_import(self, items, notes) -> None:
        """Runs on the main thread: the store and the page belong to it."""
        self.importing = False
        # Count what stayed: the store drops an item it cannot show.
        count = self.store.add_imported(items) if items else 0
        done = f"Installed {count} wallpaper{'' if count == 1 else 's'}."
        if notes and count:
            # Say what worked and what did not, in one message.
            self.toast(done + "\n\n" + "\n\n".join(notes))
        elif notes:
            self.toast("\n\n".join(notes))
        elif not items:
            self.toast("No wallpaper was found. Choose a Lively .zip or a project folder.")
        elif not count:
            self.toast("The wallpaper could not be shown. Check that it plays.")
        else:
            self.toast(done)
        self.send_state()

    def install_saver(self) -> None:
        """Copy the saver off the main thread: codesign can take a while."""
        if self.installing_saver:
            self.toast("The screen saver is already being installed.")
            return
        self.installing_saver = True
        self.toast("Installing the screen saver…")
        threading.Thread(target=self._install_worker, daemon=True).start()

    def _install_worker(self) -> None:
        try:
            error = lockscreen.install(self.store.support_dir)
        except Exception as problem:
            error = str(problem)
        AppHelper.callAfter(self._finish_install, error)

    def _finish_install(self, error) -> None:
        self.installing_saver = False
        self.toast(error or "The screen saver is installed. Choose it in System Settings.")
        # The button text depends on the new state.
        self.send_state()

    def open_link(self, raw: str) -> None:
        parts = urlsplit(raw)
        host = (parts.hostname or "").lower()
        # A backslash or a space can make a browser read another host.
        if any(character.isspace() for character in raw) or "\\" in raw:
            return
        if parts.username or parts.password:
            return
        if parts.scheme != "https" or not any(
            host == allowed or host.endswith("." + allowed)
            for allowed in ALLOWED_LINK_HOSTS
        ):
            return
        url = NSURL.URLWithString_(raw)
        if url:
            NSWorkspace.sharedWorkspace().openURL_(url)

    # ---------------------------------------------------------- page
    def evaluate(self, script: str) -> None:
        self.web.evaluateJavaScript_completionHandler_(script, None)

    def toast(self, text: str) -> None:
        if not self.page_ready:
            # The page is not listening yet.  Show every message when it is
            # ready, not only the last one.
            self.pending_toast = (
                f"{self.pending_toast}\n\n{text}" if self.pending_toast else text
            )
            return
        self.evaluate("window.lively.toast(%s)" % json.dumps(text, ensure_ascii=True))

    def send_state(self) -> None:
        if not self.page_ready:
            return          # the page asks for the state when it is ready
        payload = json.dumps(self.state(), ensure_ascii=True, separators=(",", ":"))
        self.evaluate("window.lively && window.lively.receive(%s)" % payload)
        self._pump_thumbs()

    def _pump_thumbs(self) -> None:
        """One message holds THUMBS_PER_MESSAGE previews.  Ask again while
        previews remain."""
        if self._pump_scheduled:
            return
        for item in self.store.items:
            key = self.thumb_key(item)
            if key and key not in self.sent_thumbs and key not in self.failed_thumbs:
                self._pump_scheduled = True
                AppHelper.callAfter(self._pump_now)
                return

    def _pump_now(self) -> None:
        self._pump_scheduled = False
        self.send_state()

    def state(self) -> dict:
        # One stat per file for the whole message: the page asks often.
        self._key_cache = {}
        try:
            self.prune_thumbs()
            new_thumbs = self.new_thumbnails()
            rows = self.rows()
        finally:
            self._key_cache = None
        return {
            "items": rows,
            "thumbs": new_thumbs,
            "activeID": self.store.active_id,
            "paused": self.store.paused,
            "clickThrough": self.store.click_through,
            "muteVideo": self.store.mute_video,
            "fit": self.store.fit,
            "fits": [{"id": key, "label": FIT_LABELS[key]} for key in FIT_LABELS],
            "span": self.store.span,
            "pauseFullscreen": self.store.pause_fullscreen,
            "launchAtLogin": self.store.launch_at_login,
            "loginUnavailable": self.store.login_unavailable,
            "presets": [
                {"id": row.id, "colors": [f"#{value:06X}" for value in row.colors], "symbol": row.symbol}
                for row in PRESETS
            ],
            "catalogues": [
                {
                    "id": row["id"],
                    "name": row["name"],
                    "summary": row["summary"],
                    "browse": row["browse"],
                    "links": [{"title": title, "url": url} for title, url in row["links"]],
                }
                for row in library.CATALOGUES
            ],
            "saverInstalled": lockscreen.is_installed(),
        }

    def rows(self) -> list[dict]:
        rows = []
        for item in self.store.items:
            key = self.thumb_key(item)
            rows.append({
                "id": item.id,
                "name": item.name,
                "kind": item.kind,
                "source": item.source,
                "isBuiltIn": item.is_built_in,
                "thumbKey": key,
                # The page marks a card whose file went away.
                "missing": key is None and item.kind != "preset" and not item.is_remote,
            })
        return rows

    # ---------------------------------------------------------- thumbnails
    def prune_thumbs(self) -> None:
        """Forget previews of files that left the library, so memory stays small."""
        live = {key for item in self.store.items if (key := self.thumb_key(item))}
        # Drop every stale key, not only when the count went down: one item can
        # leave while another joins, and the count stays the same.
        if any(key not in live for key in self.thumbnails):
            self.thumbnails = {
                key: value for key, value in self.thumbnails.items() if key in live
            }
        self.sent_thumbs.intersection_update(live)
        self.failed_thumbs.intersection_update(live)

    def thumb_key(self, item) -> str | None:
        if item.kind == "preset" or item.is_remote:
            return None
        cache = self._key_cache
        if cache is not None and item.id in cache:
            return cache[item.id]
        try:
            stat = os.stat(item.source)
            # The size and time make a new key when the file changes.
            key = f"{item.source}|{stat.st_mtime_ns}|{stat.st_size}"
        except OSError:
            key = None
        if cache is not None:
            cache[item.id] = key
        return key

    # Keep only a small cache of decoded previews.  The page holds the ones
    # it has already received, so Python does not need to keep them too.
    THUMB_CACHE_MAX = 64

    def thumbnail_for(self, item, key: str) -> str | None:
        if key not in self.thumbnails:
            try:
                self.thumbnails[key] = self.make_thumbnail(item)
            except Exception:
                self.thumbnails[key] = None
            # Bound the cache, so many wallpapers cannot fill the memory.
            while len(self.thumbnails) > self.THUMB_CACHE_MAX:
                self.thumbnails.pop(next(iter(self.thumbnails)))
        return self.thumbnails[key]

    def new_thumbnails(self) -> dict[str, str]:
        """Only the previews that the page has not seen yet.

        One preview per call, and this call runs on the main thread.  A video
        preview decodes a frame, so a batch of them would freeze the window.
        The rest arrive on the next turn, which redraws in between.
        """
        rows: dict[str, str] = {}
        for item in self.store.items:
            if len(rows) >= THUMBS_PER_MESSAGE:
                break
            key = self.thumb_key(item)
            if not key or key in self.sent_thumbs or key in self.failed_thumbs:
                continue
            data = self.thumbnail_for(item, key)
            if data:
                rows[key] = data
                self.sent_thumbs.add(key)
                # The page now holds this preview.  Drop it here to save memory.
                self.thumbnails.pop(key, None)
            else:
                # Do not decode a broken file again on every state change.
                self.failed_thumbs.add(key)
        return rows

    def make_thumbnail(self, item) -> str | None:
        if item.is_remote:
            return None

        if item.kind == "image":
            return self.encode_jpeg(self.small_image(item.source))

        if item.kind == "video":
            asset = AVAsset.assetWithURL_(NSURL.fileURLWithPath_(item.source))
            generator = AVAssetImageGenerator.assetImageGeneratorWithAsset_(asset)
            generator.setAppliesPreferredTrackTransform_(True)
            generator.setMaximumSize_(NSMakeSize(480, 270))
            # Two seconds in is a better frame, but a short clip has none.
            for seconds in (2, 0):
                result = generator.copyCGImageAtTime_actualTime_error_(
                    CMTimeMake(seconds, 1), None, None
                )
                cg = result[0] if isinstance(result, tuple) else result
                if cg:
                    return self.encode_jpeg(cg)
            return None

        return None

    @staticmethod
    def small_image(path: str):
        """A small copy of a picture, as a CGImage.

        ImageIO reads only the pixels it needs, so a 40 MP photo costs little
        memory and little time.  The old path decoded the whole picture.
        """
        if CGImageSourceCreateWithURL is not None:
            source = CGImageSourceCreateWithURL(NSURL.fileURLWithPath_(path), None)
            if source is not None:
                image = CGImageSourceCreateThumbnailAtIndex(
                    source,
                    0,
                    {
                        kCGImageSourceCreateThumbnailFromImageAlways: True,
                        kCGImageSourceThumbnailMaxPixelSize: THUMB_MAX,
                    },
                )
                if image is not None:
                    return image
        image = NSImage.alloc().initWithContentsOfFile_(path)
        if image is None:
            return None
        return image.CGImageForProposedRect_context_hints_(None, None, None)

    @staticmethod
    def encode_jpeg(cg) -> str | None:
        if cg is None:
            return None
        rep = NSBitmapImageRep.alloc().initWithCGImage_(cg)
        data = rep.representationUsingType_properties_(
            NSBitmapImageFileTypeJPEG, {NSImageCompressionFactor: 0.72}
        )
        if data is None:
            return None
        return "data:image/jpeg;base64," + base64.b64encode(bytes(data)).decode("ascii")
