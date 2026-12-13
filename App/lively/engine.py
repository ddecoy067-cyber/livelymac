"""The wallpaper windows: one borderless window per screen, on the desktop layer.

The engine builds a session for the active item and asks it for a surface for
each screen.  It listens for screen changes and for sleep and wake.  Like
Lively, it can span one wallpaper across all screens, and it pauses the
wallpaper while a fullscreen app is in front.
"""

from __future__ import annotations

from AppKit import (
    NSApplicationDidChangeScreenParametersNotification,
    NSBackingStoreBuffered,
    NSColor,
    NSMakeRect,
    NSScreen,
    NSWindow,
    NSWindowAnimationBehaviorNone,
    NSWindowCollectionBehaviorCanJoinAllSpaces,
    NSWindowCollectionBehaviorIgnoresCycle,
    NSWindowCollectionBehaviorStationary,
    NSWindowStyleMaskBorderless,
    NSWorkspace,
)
from Foundation import NSNotificationCenter, NSProcessInfo, NSTimer
from Quartz import (
    CGWindowLevelForKey,
    CGWindowListCopyWindowInfo,
    kCGDesktopWindowLevelKey,
    kCGWindowListExcludeDesktopElements,
    kCGWindowListOptionOnScreenOnly,
)

from .sessions import make_session

SPAN_KEY = -1              # the one window that covers every screen
FRONT_WINDOWS = 10         # only the front windows can be fullscreen
CHECK_SECONDS = 3.0


class WallpaperEngine:
    """Owns the desktop windows, the session and the system observers."""

    def __init__(self) -> None:
        self.session = None
        self.active = None                 # (item, options)
        self.windows = {}                  # display id (or SPAN_KEY) -> NSWindow
        self.tokens = []
        self.started = False
        self.system_paused = False         # the screens are asleep
        self.fullscreen_paused = False     # a fullscreen app is in front
        self.span = False
        self.timer = None
        self.on_error = None               # callable(text), set by the window

    # ---------------------------------------------------------- lifecycle
    def start(self) -> None:
        if self.started:
            return
        self.started = True

        center = NSNotificationCenter.defaultCenter()
        self.tokens.append(center.addObserverForName_object_queue_usingBlock_(
            NSApplicationDidChangeScreenParametersNotification, None, None,
            lambda note: self.layout(),
        ))

        workspace = NSWorkspace.sharedWorkspace().notificationCenter()
        self.tokens.append(workspace.addObserverForName_object_queue_usingBlock_(
            "NSWorkspaceScreensDidSleepNotification", None, None,
            lambda note: self.set_system_paused(True),
        ))
        for name in ("NSWorkspaceScreensDidWakeNotification", "NSWorkspaceDidWakeNotification"):
            self.tokens.append(workspace.addObserverForName_object_queue_usingBlock_(
                name, None, None, lambda note: self.set_system_paused(False),
            ))

        # A fullscreen game or video should pause the wallpaper, as in Lively.
        try:
            self.timer = NSTimer.scheduledTimerWithTimeInterval_repeats_block_(
                CHECK_SECONDS, True, lambda timer: self.check_fullscreen()
            )
        except Exception:
            self.timer = None      # an old PyObjC: keep the setting, do not stop

    def apply(self, item, options) -> bool:
        """Show an item.  Returns False when it cannot be shown."""
        if self.active and self.active[0].id == item.id and self.session is not None:
            self.active = (item, options)
            self.layout_if_needed(options.get("span"))
            self.session.set_muted(options["muted"])
            self.session.set_fit(options["fit"])
            self.apply_pause()
            for window in self.windows.values():
                window.setIgnoresMouseEvents_(bool(options["clickThrough"]))
            return True

        try:
            session = make_session(item, options)
        except Exception as error:
            print(f"LiveMac: cannot show wallpaper \"{item.name}\": {error}")
            session = None
        if session is None:
            # Keep the old wallpaper: a black screen tells the user nothing.
            self.report_error(
                f'Could not show "{item.name}". Check that the file is still there.'
            )
            return False

        self.teardown()
        self.active = (item, options)
        self.session = session
        self.span = bool(options.get("span"))
        self.apply_pause()
        self.layout()
        return True

    def report_error(self, text: str) -> None:
        if self.on_error:
            self.on_error(text)
        else:
            print("LiveMac: " + text)

    def clear(self) -> None:
        self.active = None
        self.teardown()

    # ---------------------------------------------------------- windows
    def layout_if_needed(self, span) -> None:
        """Rebuild the windows when the user turns spanning on or off."""
        if bool(span) != self.span:
            self.span = bool(span)
            self.layout()

    def layout(self) -> None:
        if not self.session or not self.active:
            return
        options = self.active[1]
        screens = NSScreen.screens()
        if not screens:
            return
        self.span = bool(options.get("span"))
        alive = set()

        if self.span and len(screens) > 1:
            window = self.windows.get(SPAN_KEY)
            if window is None:
                window = self.make_window(screens[0])
                self.windows[SPAN_KEY] = window
            alive.add(SPAN_KEY)
            self.fit_window(window, self.span_frame(screens), options)
        else:
            for screen in screens:
                display = self.display_id(screen)
                alive.add(display)
                window = self.windows.get(display)
                if window is None:
                    window = self.make_window(screen)
                    self.windows[display] = window
                self.fit_window(window, screen.frame(), options)

        for key in [key for key in self.windows if key not in alive]:
            window = self.windows.pop(key)
            window.orderOut_(None)
            window.setContentView_(None)
            window.close()

    def fit_window(self, window, frame, options) -> None:
        window.setFrame_display_(frame, True)
        if window.contentView() is None:
            window.setContentView_(self.session.make_surface(frame))
        window.setIgnoresMouseEvents_(bool(options["clickThrough"]))
        window.orderFrontRegardless()

    @staticmethod
    def span_frame(screens) -> object:
        """The rectangle that holds every screen, for one wide wallpaper."""
        frames = [screen.frame() for screen in screens]
        left = min(frame.origin.x for frame in frames)
        bottom = min(frame.origin.y for frame in frames)
        right = max(frame.origin.x + frame.size.width for frame in frames)
        top = max(frame.origin.y + frame.size.height for frame in frames)
        return NSMakeRect(left, bottom, right - left, top - bottom)

    def make_window(self, screen):
        window = NSWindow.alloc().initWithContentRect_styleMask_backing_defer_(
            screen.frame(), NSWindowStyleMaskBorderless, NSBackingStoreBuffered, False
        )
        window.setLevel_(CGWindowLevelForKey(kCGDesktopWindowLevelKey))
        window.setCollectionBehavior_(
            NSWindowCollectionBehaviorCanJoinAllSpaces
            | NSWindowCollectionBehaviorStationary
            | NSWindowCollectionBehaviorIgnoresCycle
        )
        window.setBackgroundColor_(NSColor.blackColor())
        window.setOpaque_(True)
        window.setHasShadow_(False)
        window.setMovable_(False)
        window.setReleasedWhenClosed_(False)
        window.setRestorable_(False)
        window.setAnimationBehavior_(NSWindowAnimationBehaviorNone)
        window.setAcceptsMouseMovedEvents_(False)
        window.setTitle_("LiveMac")
        return window

    def teardown(self) -> None:
        if self.session:
            self.session.invalidate()
            self.session = None
        for window in self.windows.values():
            window.orderOut_(None)
            window.setContentView_(None)
            window.close()
        self.windows.clear()

    # ---------------------------------------------------------- pause
    def paused(self) -> bool:
        if not self.active:
            return False
        options = self.active[1]
        return (
            bool(options.get("paused"))
            or self.system_paused
            or (bool(options.get("pauseFullscreen")) and self.fullscreen_paused)
        )

    def apply_pause(self) -> None:
        if self.session:
            self.session.set_paused(self.paused())

    def set_system_paused(self, paused: bool) -> None:
        self.system_paused = paused
        self.apply_pause()

    def set_fullscreen_paused(self, paused: bool) -> None:
        if paused == self.fullscreen_paused:
            return
        self.fullscreen_paused = paused
        self.apply_pause()

    def check_fullscreen(self) -> None:
        """Pause while a normal window covers a whole screen."""
        options = self.active[1] if self.active else None
        if not options or not options.get("pauseFullscreen"):
            self.set_fullscreen_paused(False)
            return
        try:
            rows = CGWindowListCopyWindowInfo(
                kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, 0
            ) or []
        except Exception:
            return

        mine = NSProcessInfo.processInfo().processIdentifier()
        frames = [screen.frame() for screen in NSScreen.screens()]
        found = False
        for row in rows[:FRONT_WINDOWS]:
            try:
                if int(row.get("kCGWindowOwnerPID", 0)) == mine:
                    continue
                # The menu bar, the Dock and overlays are not layer 0.
                if int(row.get("kCGWindowLayer", 0)) != 0:
                    continue
                bounds = row.get("kCGWindowBounds")
                if not bounds:
                    continue
                width = float(bounds.get("Width", 0))
                height = float(bounds.get("Height", 0))
            except (TypeError, ValueError):
                continue
            if any(
                abs(width - frame.size.width) <= 2
                and abs(height - frame.size.height) <= 2
                for frame in frames
            ):
                found = True
                break
        self.set_fullscreen_paused(found)

    @staticmethod
    def display_id(screen) -> int:
        number = screen.deviceDescription().objectForKey_("NSScreenNumber")
        return int(number.unsignedIntValue()) if number is not None else 0
