//! The wallpaper windows: one borderless window per screen, on the desktop layer.
//!
//! The engine builds a session for the active item and asks it for a surface
//! for each screen.  It listens for screen changes and for sleep and wake.
//! Like Lively, it can span one wallpaper across all screens, and it pauses the
//! wallpaper while a fullscreen app is in front.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::MainThreadOnly;
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSBackingStoreType, NSColor, NSScreen,
    NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
    NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidSleepNotification,
};
use objc2_core_foundation::{CFArray, CFRetained, CFType};
use objc2_core_graphics::{
    CGWindowLevelForKey, CGWindowLevelKey, CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::{
    MainThreadMarker, NSDictionary, NSNotification, NSNotificationCenter, NSNumber,
    NSOperationQueue, NSProcessInfo, NSRect, NSTimer,
};

use crate::mac::{as_any, ns};
use crate::models::WallpaperItem;
use crate::sessions::{make_session, WallpaperSession};
use crate::store::Options;

const SPAN_KEY: i64 = -1; // the one window that covers every screen
const FRONT_WINDOWS: usize = 10; // only the front windows can be fullscreen
const CHECK_SECONDS: f64 = 3.0;

struct WindowEntry {
    window: Retained<NSWindow>,
}

pub struct WallpaperEngine {
    session: Option<Box<dyn WallpaperSession>>,
    active: Option<(WallpaperItem, Options)>,
    windows: HashMap<i64, WindowEntry>,
    tokens: Vec<Retained<ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>>,
    started: bool,
    system_paused: bool,     // the screens are asleep
    fullscreen_paused: bool, // a fullscreen app is in front
    span: bool,
    timer: Option<Retained<NSTimer>>,
    pub on_error: Option<Box<dyn Fn(&str)>>,
}

impl WallpaperEngine {
    pub fn new() -> Self {
        Self {
            session: None,
            active: None,
            windows: HashMap::new(),
            tokens: Vec::new(),
            started: false,
            system_paused: false,
            fullscreen_paused: false,
            span: false,
            timer: None,
            on_error: None,
        }
    }

    // ---------------------------------------------------------- lifecycle
    pub fn start(this: &Rc<RefCell<Self>>, mtm: MainThreadMarker) {
        if this.borrow().started {
            return;
        }
        this.borrow_mut().started = true;

        let center = NSNotificationCenter::defaultCenter();
        let weak = Rc::clone(this);
        let screen_block = RcBlock::new(move |_note: NonNull<NSNotification>| {
            weak.borrow_mut().layout(mtm);
        });
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSApplicationDidChangeScreenParametersNotification),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &screen_block,
            )
        };
        this.borrow_mut().tokens.push(token);

        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let weak = Rc::clone(this);
        let sleep_block = RcBlock::new(move |_note: NonNull<NSNotification>| {
            weak.borrow_mut().set_system_paused(true);
        });
        let token = unsafe {
            workspace.addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceScreensDidSleepNotification),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &sleep_block,
            )
        };
        this.borrow_mut().tokens.push(token);

        for name in [
            unsafe { objc2_app_kit::NSWorkspaceScreensDidWakeNotification },
            unsafe { NSWorkspaceDidWakeNotification },
        ] {
            let weak = Rc::clone(this);
            let wake_block = RcBlock::new(move |_note: NonNull<NSNotification>| {
                weak.borrow_mut().set_system_paused(false);
            });
            let token = unsafe {
                workspace.addObserverForName_object_queue_usingBlock(
                    Some(name),
                    None,
                    Some(&NSOperationQueue::mainQueue()),
                    &wake_block,
                )
            };
            this.borrow_mut().tokens.push(token);
        }

        // A fullscreen game or video should pause the wallpaper, as in Lively.
        let weak = Rc::clone(this);
        let timer_block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
            weak.borrow_mut().check_fullscreen(mtm);
        });
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(CHECK_SECONDS, true, &timer_block)
        };
        this.borrow_mut().timer = Some(timer);
    }

    /// Show an item.  Returns false when it cannot be shown.
    pub fn apply(
        &mut self,
        item: &WallpaperItem,
        options: &Options,
        mtm: MainThreadMarker,
    ) -> bool {
        if let Some((current, _)) = &self.active {
            if current.id == item.id && self.session.is_some() {
                self.active = Some((item.clone(), options.clone()));
                if let Some(session) = &self.session {
                    session.set_muted(options.muted);
                    session.set_fit(&options.fit);
                }
                self.apply_pause();
                // A second click must show the wallpaper again when its window
                // is lost, so build the windows here and not only on a span change.
                self.layout(mtm);
                return true;
            }
        }

        let session = make_session(item, options, mtm);
        let Some(session) = session else {
            // Keep the old wallpaper: a black screen tells the user nothing.
            self.report_error(&format!(
                "Could not show \"{}\". Check the address or the file.",
                item.name
            ));
            return false;
        };

        self.teardown();
        self.active = Some((item.clone(), options.clone()));
        self.session = Some(session);
        self.span = options.span;
        self.apply_pause();
        self.layout(mtm);
        true
    }

    pub fn report_error(&self, text: &str) {
        match &self.on_error {
            Some(callback) => callback(text),
            None => println!("LiveMac: {text}"),
        }
    }

    pub fn clear(&mut self) {
        self.active = None;
        self.teardown();
    }

    // ---------------------------------------------------------- windows
    pub fn layout(&mut self, mtm: MainThreadMarker) {
        let (Some(session), Some((_, options))) = (&self.session, &self.active) else {
            return;
        };
        let screens = NSScreen::screens(mtm);
        if screens.is_empty() {
            return;
        }
        let options = options.clone();
        self.span = options.span;
        let mut alive: Vec<i64> = Vec::new();

        if self.span && screens.len() > 1 {
            let frame = Self::span_frame(&screens);
            if !self.windows.contains_key(&SPAN_KEY) {
                let window = self.make_window(&screens.objectAtIndex(0), mtm);
                self.windows.insert(SPAN_KEY, WindowEntry { window });
            }
            alive.push(SPAN_KEY);
            if let Some(entry) = self.windows.get(&SPAN_KEY) {
                self.fit_window(entry, frame, &options, session);
            }
        } else {
            for screen in screens.iter() {
                let display = Self::display_id(&screen);
                alive.push(display);
                if !self.windows.contains_key(&display) {
                    let window = self.make_window(&screen, mtm);
                    self.windows.insert(display, WindowEntry { window });
                }
                let frame = screen.frame();
                if let Some(entry) = self.windows.get(&display) {
                    self.fit_window(entry, frame, &options, session);
                }
            }
        }

        let stale: Vec<i64> = self
            .windows
            .keys()
            .copied()
            .filter(|key| !alive.contains(key))
            .collect();
        for key in stale {
            if let Some(entry) = self.windows.remove(&key) {
                if let Some(view) = entry.window.contentView() {
                    // Stop the surface too, or a video keeps playing with no window.
                    session.forget_surface(&view);
                }
                entry.window.orderOut(None);
                entry.window.setContentView(None);
                entry.window.close();
            }
        }
    }

    fn fit_window(
        &self,
        entry: &WindowEntry,
        frame: NSRect,
        options: &Options,
        session: &Box<dyn WallpaperSession>,
    ) {
        let window = &entry.window;
        window.setFrame_display(frame, true);
        match window.contentView() {
            None => {
                let view =
                    session.make_surface(frame, MainThreadMarker::new().expect("main thread"));
                window.setContentView(Some(&view));
            }
            Some(view) => session.resize_surface(&view, frame),
        }
        window.setIgnoresMouseEvents(options.click_through);
        window.orderFrontRegardless();
    }

    /// The rectangle that holds every screen, for one wide wallpaper.
    fn span_frame(screens: &objc2_foundation::NSArray<NSScreen>) -> NSRect {
        let mut left = f64::INFINITY;
        let mut bottom = f64::INFINITY;
        let mut right = f64::NEG_INFINITY;
        let mut top = f64::NEG_INFINITY;
        for screen in screens.iter() {
            let frame = screen.frame();
            left = left.min(frame.origin.x);
            bottom = bottom.min(frame.origin.y);
            right = right.max(frame.origin.x + frame.size.width);
            top = top.max(frame.origin.y + frame.size.height);
        }
        NSRect::new(
            objc2_foundation::NSPoint::new(left, bottom),
            objc2_foundation::NSSize::new(right - left, top - bottom),
        )
    }

    fn make_window(&self, screen: &NSScreen, mtm: MainThreadMarker) -> Retained<NSWindow> {
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                screen.frame(),
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setLevel(CGWindowLevelForKey(CGWindowLevelKey::DesktopWindowLevelKey) as isize);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        window.setBackgroundColor(Some(&NSColor::blackColor()));
        window.setOpaque(true);
        window.setHasShadow(false);
        window.setMovable(false);
        unsafe { window.setReleasedWhenClosed(false) };
        window.setRestorable(false);
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        window.setAcceptsMouseMovedEvents(false);
        window.setTitle(&ns("LiveMac"));
        window
    }

    pub fn teardown(&mut self) {
        if let Some(session) = self.session.take() {
            session.invalidate();
        }
        for (_, entry) in self.windows.drain() {
            entry.window.orderOut(None);
            entry.window.setContentView(None);
            entry.window.close();
        }
    }

    // ---------------------------------------------------------- pause
    pub fn paused(&self) -> bool {
        let Some((_, options)) = &self.active else {
            return false;
        };
        options.paused || self.system_paused || (options.pause_fullscreen && self.fullscreen_paused)
    }

    pub fn apply_pause(&self) {
        if let Some(session) = &self.session {
            session.set_paused(self.paused());
        }
    }

    pub fn set_system_paused(&mut self, paused: bool) {
        self.system_paused = paused;
        self.apply_pause();
    }

    pub fn set_fullscreen_paused(&mut self, paused: bool) {
        if paused == self.fullscreen_paused {
            return;
        }
        self.fullscreen_paused = paused;
        self.apply_pause();
    }

    /// Pause while a normal window covers a whole screen.
    pub fn check_fullscreen(&mut self, mtm: MainThreadMarker) {
        let options = match &self.active {
            Some((_, options)) if options.pause_fullscreen => options.clone(),
            _ => {
                self.set_fullscreen_paused(false);
                return;
            }
        };
        let _ = options;
        let list_option =
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
        let Some(rows) = CGWindowListCopyWindowInfo(list_option, 0) else {
            return;
        };
        let found = self.fullscreen_window_exists(&rows, mtm);
        self.set_fullscreen_paused(found);
    }

    fn fullscreen_window_exists(&self, rows: &CFRetained<CFArray>, mtm: MainThreadMarker) -> bool {
        let mine = NSProcessInfo::processInfo().processIdentifier();
        let frames: Vec<NSRect> = NSScreen::screens(mtm)
            .iter()
            .map(|screen| screen.frame())
            .collect();
        let rows: &CFArray<CFType> =
            unsafe { &*(&**rows as *const CFArray as *const CFArray<CFType>) };
        let mut checked = 0usize;
        for row in rows.iter() {
            let dictionary: &NSDictionary<AnyObject, AnyObject> =
                unsafe { &*(&*row as *const CFType as *const NSDictionary<AnyObject, AnyObject>) };
            let Some(owner) = dict_get(dictionary, "kCGWindowOwnerPID") else {
                continue;
            };
            let Some(layer) = dict_get(dictionary, "kCGWindowLayer") else {
                continue;
            };
            let Some(bounds) = dict_get(dictionary, "kCGWindowBounds") else {
                continue;
            };
            if number(owner).intValue() == mine {
                continue;
            }
            // The menu bar, the Dock and overlays are not layer 0.
            if number(layer).intValue() != 0 {
                continue;
            }
            // A hidden window does not cover the screen.
            let alpha = dict_get(dictionary, "kCGWindowAlpha")
                .map(|value| number(value).doubleValue())
                .unwrap_or(1.0);
            if alpha <= 0.0 {
                continue;
            }
            checked += 1;
            if checked > FRONT_WINDOWS {
                break;
            }
            let bounds: &NSDictionary<AnyObject, AnyObject> = unsafe {
                &*(bounds as *const AnyObject as *const NSDictionary<AnyObject, AnyObject>)
            };
            let width = dict_get(bounds, "Width")
                .map(|value| number(value).doubleValue())
                .unwrap_or(0.0);
            let height = dict_get(bounds, "Height")
                .map(|value| number(value).doubleValue())
                .unwrap_or(0.0);
            if frames.iter().any(|frame| {
                (width - frame.size.width).abs() <= 2.0 && (height - frame.size.height).abs() <= 2.0
            }) {
                return true;
            }
        }
        false
    }

    pub fn display_id(screen: &NSScreen) -> i64 {
        match dict_get_str(&screen.deviceDescription(), "NSScreenNumber") {
            Some(value) => number(value).unsignedIntValue() as i64,
            None => 0,
        }
    }
}

fn number(obj: &AnyObject) -> &NSNumber {
    unsafe { &*(obj as *const AnyObject as *const NSNumber) }
}

fn dict_get<'a>(dict: &'a NSDictionary<AnyObject, AnyObject>, key: &str) -> Option<&'a AnyObject> {
    let key = ns(key);
    let value = unsafe { dict.objectForKey(as_any(&key)) }?;
    Some(unsafe { &*(Retained::as_ptr(&value) as *const AnyObject) })
}

fn dict_get_str<'a>(
    dict: &'a NSDictionary<objc2_foundation::NSString, AnyObject>,
    key: &str,
) -> Option<&'a AnyObject> {
    let key = ns(key);
    let value = dict.objectForKey(&key)?;
    Some(unsafe { &*(Retained::as_ptr(&value) as *const AnyObject) })
}
