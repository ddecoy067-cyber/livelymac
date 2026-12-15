"""Wallpaper sessions: video, web page, image and preset.

Each session makes one surface per screen, and applies pause, mute and fit to
every surface it made.  A session that cannot be built raises CannotShow.
"""

from __future__ import annotations

import base64
import os
from urllib.parse import quote, urlsplit

import objc
from AppKit import (
    NSBitmapImageFileTypeJPEG,
    NSBitmapImageRep,
    NSColor,
    NSImage,
    NSImageCompressionFactor,
    NSMakeRect,
    NSView,
    NSViewHeightSizable,
    NSViewWidthSizable,
)
from AVFoundation import (
    AVLayerVideoGravityResize,
    AVLayerVideoGravityResizeAspect,
    AVLayerVideoGravityResizeAspectFill,
    AVPlayer,
    AVPlayerItem,
    AVPlayerLayer,
)
from CoreMedia import CMTimeMake
from Foundation import NSNotificationCenter, NSURL, NSURLRequest
from Quartz import CALayer, CATransaction
from WebKit import (
    WKWebView,
    WKWebViewConfiguration,
    WKWebsiteDataStore,
    WKUserScript,
    WKUserScriptInjectionTimeAtDocumentEnd,
)

from . import library
from .models import public_host

GRAVITY = {
    "fill": AVLayerVideoGravityResizeAspectFill,
    "fit": AVLayerVideoGravityResizeAspect,
    "stretch": AVLayerVideoGravityResize,
}
CONTENTS_GRAVITY = {
    "fill": "resizeAspectFill",
    "fit": "resizeAspect",
    "stretch": "resize",
}

# Only media that this app paused is played again.
PAUSE_JS = (
    "document.querySelectorAll('video, audio').forEach(function (e) {"
    " if (!e.paused) { e.dataset.livelyPaused = '1'; e.pause(); } });"
)
RESUME_JS = (
    "document.querySelectorAll('video, audio').forEach(function (e) {"
    " if (e.dataset.livelyPaused) { delete e.dataset.livelyPaused;"
    " e.play().catch(function () {}); } });"
)
# For a page that loads while the wallpaper is already paused or muted.
PAUSE_ON_LOAD_JS = (
    "document.addEventListener('DOMContentLoaded', function () {"
    " document.querySelectorAll('video, audio').forEach(function (e) {"
    " e.dataset.livelyPaused = '1'; e.pause(); }); });"
)
MUTE_ON_LOAD_JS = (
    "document.addEventListener('DOMContentLoaded', function () {"
    " document.querySelectorAll('video, audio').forEach(function (e) { e.muted = true; });"
    " });"
)
# A page can add a video after it loaded.  These watchers keep new media
# paused or muted while the setting is on.
PAUSE_WATCH_JS = (
    "window.__liveMacPaused = true;"
    " if (!window.__liveMacPauseWatch) { window.__liveMacPauseWatch = true;"
    " document.addEventListener('play', function (event) {"
    " if (window.__liveMacPaused && event.target && event.target.pause) {"
    " event.target.dataset.livelyPaused = '1'; event.target.pause(); } }, true); }"
)
PAUSE_WATCH_OFF_JS = "window.__liveMacPaused = false;"
MUTE_WATCH_JS = (
    "window.__liveMacMuted = true;"
    " if (!window.__liveMacMuteWatch) { window.__liveMacMuteWatch = true;"
    " document.addEventListener('play', function (event) {"
    " if (window.__liveMacMuted && event.target) { event.target.muted = true; }"
    " }, true); }"
)
MUTE_WATCH_OFF_JS = "window.__liveMacMuted = false;"


class CannotShow(Exception):
    """The item cannot be shown.  The engine tells the user."""


class WallpaperSession:
    def make_surface(self, frame) -> NSView:
        raise NotImplementedError

    def set_paused(self, paused: bool) -> None:
        pass

    def set_muted(self, muted: bool) -> None:
        pass

    def set_fit(self, fit: str) -> None:
        pass

    def forget_surface(self, view) -> None:
        """The engine dropped this surface.  Stop it and release it."""
        pass

    def invalidate(self) -> None:
        pass


# ---------------------------------------------------------------- video
class VideoSurfaceView(NSView):
    def initWithPlayer_gravity_(self, player, gravity):
        self = objc.super(VideoSurfaceView, self).initWithFrame_(NSMakeRect(0, 0, 1, 1))
        if self is None:
            return None
        from .presets import AuroraScene

        # A preset sits behind the video.  A file that cannot play leaves this
        # scene in view instead of a black screen.
        self._scene = AuroraScene()
        self._player_layer = AVPlayerLayer.playerLayer()
        self._player_layer.setPlayer_(player)
        self._player_layer.setVideoGravity_(gravity)
        self.setWantsLayer_(True)
        root = CALayer.layer()
        root.setBackgroundColor_(NSColor.blackColor().CGColor())
        root.setMasksToBounds_(True)
        self.setLayer_(root)
        root.addSublayer_(self._scene.root)
        root.addSublayer_(self._player_layer)
        return self

    def layout(self):
        objc.super(VideoSurfaceView, self).layout()
        frame = self.bounds()
        CATransaction.begin()
        CATransaction.setDisableActions_(True)
        self._player_layer.setFrame_(frame)
        CATransaction.commit()
        self._scene.resize(frame)


class VideoSession(WallpaperSession):
    """A looping video, with a preset behind it while it loads."""

    def __init__(self, url: str, fit: str, muted: bool) -> None:
        self.fit = fit
        self.layers = []
        self.observer = None
        item = AVPlayerItem.playerItemWithURL_(NSURL.fileURLWithPath_(url))
        self.player = AVPlayer.playerWithPlayerItem_(item)
        self.player.setMuted_(bool(muted))
        self.player.setPreventsDisplaySleepDuringVideoPlayback_(False)

        center = NSNotificationCenter.defaultCenter()
        self.observer = center.addObserverForName_object_queue_usingBlock_(
            "AVPlayerItemDidPlayToEndTimeNotification",
            item,
            None,
            lambda note: self._loop(),
        )
        self.player.play()

    def _loop(self) -> None:
        self.player.seekToTime_(CMTimeMake(0, 1))
        self.player.play()

    def make_surface(self, frame) -> NSView:
        view = VideoSurfaceView.alloc().initWithPlayer_gravity_(self.player, GRAVITY[self.fit])
        view.setFrame_(frame)
        self.layers.append(view)
        return view

    def set_paused(self, paused: bool) -> None:
        if paused:
            self.player.pause()
        else:
            self.player.play()

    def set_muted(self, muted: bool) -> None:
        self.player.setMuted_(bool(muted))

    def set_fit(self, fit: str) -> None:
        self.fit = fit
        for view in self.layers:
            view._player_layer.setVideoGravity_(GRAVITY[fit])

    def forget_surface(self, view) -> None:
        view._player_layer.setPlayer_(None)
        view._scene.stop()
        if view in self.layers:
            self.layers.remove(view)

    def invalidate(self) -> None:
        self.player.pause()
        if self.observer is not None:
            NSNotificationCenter.defaultCenter().removeObserver_(self.observer)
            self.observer = None
        for view in self.layers:
            view._player_layer.setPlayer_(None)
            view._scene.stop()
        self.layers.clear()
        self.player.replaceCurrentItemWithPlayerItem_(None)


# ---------------------------------------------------------------- image
class ImageSurfaceView(NSView):
    def initWithImage_fit_(self, image, fit):
        self = objc.super(ImageSurfaceView, self).initWithFrame_(NSMakeRect(0, 0, 1, 1))
        if self is None:
            return None
        self.setWantsLayer_(True)
        root = CALayer.layer()
        root.setBackgroundColor_(NSColor.blackColor().CGColor())
        root.setMasksToBounds_(True)
        self.setLayer_(root)
        self._image_layer = CALayer.layer()
        self._image_layer.setContentsGravity_(CONTENTS_GRAVITY[fit])
        self._image_layer.setMasksToBounds_(True)
        cg = image.CGImageForProposedRect_context_hints_(None, None, None)
        self._image_layer.setContents_(cg)
        root.addSublayer_(self._image_layer)
        return self

    def layout(self):
        objc.super(ImageSurfaceView, self).layout()
        CATransaction.begin()
        CATransaction.setDisableActions_(True)
        self._image_layer.setFrame_(self.bounds())
        CATransaction.commit()


class GifSession(WallpaperSession):
    """A GIF needs a web view; NSImage would show only the first frame."""

    def __init__(self, source: str, fit: str) -> None:
        self.source = source
        self.fit = fit
        self.paused = False
        self.views = []
        self._still: str | None = None

    def make_surface(self, frame) -> NSView:
        configuration = WKWebViewConfiguration.alloc().init()
        configuration.defaultWebpagePreferences().setAllowsContentJavaScript_(False)
        view = WKWebView.alloc().initWithFrame_configuration_(frame, configuration)
        view.setAutoresizingMask_(NSViewWidthSizable | NSViewHeightSizable)
        self.views.append(view)
        self._load(view)
        return view

    def still(self) -> str | None:
        """The first frame as a JPEG, so a paused GIF stops moving."""
        if self._still is None:
            try:
                image = NSImage.alloc().initWithContentsOfFile_(self.source)
                cg = image.CGImageForProposedRect_context_hints_(None, None, None)
                rep = NSBitmapImageRep.alloc().initWithCGImage_(cg)
                data = rep.representationUsingType_properties_(
                    NSBitmapImageFileTypeJPEG, {NSImageCompressionFactor: 0.85}
                )
                self._still = (
                    "data:image/jpeg;base64,"
                    + base64.b64encode(bytes(data)).decode("ascii")
                )
            except Exception:
                self._still = ""          # a broken file keeps the GIF as it is
        return self._still or None

    def _page(self) -> str:
        object_fit = {"fill": "cover", "fit": "contain", "stretch": "fill"}[self.fit]
        # Percent-encode: a name with # or ? would otherwise break the address.
        name = quote(os.path.basename(self.source))
        source = (self.still() if self.paused else None) or name
        return (
            '<html><body style="margin:0;background:#000;overflow:hidden">'
            f'<img src="{source}" style="width:100vw;height:100vh;object-fit:{object_fit}">'
            "</body></html>"
        )

    def _load(self, view) -> None:
        base = NSURL.fileURLWithPath_(os.path.dirname(self.source))
        view.loadHTMLString_baseURL_(self._page(), base)

    def set_fit(self, fit: str) -> None:
        if fit == self.fit:
            return
        self.fit = fit
        for view in self.views:
            self._load(view)

    def forget_surface(self, view) -> None:
        view.stopLoading()
        view.removeFromSuperview()
        if view in self.views:
            self.views.remove(view)

    def set_paused(self, paused: bool) -> None:
        value = bool(paused)
        if value == self.paused:
            return
        self.paused = value
        # Free the cached still frame while the GIF plays again.
        if not value:
            self._still = None
        for view in self.views:
            self._load(view)

    def invalidate(self) -> None:
        for view in self.views:
            view.stopLoading()
            view.removeFromSuperview()
        self.views.clear()


class ImageSession(WallpaperSession):
    """A still picture, drawn in one Core Animation layer."""

    def __init__(self, url: str, fit: str) -> None:
        self.image = NSImage.alloc().initWithContentsOfFile_(url)
        if self.image is None:
            raise CannotShow("this picture cannot be read")
        self.fit = fit
        self.views = []

    def make_surface(self, frame) -> NSView:
        view = ImageSurfaceView.alloc().initWithImage_fit_(self.image, self.fit)
        view.setFrame_(frame)
        self.views.append(view)
        return view

    def set_fit(self, fit: str) -> None:
        self.fit = fit
        for view in self.views:
            view._image_layer.setContentsGravity_(CONTENTS_GRAVITY[fit])

    def forget_surface(self, view) -> None:
        if view in self.views:
            self.views.remove(view)


# ---------------------------------------------------------------- web
class WebSession(WallpaperSession):
    def __init__(self, source: str, muted: bool) -> None:
        self.source = source
        self.muted = bool(muted)
        self.views = []
        self.paused = False

    def make_surface(self, frame) -> NSView:
        configuration = WKWebViewConfiguration.alloc().init()
        # No saved cookies or site data: one wallpaper cannot read what another
        # wallpaper stored, and nothing survives the quit.
        configuration.setWebsiteDataStore_(WKWebsiteDataStore.nonPersistentDataStore())
        configuration.setMediaTypesRequiringUserActionForPlayback_(0)
        configuration.defaultWebpagePreferences().setAllowsContentJavaScript_(True)

        scripts = []
        if self.muted:
            scripts.append(MUTE_ON_LOAD_JS)
            scripts.append(MUTE_WATCH_JS)
        if self.paused:
            scripts.append(PAUSE_ON_LOAD_JS)
            scripts.append(PAUSE_WATCH_JS)
        for script in scripts:
            configuration.userContentController().addUserScript_(
                WKUserScript.alloc().initWithSource_injectionTime_forMainFrameOnly_(
                    script, WKUserScriptInjectionTimeAtDocumentEnd, False
                )
            )

        view = WKWebView.alloc().initWithFrame_configuration_(frame, configuration)
        view.setAutoresizingMask_(NSViewWidthSizable | NSViewHeightSizable)
        view.setAllowsBackForwardNavigationGestures_(False)
        self._load(view)
        self.views.append(view)
        if self.paused:
            view.evaluateJavaScript_completionHandler_(PAUSE_JS, None)
        return view

    def _load(self, view) -> None:
        lower = self.source.lower()
        if lower.startswith(("http://", "https://")):
            view.loadRequest_(NSURLRequest.requestWithURL_(NSURL.URLWithString_(self.source)))
        else:
            url = NSURL.fileURLWithPath_(self.source)
            # A page in a pack subfolder needs the files at the pack root.
            root = NSURL.fileURLWithPath_(library.read_root(self.source))
            view.loadFileURL_allowingReadAccessToURL_(url, root)

    def set_paused(self, paused: bool) -> None:
        self.paused = paused
        script = PAUSE_JS if paused else RESUME_JS
        watch = PAUSE_WATCH_JS if paused else PAUSE_WATCH_OFF_JS
        for view in self.views:
            view.evaluateJavaScript_completionHandler_(script, None)
            view.evaluateJavaScript_completionHandler_(watch, None)

    def set_muted(self, muted: bool) -> None:
        self.muted = bool(muted)
        script = (
            "document.querySelectorAll('video, audio').forEach(function (e) { e.muted = %s; });"
            % ("true" if muted else "false")
        )
        watch = MUTE_WATCH_JS if muted else MUTE_WATCH_OFF_JS
        for view in self.views:
            view.evaluateJavaScript_completionHandler_(script, None)
            view.evaluateJavaScript_completionHandler_(watch, None)

    def forget_surface(self, view) -> None:
        view.stopLoading()
        view.loadHTMLString_baseURL_("", None)
        view.removeFromSuperview()
        if view in self.views:
            self.views.remove(view)

    def invalidate(self) -> None:
        for view in self.views:
            view.stopLoading()
            view.loadHTMLString_baseURL_("", None)
            view.removeFromSuperview()
        self.views.clear()


# ---------------------------------------------------------------- preset
class PresetSession(WallpaperSession):
    def __init__(self, preset_id: str) -> None:
        self.preset_id = preset_id
        self.surfaces = []
        self.paused = False

    def make_surface(self, frame) -> NSView:
        from .presets import PresetSurfaceView

        view = PresetSurfaceView.alloc().initWithPreset_frame_(self.preset_id, frame)
        view.setScenePaused_(self.paused)
        self.surfaces.append(view)
        return view

    def set_paused(self, paused: bool) -> None:
        self.paused = paused
        for view in self.surfaces:
            view.setScenePaused_(paused)

    def forget_surface(self, view) -> None:
        view.stopScene()
        if view in self.surfaces:
            self.surfaces.remove(view)

    def invalidate(self) -> None:
        for view in self.surfaces:
            view.stopScene()
        self.surfaces.clear()


def make_session(item, options) -> WallpaperSession | None:
    """Build the session for an item, or None when it cannot be shown."""
    if item.kind == "preset":
        return PresetSession(item.source)

    source = item.url
    if not source:
        return None
    if item.is_remote:
        # A saved address can be old, from before the local-address rule.
        host = urlsplit(source).hostname or ""
        if not public_host(host):
            return None
        # A plain http page can be changed on the way to this Mac.
        return WebSession(source, options["muted"]) if source.lower().startswith("https://") else None
    if not os.path.exists(source):
        return None

    if item.kind == "video":
        return VideoSession(source, options["fit"], options["muted"])
    if item.kind == "image":
        # A web view plays an animated GIF or WebP; NSImage shows one frame.
        if source.lower().endswith((".gif", ".webp")):
            return GifSession(source, options["fit"])
        try:
            return ImageSession(source, options["fit"])
        except CannotShow:
            return None
    return WebSession(source, options["muted"])
