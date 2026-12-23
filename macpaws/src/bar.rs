//! The floating bar: one borderless panel, custom drawn, no helper processes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, AllocAnyThread, ClassType, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSBackingStoreType, NSBezierPath, NSColor, NSCompositingOperation, NSEvent,
    NSGradient, NSGraphicsContext, NSImage, NSImageScaling, NSImageView, NSLineBreakMode, NSMenu,
    NSMenuItem, NSPanel, NSScreen, NSShadow, NSStatusWindowLevel, NSTextAlignment, NSTextField,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindingRule, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_av_foundation::{AVPlayerItem, AVPlayerLayer, AVPlayerLooper, AVQueuePlayer};
use objc2_foundation::{
    ns_string, MainThreadMarker, NSArray, NSObjectProtocol, NSPoint, NSRect, NSSize, NSTimer,
};

use crate::config::{Background, Config, Edge, Item, Widget};
use crate::util;
use crate::{actions, apps, settings, store};

pub const INSET: f64 = 26.0;

thread_local! {
    static PANEL: RefCell<Option<Retained<NSPanel>>> = const { RefCell::new(None) };
    static BAR: RefCell<Option<Retained<BarView>>> = const { RefCell::new(None) };
    static ITEMS: RefCell<Vec<Retained<BarItemView>>> = const { RefCell::new(Vec::new()) };
    static MEDIA: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
    static TIMER: RefCell<Option<Retained<NSTimer>>> = const { RefCell::new(None) };
    static WATCHER: RefCell<Option<Retained<NSTimer>>> = const { RefCell::new(None) };
    static CURRENT_SCREEN: RefCell<Option<Retained<NSScreen>>> = const { RefCell::new(None) };
    static SHOW_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
    static LEAVE_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    static POINTER_INSIDE: Cell<bool> = const { Cell::new(true) };
    static MEDIA_KEY: RefCell<Option<(Background, String)>> = const { RefCell::new(None) };
    static PLAYER: RefCell<Option<Movie>> = const { RefCell::new(None) };
    static SEPARATOR: RefCell<Option<Retained<SeparatorView>>> = const { RefCell::new(None) };
    static HINT: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
    static BORDER: RefCell<Option<Retained<BorderView>>> = const { RefCell::new(None) };
    static WORLD: RefCell<Option<Retained<NSImage>>> = const { RefCell::new(None) };
    static STILL: RefCell<Option<(String, Option<Retained<NSImage>>)>> = const { RefCell::new(None) };
    static ICON_FILES: RefCell<HashMap<String, Retained<NSImage>>> =
        RefCell::new(HashMap::new());
    static COMMAND: RefCell<Option<Retained<CommandButton>>> = const { RefCell::new(None) };
    static WIDGETS: RefCell<Vec<Retained<WidgetView>>> = const { RefCell::new(Vec::new()) };
}

/// Keeps the queue player, its looper and its layer alive together; dropping
/// any one of them stops the background video.
struct Movie {
    // The player and looper are never read again; they are held so ARC does
    // not tear them down while the video is on screen.
    #[allow(dead_code)]
    player: Retained<AVQueuePlayer>,
    #[allow(dead_code)]
    looper: Retained<AVPlayerLooper>,
    layer: Retained<AVPlayerLayer>,
}

fn marker() -> MainThreadMarker {
    MainThreadMarker::new().expect("MacPaws runs on the main thread")
}

fn bar_rect(bounds: NSRect) -> NSRect {
    util::inset(bounds, INSET, INSET)
}

fn pointer_near_bar() -> bool {
    let Some(panel) = panel() else { return false };
    let pointer = NSEvent::mouseLocation();
    util::rect_contains(util::inset(panel.frame(), -28.0, -28.0), pointer)
}

fn show_override_active() -> bool {
    SHOW_UNTIL.with(|until| match until.get() {
        Some(deadline) => Instant::now() < deadline,
        None => false,
    })
}

/// The Swift bar lets clicks through its 26 pt transparent padding, and while
/// auto-hide has faded it out; `hitTest:` uses this to mirror that.
fn can_interact() -> bool {
    if !store::with_config(|config| config.auto_hide) {
        return true;
    }
    pointer_near_bar() || show_override_active()
}

// MARK: - Public API

pub fn start(_mtm: MainThreadMarker) {
    if PANEL.with(|panel| panel.borrow().is_some()) {
        show();
        return;
    }
    create_panel();
    layout_panel();
    show();
    sync_timer();
    sync_watcher();
}

pub fn show() {
    if PANEL.with(|panel| panel.borrow().is_none()) {
        create_panel();
    }
    SHOW_UNTIL.with(|until| until.set(Some(Instant::now() + Duration::from_millis(2500))));
    LEAVE_AT.with(|left| left.set(None));
    POINTER_INSIDE.with(|inside| inside.set(true));
    if let Some(panel) = panel() {
        panel.setAlphaValue(1.0);
        layout_panel();
        panel.orderFrontRegardless();
    }
    if let Some(bar) = bar() {
        bar.setNeedsDisplay(true);
    }
}

pub fn hide() {
    if let Some(panel) = panel() {
        panel.orderOut(None);
    }
    hide_now();
}

/// Whether the bar's panel is on screen right now.
pub fn visible() -> bool {
    panel().is_some_and(|panel| panel.isVisible())
}

/// The bar has been away long enough: fade it out and stop accepting clicks.
fn hide_now() {
    LEAVE_AT.with(|left| left.set(None));
    POINTER_INSIDE.with(|inside| inside.set(false));
}

pub fn reload() {
    let Some(bar) = bar() else {
        return;
    };
    bar.reload_contents();
    layout_panel();
    bar.setNeedsDisplay(true);
    // Turning auto-hide off must bring a faded-out bar back, since the panel
    // no longer relies on `ignoresMouseEvents` to disappear.
    if !store::with_config(|config| config.auto_hide) {
        if let Some(panel) = panel() {
            if panel.alphaValue() < 1.0 {
                panel.setAlphaValue(1.0);
            }
        }
    }
    sync_timer();
}

/// Re-lays out and redraws the bar without rebuilding its views; used while a
/// setting is being dragged, where a full rebuild per slider step would be
/// needless work.
pub fn refresh() {
    layout_panel();
    if let Some(bar) = bar() {
        bar.setNeedsDisplay(true);
    }
    BORDER.with(|slot| {
        if let Some(border) = slot.borrow().as_ref() {
            border.setNeedsDisplay(true);
        }
    });
}

pub fn sync_timer() {
    let config = store::current();
    let multiple_screens = NSScreen::screens(marker()).len() > 1;
    let needed = config.auto_hide || (config.follow_pointer && multiple_screens);

    TIMER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if !needed {
            if let Some(timer) = slot.take() {
                timer.invalidate();
            }
            return;
        }
        if slot.is_some() {
            return;
        }
        let Some(bar) = bar() else { return };
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                0.12,
                util::obj_ref(&*bar),
                sel!(tick:),
                None,
                true,
            )
        };
        timer.setTolerance(0.06);
        *slot = Some(timer);
    });
}

/// Hot config reload needs a clock of its own: the auto-hide tick only exists
/// when auto-hide or multi-display following needs it, and the default config
/// has neither. One `stat` a second is cheap enough to always run.
fn sync_watcher() {
    WATCHER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_some() {
            return;
        }
        let Some(bar) = bar() else { return };
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                1.0,
                util::obj_ref(&*bar),
                sel!(watch:),
                None,
                true,
            )
        };
        timer.setTolerance(0.5);
        *slot = Some(timer);
    });
}

pub fn layout_panel() {
    let (Some(panel), Some(bar)) = (panel(), bar()) else {
        return;
    };
    let config = store::current();
    let Some(screen) = target_screen(config.follow_pointer) else {
        return;
    };
    CURRENT_SCREEN.with(|current| *current.borrow_mut() = Some(screen.clone()));

    let visible = screen.visibleFrame();
    let (width, height, x, y) = match config.edge {
        Edge::Bottom => {
            let width =
                (visible.size.width * config.width_fraction).clamp(280.0, visible.size.width);
            (
                width + INSET * 2.0,
                config.bar_height + INSET * 2.0,
                visible.origin.x + (visible.size.width - width) / 2.0,
                visible.origin.y + config.margin - INSET,
            )
        }
        Edge::Left => {
            let height =
                (visible.size.height * config.width_fraction).clamp(280.0, visible.size.height);
            (
                config.bar_height + INSET * 2.0,
                height + INSET * 2.0,
                visible.origin.x + config.margin - INSET,
                visible.origin.y + (visible.size.height - height) / 2.0,
            )
        }
        Edge::Right => {
            let height =
                (visible.size.height * config.width_fraction).clamp(280.0, visible.size.height);
            (
                config.bar_height + INSET * 2.0,
                height + INSET * 2.0,
                visible.origin.x + visible.size.width - config.bar_height - config.margin - INSET,
                visible.origin.y + (visible.size.height - height) / 2.0,
            )
        }
    };

    let width = width.min(visible.size.width);
    let height = height.min(visible.size.height);
    let x = x.clamp(
        visible.origin.x - INSET,
        visible.origin.x + visible.size.width - width + INSET,
    );
    let y = y.clamp(
        visible.origin.y - INSET,
        visible.origin.y + visible.size.height - height + INSET,
    );

    let frame = util::rect(x, y, width, height);
    if !rect_equal(panel.frame(), frame) {
        panel.setFrame_display(frame, true);
    }
    let bar_frame = util::rect(0.0, 0.0, width, height);
    if !rect_equal(bar.frame(), bar_frame) {
        bar.setFrame(bar_frame);
    }
    bar.layout_items();
}

fn rect_equal(a: NSRect, b: NSRect) -> bool {
    (a.origin.x - b.origin.x).abs() < 0.01
        && (a.origin.y - b.origin.y).abs() < 0.01
        && (a.size.width - b.size.width).abs() < 0.01
        && (a.size.height - b.size.height).abs() < 0.01
}

fn panel() -> Option<Retained<NSPanel>> {
    PANEL.with(|panel| panel.borrow().clone())
}

fn bar() -> Option<Retained<BarView>> {
    BAR.with(|bar| bar.borrow().clone())
}

fn target_screen(follow_pointer: bool) -> Option<Retained<NSScreen>> {
    let mtm = marker();
    let screens = NSScreen::screens(mtm);
    let current = CURRENT_SCREEN.with(|screen| screen.borrow().clone());
    let fallback = || -> Option<Retained<NSScreen>> {
        if let Some(screen) = current.clone() {
            return Some(screen);
        }
        if let Some(screen) = NSScreen::mainScreen(mtm) {
            return Some(screen);
        }
        screens.iter().next()
    };

    if follow_pointer {
        let point = NSEvent::mouseLocation();
        let hit = screens
            .iter()
            .find(|screen| util::rect_contains(screen.frame(), point));
        return hit.or_else(fallback);
    }
    fallback()
}

fn create_panel() {
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(marker()),
        util::rect(0.0, 0.0, 720.0, 120.0),
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setFloatingPanel(true);
    panel.setLevel(NSStatusWindowLevel);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setHidesOnDeactivate(false);
    panel.setMovable(false);
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setBecomesKeyOnlyIfNeeded(true);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );

    let view = BarView::make();
    panel.setContentView(Some(&view));
    PANEL.with(|slot| *slot.borrow_mut() = Some(panel));
    BAR.with(|slot| *slot.borrow_mut() = Some(view));
}

// MARK: - Background painting

pub fn paint_background(config: &Config, bounds: NSRect, radius: f64) {
    let clip = util::rounded(bounds, radius);
    let graphics = NSGraphicsContext::currentContext();
    if let Some(context) = graphics.as_ref() {
        context.saveGraphicsState();
    }
    clip.addClip();

    match config.background {
        Background::Color => {
            util::color(&config.color_hex, config.opacity).setFill();
            NSBezierPath::fillRect(bounds);
        }
        Background::Gradient => {
            let start = util::color(&config.gradient_start, config.opacity);
            let end = util::color(&config.gradient_end, config.opacity);

            if let Some(gradient) =
                NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &start, &end)
            {
                gradient.drawInRect_angle(bounds, config.gradient_angle);
            }
        }
        Background::Image => {
            // Swift paints a dim black plate under the still, then the image
            // itself on top. Drawing it here (rather than with a subview)
            // keeps the configured opacity and the aspect fill intact.
            util::color("#000000", 0.3).setFill();
            NSBezierPath::fillRect(bounds);
            if let Some(image) = load_image(&config.media_path) {
                draw_cover(&image, bounds, config.opacity);
            }
        }
        Background::Video => {
            NSColor::blackColor().setFill();
            NSBezierPath::fillRect(bounds);
        }
    }

    if let Some(context) = graphics.as_ref() {
        context.restoreGraphicsState();
    }
}

/// Still backgrounds are drawn on every invalidation, so the decoded image is
/// kept; only a path change re-reads the file.
fn load_image(path: &str) -> Option<Retained<NSImage>> {
    if path.is_empty() {
        return None;
    }
    let cached = STILL.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(key, _)| key == path)
            .and_then(|(_, image)| image.clone())
    });
    if let Some(image) = cached {
        return Some(image);
    }
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &util::ns(path));
    STILL.with(|slot| *slot.borrow_mut() = Some((path.to_string(), image.clone())));
    image
}

/// The centred rect that fills `bounds` without distorting the source.
fn cover_frame(source: NSSize, bounds: NSRect) -> NSRect {
    if source.width <= 0.0
        || source.height <= 0.0
        || bounds.size.width <= 0.0
        || bounds.size.height <= 0.0
    {
        return bounds;
    }
    let scale = (bounds.size.width / source.width).max(bounds.size.height / source.height);
    let width = source.width * scale;
    let height = source.height * scale;
    util::rect(
        bounds.origin.x + (bounds.size.width - width) / 2.0,
        bounds.origin.y + (bounds.size.height - height) / 2.0,
        width,
        height,
    )
}

fn draw_cover(image: &NSImage, bounds: NSRect, alpha: f64) {
    let dest = cover_frame(image.size(), bounds);
    image.drawInRect_fromRect_operation_fraction(
        dest,
        util::rect(0.0, 0.0, 0.0, 0.0),
        NSCompositingOperation::SourceOver,
        alpha,
    );
}

fn media_view(config: &Config, frame: NSRect) -> Option<Retained<NSView>> {
    if config.background != Background::Video {
        return None;
    }
    let mtm = marker();

    let container = NSView::initWithFrame(
        NSView::alloc(marker()),
        util::rect(0.0, 0.0, frame.size.width, frame.size.height),
    );
    container.setWantsLayer(true);
    if let Some(layer) = container.layer() {
        layer.setCornerRadius(config.corner_radius);
        layer.setMasksToBounds(true);
    }

    if config.media_path.to_lowercase().ends_with(".gif") {
        if let Some(image) = load_image(&config.media_path) {
            let view = NSImageView::imageViewWithImage(&image, mtm);
            view.setAnimates(true);
            view.setImageScaling(NSImageScaling::ScaleAxesIndependently);
            view.setFrame(cover_frame(image.size(), container.bounds()));
            container.addSubview(&view);
        }
    } else {
        play_movie(&container, config);
    }
    Some(container)
}

/// Plays the clip on a queue player with a looper, as the Swift view did, so
/// there is no observer to leak and nothing to restart by hand.
fn play_movie(container: &NSView, config: &Config) {
    let Some(layer) = container.layer() else {
        return;
    };
    let path = config.media_path.clone();
    if !std::path::Path::new(&path).exists() {
        return;
    }
    let url = objc2_foundation::NSURL::fileURLWithPath(&util::ns(&path));
    let item = unsafe { AVPlayerItem::initWithURL(AVPlayerItem::alloc(marker()), &url) };
    let player =
        unsafe { AVQueuePlayer::queuePlayerWithItems(&NSArray::<AVPlayerItem>::new(), marker()) };
    unsafe { player.setMuted(true) };
    let player_layer = unsafe { AVPlayerLayer::playerLayerWithPlayer(Some(&player)) };
    unsafe {
        player_layer.setVideoGravity(ns_string!("AVLayerVideoGravityResizeAspectFill"));
        player_layer.setFrame(container.bounds());
    }
    layer.addSublayer(&player_layer);
    let looper = unsafe { AVPlayerLooper::playerLooperWithPlayer_templateItem(&player, &item) };
    unsafe { player.play() };
    PLAYER.with(|slot| {
        *slot.borrow_mut() = Some(Movie {
            player,
            looper,
            layer: player_layer,
        })
    });
}

/// Stops the movie and drops its views. Safe to call when none exists.
fn clear_media() {
    PLAYER.with(|slot| {
        slot.borrow_mut().take();
    });
    MEDIA.with(|media| {
        if let Some(view) = media.borrow_mut().take() {
            view.removeFromSuperview();
        }
    });
    MEDIA_KEY.with(|key| {
        key.borrow_mut().take();
    });
}

// MARK: - Bar view

#[derive(Default)]
struct BarIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBBarView"]
    #[ivars = BarIvars]
    struct BarView;

    impl BarView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let bar = bar_rect(bounds);

            store::with_config(|config| {
                if config.glow {
                    let graphics = NSGraphicsContext::currentContext();
                    if let Some(context) = graphics.as_ref() {
                        context.saveGraphicsState();
                    }
                    let effect = config.glow_strength.clamp(0.0, 1.0);
                    let shadow = NSShadow::new();
                    shadow.setShadowBlurRadius(26.0 * effect);
                    shadow.setShadowOffset(util::size(0.0, -10.0 * effect));
                    shadow.setShadowColor(Some(&util::color("#000000", 0.45 * effect)));
                    shadow.set();
                    util::color(&config.gradient_end, 1.0).setFill();
                    util::rounded(bar, config.corner_radius).fill();
                    if let Some(context) = graphics.as_ref() {
                        context.restoreGraphicsState();
                    }
                }

                paint_background(config, bar, config.corner_radius);
            });
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            self.layout_items();
        }

        #[unsafe(method(tick:))]
        fn tick(&self, _timer: &NSTimer) {
            self.on_tick();
        }

        #[unsafe(method(watch:))]
        fn watch(&self, _timer: &NSTimer) {
            if store::reload_if_changed() {
                reload();
            }
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<NonNull<NSView>> {
            if !can_interact() {
                return None;
            }
            // `point` arrives in the superview's (the window's) coordinates.
            let local = match unsafe { self.superview() } {
                Some(superview) => self.convertPoint_fromView(point, Some(&superview)),
                None => point,
            };
            if !util::rect_contains(bar_rect(self.bounds()), local) {
                return None;
            }
            // `Retained` can't be a `define_class!` return type, so pass the
            // borrowed object pointer straight through, as AppKit expects.
            let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: point] };
            NonNull::new(hit)
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, event: Option<&NSEvent>) -> objc2::runtime::Bool {
            use objc2::runtime::Bool;
            let Some(event) = event else {
                return Bool::YES;
            };
            if !can_interact() {
                return Bool::NO;
            }
            let local = self.convertPoint_fromView(event.locationInWindow(), None);
            Bool::new(util::rect_contains(bar_rect(self.bounds()), local))
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.show_menu(event);
        }

        #[unsafe(method(openSettings:))]
        fn menu_open_settings(&self, _sender: &AnyObject) {
            settings::show();
        }

        #[unsafe(method(showBar:))]
        fn menu_show_bar(&self, _sender: &AnyObject) {
            show();
        }

        #[unsafe(method(pinApp:))]
        fn menu_pin_app(&self, _sender: &AnyObject) {
            if let Some(path) = actions::pick_file("Pin an app", false, Some("/Applications")) {
                let title = apps::title_for(crate::config::ItemKind::App, &path);
                store::pin(Item::new(crate::config::ItemKind::App, path, title));
                reload();
            }
        }

        #[unsafe(method(toggleAutoHide:))]
        fn menu_toggle_auto_hide(&self, _sender: &AnyObject) {
            store::update(|c| c.auto_hide = !c.auto_hide);
            reload();
        }

        #[unsafe(method(quitApp:))]
        fn menu_quit(&self, _sender: &AnyObject) {
            objc2_app_kit::NSApplication::sharedApplication(marker()).terminate(None);
        }
    }
);

impl BarView {
    fn make() -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, 720.0, 120.0);
        let view: Retained<Self> =
            unsafe { msg_send![Self::alloc(marker()), initWithFrame: frame] };
        view.reload_contents();
        view
    }

    fn reload_contents(&self) {
        let mtm = marker();
        let config = store::current();
        let bar = bar_rect(self.bounds());

        ITEMS.with(|items| {
            for view in items.borrow_mut().drain(..) {
                view.removeFromSuperview();
            }
        });
        SEPARATOR.with(|slot| {
            if let Some(view) = slot.borrow_mut().take() {
                view.removeFromSuperview();
            }
        });
        HINT.with(|slot| {
            if let Some(view) = slot.borrow_mut().take() {
                view.removeFromSuperview();
            }
        });
        BORDER.with(|slot| {
            if let Some(view) = slot.borrow_mut().take() {
                view.removeFromSuperview();
            }
        });

        COMMAND.with(|slot| {
            if let Some(view) = slot.borrow_mut().take() {
                view.removeFromSuperview();
            }
        });
        WIDGETS.with(|slot| {
            for view in slot.borrow_mut().drain(..) {
                view.removeFromSuperview();
            }
        });

        // Launch and activation notifications refresh the bar; reuse the same
        // movie across those so the background keeps playing instead of
        // restarting. Only a background or file change rebuilds it.
        let keep_media = MEDIA_KEY.with(|key| {
            key.borrow().as_ref().is_some_and(|(kind, path)| {
                *kind == config.background && *path == config.media_path
            })
        });
        if !keep_media {
            clear_media();
            if let Some(view) = media_view(&config, bar) {
                view.setFrame(bar);
                self.addSubview(&view);
                MEDIA.with(|slot| *slot.borrow_mut() = Some(view));
                MEDIA_KEY.with(|key| {
                    *key.borrow_mut() = Some((config.background, config.media_path.clone()))
                });
            }
        }

        let running = if config.show_running {
            let own = apps::own_bundle_id();
            let pinned: Vec<String> = config
                .items
                .iter()
                .filter(|item| item.kind == crate::config::ItemKind::App)
                .filter_map(|item| apps::bundle_id_for_path(&item.value))
                .collect();
            apps::running_apps(own.as_deref())
                .into_iter()
                .filter(|app| match &app.bundle_id {
                    Some(id) => !pinned.contains(id),
                    None => true,
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };

        let horizontal = config.edge == Edge::Bottom;
        // `fitted_item_size` removes the 32 pt horizontal padding itself, so
        // feed it the full bar length (as Swift's GeometryReader did).
        let length = if horizontal {
            bar.size.width
        } else {
            bar.size.height
        };
        let cell_size = config.fitted_item_size(length, config.items.len() + running.len() + 1);

        let mut views: Vec<Retained<BarItemView>> = Vec::new();
        for (index, item) in config.items.iter().enumerate() {
            let title = item.display_title();
            let view = BarItemView::make(
                mtm,
                index,
                false,
                0,
                &title,
                pinned_icon(item),
                &config,
                cell_size,
            );
            util::set_tooltip(&view, &title);
            self.addSubview(&view);
            views.push(view);
        }
        for (index, app) in running.iter().enumerate() {
            let icon = app
                .path
                .as_deref()
                .and_then(apps::icon_for_path)
                .or_else(|| Some(world_icon()));
            let view = BarItemView::make(
                mtm, index, true, app.pid, &app.name, icon, &config, cell_size,
            );
            util::set_tooltip(&view, &app.name);
            self.addSubview(&view);
            views.push(view);
        }

        if config.separator && !config.items.is_empty() && !running.is_empty() {
            let separator = SeparatorView::make(mtm);
            self.addSubview(&separator);
            SEPARATOR.with(|slot| *slot.borrow_mut() = Some(separator));
        }
        if views.is_empty() {
            let hint = make_hint(mtm);
            self.addSubview(&hint);
            HINT.with(|slot| *slot.borrow_mut() = Some(hint));
        }

        ITEMS.with(|slot| *slot.borrow_mut() = views);

        // Custom widgets and buttons take the end of the row, next to the
        // command button. Each one is a small rounded button.
        let mut widget_views: Vec<Retained<WidgetView>> = Vec::new();
        for (index, widget) in config.widgets.iter().enumerate() {
            let view = WidgetView::make(mtm, index, widget, &config);
            self.addSubview(&view);
            widget_views.push(view);
        }
        WIDGETS.with(|slot| *slot.borrow_mut() = widget_views);

        // The command button is its own view, so the item maths below only has
        // to leave it a cell at the end of the bar.
        if config.command_button {
            let button = CommandButton::make(mtm);
            self.addSubview(&button);
            COMMAND.with(|slot| *slot.borrow_mut() = Some(button));
        }

        self.layout_items();

        // Added last so the hairline edge sits above a video or GIF background.
        if config.border {
            let border = BorderView::make(mtm);
            border.setFrame(bar);
            self.addSubview(&border);
            BORDER.with(|slot| *slot.borrow_mut() = Some(border));
        }
    }

    fn layout_items(&self) {
        let config = store::current();
        let bounds = self.bounds();
        let bar = bar_rect(bounds);
        let count = ITEMS.with(|items| items.borrow().len());
        let horizontal = config.edge == Edge::Bottom;
        let length = if horizontal {
            bar.size.width
        } else {
            bar.size.height
        };
        // The command button counts as one more cell, so a full bar still fits.
        let cells = count + usize::from(config.command_button);
        let cell_size = config.fitted_item_size(length, cells);
        let label_extra = if config.show_labels {
            config.label_size + 6.0
        } else {
            8.0
        };
        let unit = cell_size + 12.0;
        let cross = cell_size + label_extra + 4.0;
        let spacing = config.item_spacing;

        // Widgets sit at the far end, before the command button, so their
        // width comes out of the item area and the row still fits.
        let widget_widths: Vec<f64> = WIDGETS.with(|slot| {
            slot.borrow()
                .iter()
                .map(|view| view.preferred_width())
                .collect()
        });
        let widgets_span = if widget_widths.is_empty() {
            0.0
        } else {
            widget_widths.iter().sum::<f64>() + spacing * (widget_widths.len() - 1) as f64 + spacing
        };

        // The command button keeps a cell of its own at the far end, so the
        // icons centre in the space that is left rather than under it.
        let reserved = if config.command_button {
            unit + spacing
        } else {
            0.0
        };
        let mut inner = util::rect(
            bar.origin.x + 16.0,
            bar.origin.y,
            (bar.size.width - 32.0).max(0.0),
            bar.size.height,
        );
        if horizontal {
            inner.size.width = (inner.size.width - reserved - widgets_span).max(0.0);
        } else {
            inner.origin.y += reserved + widgets_span;
            inner.size.height = (inner.size.height - reserved - widgets_span).max(0.0);
        }
        // Swift draws a thin capsule between the pinned items and the running
        // apps, so it takes one extra gap and one point of length.
        let pinned = config.items.len().min(count);
        let separated = pinned > 0 && count > pinned;
        let extra = if separated { spacing + 1.0 } else { 0.0 };
        let total = unit * count as f64 + spacing * (count.saturating_sub(1)) as f64 + extra;
        let mut cursor = if horizontal {
            inner.origin.x + (inner.size.width - total) / 2.0
        } else {
            inner.origin.y + (inner.size.height - total) / 2.0
        };
        let thickness = (cell_size * 0.6).max(1.0);

        ITEMS.with(|items| {
            for (index, view) in items.borrow().iter().enumerate() {
                if separated && index == pinned {
                    let frame = if horizontal {
                        util::rect(
                            cursor,
                            inner.origin.y + (inner.size.height - thickness) / 2.0,
                            1.0,
                            thickness,
                        )
                    } else {
                        util::rect(
                            inner.origin.x + (inner.size.width - thickness) / 2.0,
                            cursor,
                            thickness,
                            1.0,
                        )
                    };
                    SEPARATOR.with(|slot| {
                        if let Some(separator) = slot.borrow().as_ref() {
                            separator.setFrame(frame);
                        }
                    });
                    cursor += 1.0 + spacing;
                }
                let (x, y) = if horizontal {
                    (cursor, inner.origin.y + (inner.size.height - cross) / 2.0)
                } else {
                    (inner.origin.x + (inner.size.width - unit) / 2.0, cursor)
                };
                view.setFrame(util::rect(x, y, unit, cross));
                view.ivars().cell_size.set(cell_size);
                view.layout_by_hand();
                cursor += unit + spacing;
            }
        });

        COMMAND.with(|slot| {
            if let Some(button) = slot.borrow().as_ref() {
                let frame = if horizontal {
                    util::rect(
                        bar.origin.x + bar.size.width - 16.0 - unit,
                        inner.origin.y + (inner.size.height - cross) / 2.0,
                        unit,
                        cross,
                    )
                } else {
                    util::rect(
                        inner.origin.x + (inner.size.width - unit) / 2.0,
                        bar.origin.y + 16.0,
                        unit,
                        cross,
                    )
                };
                button.setFrame(frame);
                button.ivars().cell_size.set(cell_size);
                button.layout_by_hand();
            }
        });

        WIDGETS.with(|slot| {
            let views = slot.borrow();
            if views.is_empty() {
                return;
            }
            let height = (cell_size * 0.72).clamp(22.0, 34.0);
            let mut end = if horizontal {
                bar.origin.x + bar.size.width - 16.0 - reserved
            } else {
                bar.origin.y + 16.0 + cross.max(reserved) + spacing
            };
            for (view, width) in views.iter().zip(widget_widths.iter()) {
                if horizontal {
                    let x = end - width;
                    view.setFrame(util::rect(
                        x,
                        bar.origin.y + (bar.size.height - height) / 2.0,
                        *width,
                        height,
                    ));
                    end = x - spacing;
                } else {
                    view.setFrame(util::rect(
                        inner.origin.x + (inner.size.width - width) / 2.0,
                        end,
                        *width,
                        height,
                    ));
                    end += height + spacing;
                }
                view.layout_by_hand();
            }
        });

        BORDER.with(|slot| {
            if let Some(border) = slot.borrow().as_ref() {
                border.setFrame(bar);
            }
        });

        HINT.with(|slot| {
            if let Some(hint) = slot.borrow().as_ref() {
                let size = hint.frame().size;
                hint.setFrame(util::rect(
                    bar.origin.x + (bar.size.width - size.width) / 2.0,
                    bar.origin.y + (bar.size.height - size.height) / 2.0,
                    size.width,
                    size.height,
                ));
            }
        });

        MEDIA.with(|media| {
            if let Some(view) = media.borrow().as_ref() {
                view.setFrame(bar);
                if let Some(layer) = view.layer() {
                    layer.setCornerRadius(config.corner_radius);
                }
                for sub in view.subviews().iter() {
                    if sub.isKindOfClass(NSImageView::class()) {
                        let image_view =
                            unsafe { &*(Retained::as_ptr(&sub) as *const NSImageView) };
                        if let Some(image) = image_view.image() {
                            sub.setFrame(cover_frame(image.size(), view.bounds()));
                        }
                    }
                }
            }
        });
        PLAYER.with(|slot| {
            if let Some(movie) = slot.borrow().as_ref() {
                movie
                    .layer
                    .setFrame(util::rect(0.0, 0.0, bar.size.width, bar.size.height));
            }
        });
    }

    fn on_tick(&self) {
        // Widgets read their values on a worker; each tick only copies what is
        // already known, so the bar never waits for `date` or the weather.
        crate::widgets::tick();
        self.refresh_widgets();

        // The tick runs several times a second, so it reads the few fields it
        // needs instead of cloning the whole config.
        let (follow_pointer, auto_hide, animations, hide_delay) = store::with_config(|config| {
            (
                config.follow_pointer,
                config.auto_hide,
                config.animations,
                config.hide_delay.max(0.0),
            )
        });
        if follow_pointer {
            let before = CURRENT_SCREEN.with(|screen| screen.borrow().as_ref().map(|s| s.frame()));
            let after = target_screen(true).map(|screen| screen.frame());
            if before != after {
                layout_panel();
            }
        }

        if !auto_hide {
            POINTER_INSIDE.with(|inside| inside.set(true));
            LEAVE_AT.with(|left| left.set(None));
            return;
        }
        let Some(panel) = panel() else { return };
        if !panel.isVisible() {
            LEAVE_AT.with(|left| left.set(None));
            POINTER_INSIDE.with(|inside| inside.set(false));
        }

        // Fade only after the configured delay, so brushing past the bar does
        // not make it disappear straight away.
        let inside = pointer_near_bar() || show_override_active();
        if inside {
            LEAVE_AT.with(|left| left.set(None));
            POINTER_INSIDE.with(|state| state.set(true));
        } else if POINTER_INSIDE.with(|state| state.get()) {
            let delay = hide_delay;
            let left = LEAVE_AT.with(|slot| slot.get());
            match left {
                None => {
                    LEAVE_AT.with(|slot| slot.set(Some(Instant::now())));
                    if delay <= 0.0 {
                        hide_now();
                    }
                }
                Some(started) => {
                    if started.elapsed().as_secs_f64() >= delay {
                        hide_now();
                    }
                }
            }
        }

        let target = if POINTER_INSIDE.with(|state| state.get()) {
            1.0
        } else {
            0.0
        };
        let current = panel.alphaValue();
        if animations {
            let step = 0.16;
            let next = if current < target {
                (current + step).min(target)
            } else {
                (current - step).max(target)
            };
            if (next - current).abs() > 0.001 {
                panel.setAlphaValue(next);
            }
        } else if (current - target).abs() > 0.001 {
            panel.setAlphaValue(target);
        }
    }

    /// Copies any value the widget worker has finished reading onto the bar.
    fn refresh_widgets(&self) {
        if WIDGETS.with(|slot| slot.borrow().is_empty()) {
            return;
        }
        WIDGETS.with(|slot| {
            for view in slot.borrow().iter() {
                view.refresh_text();
            }
        });
    }

    fn show_menu(&self, event: &NSEvent) {
        let mtm = marker();
        let menu = NSMenu::new(mtm);
        let config = store::current();

        let entries: [(&str, objc2::runtime::Sel); 4] = [
            ("Open MacPaws…", sel!(openSettings:)),
            ("Show the bar", sel!(showBar:)),
            ("Pin an app…", sel!(pinApp:)),
            ("Auto-hide the bar", sel!(toggleAutoHide:)),
        ];
        for (title, action) in entries {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(marker()),
                    &util::ns(title),
                    Some(action),
                    ns_string!(""),
                )
            };
            if action == sel!(toggleAutoHide:) {
                item.setState(if config.auto_hide { 1 } else { 0 });
            }
            unsafe { item.setTarget(Some(util::obj_ref(self))) };
            menu.addItem(&item);
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let quit = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(marker()),
                &util::ns("Quit MacPaws"),
                Some(sel!(quitApp:)),
                ns_string!(""),
            )
        };
        unsafe { quit.setTarget(Some(util::obj_ref(self))) };
        menu.addItem(&quit);

        NSMenu::popUpContextMenu_withEvent_forView(&menu, event, self)
    }
}

// MARK: - Separator and empty hint

#[derive(Default)]
struct SeparatorIvars;

// A one-point capsule between the pinned items and the running apps. It is a
// view rather than part of `BarView`'s drawing so it stays above a video
// background.
define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBSeparatorView"]
    #[ivars = SeparatorIvars]
    struct SeparatorView;

    impl SeparatorView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let radius = bounds.size.width.min(bounds.size.height) / 2.0;
            store::with_config(|config| util::color(&config.accent_hex, 0.18)).setFill();
            util::rounded(bounds, radius).fill();
        }
    }
);

impl SeparatorView {
    fn make(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), initWithFrame: util::rect(0.0, 0.0, 0.0, 0.0)] }
    }
}

#[derive(Default)]
struct BorderIvars;

// The hairline edge of the bar: a view rather than part of the background
// drawing so it stays visible above a video or GIF.
define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBBorderView"]
    #[ivars = BorderIvars]
    struct BorderView;

    impl BorderView {
        // Clicks belong to the items and the bar underneath.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> Option<NonNull<NSView>> {
            None
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let radius = store::with_config(|config| config.corner_radius);

            // Bright at the top, almost gone at the bottom, as in Swift.
            let ring = util::rounded(bounds, radius);
            ring.appendBezierPath(&util::rounded(
                util::inset(bounds, 1.0, 1.0),
                (radius - 1.0).max(0.0),
            ));
            ring.setWindingRule(NSWindingRule::EvenOdd);
            ring.addClip();
            let top = util::color("#FFFFFF", 0.32);
            let bottom = util::color("#FFFFFF", 0.05);
            if let Some(gradient) =
                NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &top, &bottom)
            {
                gradient.drawInRect_angle(bounds, 270.0);
            }
        }
    }
);

impl BorderView {
    fn make(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), initWithFrame: util::rect(0.0, 0.0, 0.0, 0.0)] }
    }
}

fn make_hint(mtm: MainThreadMarker) -> Retained<NSView> {
    let container = NSView::initWithFrame(NSView::alloc(mtm), util::rect(0.0, 0.0, 0.0, 0.0));

    let icon = NSImageView::imageViewWithImage(
        &symbol("hand.point.up.left").unwrap_or_else(world_icon),
        mtm,
    );
    icon.setContentTintColor(Some(&util::color("#FFFFFF", 0.55)));
    icon.setFrame(util::rect(0.0, 1.0, 14.0, 14.0));
    container.addSubview(&icon);

    let text = "Right-click to open MacPaws and pin your first app";
    let label = NSTextField::labelWithString(&util::ns(text), mtm);
    label.setFont(Some(&util::font(11.0)));
    label.setTextColor(Some(&util::color("#FFFFFF", 0.55)));
    label.sizeToFit();
    let width = label.frame().size.width;
    label.setFrame(util::rect(22.0, 0.0, width, 16.0));
    container.addSubview(&label);

    container.setFrame(util::rect(0.0, 0.0, 22.0 + width, 16.0));
    container
}

fn pinned_icon(item: &Item) -> Option<Retained<NSImage>> {
    if let Some(path) = &item.icon_path {
        if let Some(image) = cached_icon_file(path) {
            return Some(image);
        }
    }
    match item.kind {
        crate::config::ItemKind::Url => symbol("link"),
        _ => item.path().and_then(apps::icon_for_path),
    }
}

fn cached_icon_file(path: &str) -> Option<Retained<NSImage>> {
    if let Some(cached) = ICON_FILES.with(|cache| cache.borrow().get(path).cloned()) {
        return Some(cached);
    }
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &util::ns(path))?;
    ICON_FILES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(path.to_string(), image.clone());
    });
    Some(image)
}

fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&util::ns(name), None)
}

/// The generic icon, looked up once: it is used by every item without an icon.
fn world_icon() -> Retained<NSImage> {
    if let Some(icon) = WORLD.with(|slot| slot.borrow().clone()) {
        return icon;
    }
    let icon = symbol("app.fill")
        .or_else(|| symbol("application"))
        .unwrap_or_else(|| NSImage::initWithSize(NSImage::alloc(), util::size(32.0, 32.0)));
    WORLD.with(|slot| *slot.borrow_mut() = Some(icon.clone()));
    icon
}

// MARK: - Item view

#[derive(Default)]
struct ItemIvars {
    index: Cell<usize>,
    running: Cell<bool>,
    pid: Cell<i32>,
    hovered: Cell<bool>,
    cell_size: Cell<f64>,
    title: RefCell<String>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBBarItemView"]
    #[ivars = ItemIvars]
    struct BarItemView;

    impl BarItemView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let show_labels = store::with_config(|config| config.show_labels);
            let bounds = self.bounds();
            if bounds.size.width <= 0.0 {
                return;
            }
            let cell_size = self.ivars().cell_size.get();
            let hovered = self.ivars().hovered.get();
            let running = self.ivars().running.get();
            if hovered {
                let tint = store::with_config(|config| {
                    let alpha = config.hover_opacity * if running { 0.75 } else { 1.0 };
                    util::color(&config.accent_hex, alpha)
                });
                tint.setFill();
                let highlight = util::rect(
                    (bounds.size.width - cell_size - 12.0) / 2.0,
                    bounds.size.height - cell_size - 12.0,
                    cell_size + 12.0,
                    cell_size + 12.0,
                );
                util::rounded(highlight, 10.0).fill();
            }
            if running && !show_labels {
                store::with_config(|config| {
                    util::color(&config.accent_hex, if hovered { 0.6 } else { 0.35 })
                })
                .setFill();
                let dot = util::rect(bounds.size.width / 2.0 - 1.5, 2.0, 3.0, 3.0);
                NSBezierPath::bezierPathWithOvalInRect(dot).fill();
            }
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            self.layout_by_hand();
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            for area in self.trackingAreas().iter() {
                self.removeTrackingArea(&area);
            }
            let options = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    options,
                    Some(util::obj_ref(self)),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hovered.set(true);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hovered.set(false);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> objc2::runtime::Bool {
            objc2::runtime::Bool::YES
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // Return (36) and Space (49) activate the focused item.
            let is_activate = event.keyCode() == 36 || event.keyCode() == 49;
            if is_activate {
                if self.ivars().running.get() {
                    apps::activate(self.ivars().pid.get());
                } else if let Some(item) = store::current().items.get(self.ivars().index.get()).cloned() {
                    actions::run(&item);
                }
                return;
            }
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if self.ivars().running.get() {
                apps::activate(self.ivars().pid.get());
            } else if let Some(item) = store::current().items.get(self.ivars().index.get()).cloned() {
                actions::run(&item);
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.show_menu(event);
        }

        #[unsafe(method(itemOpen:))]
        fn menu_open(&self, _sender: &AnyObject) {
            if let Some(item) = store::current().items.get(self.ivars().index.get()).cloned() {
                actions::run(&item);
            }
        }

        #[unsafe(method(itemReveal:))]
        fn menu_reveal(&self, _sender: &AnyObject) {
            if let Some(item) = store::current().items.get(self.ivars().index.get()).cloned() {
                actions::reveal(&item);
            }
        }

        #[unsafe(method(itemIcon:))]
        fn menu_icon(&self, _sender: &AnyObject) {
            if let Some(path) = actions::pick_file("Choose an icon", false, None) {
                if let Some(item) = store::current().items.get(self.ivars().index.get()) {
                    let id = item.id.clone();
                    store::update(|c| {
                        if let Some(found) = c.items.iter_mut().find(|entry| entry.id == id) {
                            found.icon_path = Some(path);
                        }
                    });
                    reload();
                }
            }
        }

        #[unsafe(method(itemRemove:))]
        fn menu_remove(&self, _sender: &AnyObject) {
            if let Some(item) = store::current().items.get(self.ivars().index.get()) {
                let id = item.id.clone();
                store::remove_item(&id);
                reload();
            }
        }

        #[unsafe(method(itemPin:))]
        fn menu_pin(&self, _sender: &AnyObject) {
            let name = self.ivars().title.borrow().clone();
            if let Some(app) = apps::running_apps(apps::own_bundle_id().as_deref())
                .into_iter()
                .find(|app| app.pid == self.ivars().pid.get())
            {
                let path = app
                    .path
                    .or_else(|| app.bundle_id.as_deref().and_then(apps::app_path_for_bundle_id));
                if let Some(path) = path {
                    store::pin(Item::new(crate::config::ItemKind::App, path, name));
                    reload();
                }
            }
        }

        #[unsafe(method(itemQuit:))]
        fn menu_quit(&self, _sender: &AnyObject) {
            apps::terminate(self.ivars().pid.get());
        }
    }
);

impl BarItemView {
    #[allow(clippy::too_many_arguments)]
    fn make(
        mtm: MainThreadMarker,
        index: usize,
        running: bool,
        pid: i32,
        title: &str,
        icon: Option<Retained<NSImage>>,
        config: &Config,
        cell_size: f64,
    ) -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, cell_size + 12.0, cell_size + 12.0);
        let view: Retained<Self> =
            unsafe { msg_send![Self::alloc(marker()), initWithFrame: frame] };
        view.ivars().index.set(index);
        view.ivars().running.set(running);
        view.ivars().pid.set(pid);
        view.ivars().cell_size.set(cell_size);
        *view.ivars().title.borrow_mut() = title.to_string();

        // Accessibility: expose the item to VoiceOver with a label and role.
        view.setAccessibilityLabel(Some(&util::ns(title)));
        view.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilityButtonRole }));
        // Focus ring so keyboard navigation is visible.
        view.setFocusRingType(objc2_app_kit::NSFocusRingType::Default);

        let icon_view = NSImageView::imageViewWithImage(&icon.unwrap_or_else(world_icon), mtm);
        icon_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        // Tints SF Symbols (the fallback icons) and leaves real app icons alone.
        icon_view.setContentTintColor(Some(&util::color("#FFFFFF", 0.85)));
        // AppKit asks the view under the pointer for its tool tip, so the
        // children need the same one as the row.
        util::set_tooltip(&icon_view, title);
        view.addSubview(&icon_view);

        if config.show_labels {
            let label = NSTextField::labelWithString(&util::ns(title), mtm);
            label.setFont(Some(&util::font(config.label_size)));
            label.setTextColor(Some(&util::color(&config.accent_hex, 0.75)));
            label.setAlignment(NSTextAlignment::Center);
            label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            util::set_tooltip(&label, title);
            view.addSubview(&label);
        }
        view
    }

    fn layout_by_hand(&self) {
        let (show_labels, label_size) =
            store::with_config(|config| (config.show_labels, config.label_size));
        let bounds = self.bounds();
        let cell_size = self.ivars().cell_size.get().max(12.0);
        let label_height = if show_labels { label_size + 6.0 } else { 8.0 };
        let icon_rect = util::rect(
            (bounds.size.width - cell_size) / 2.0,
            label_height,
            cell_size,
            cell_size,
        );
        let label_rect = util::rect(-10.0, 0.0, bounds.size.width + 20.0, label_height.max(12.0));
        for sub in self.subviews().iter() {
            if sub.isKindOfClass(NSImageView::class()) {
                sub.setFrame(icon_rect);
            } else if sub.isKindOfClass(NSTextField::class()) {
                sub.setFrame(label_rect);
            }
        }
    }

    fn show_menu(&self, event: &NSEvent) {
        let mtm = marker();
        let menu = NSMenu::new(mtm);
        let running = self.ivars().running.get();
        let mut entries: Vec<(&str, objc2::runtime::Sel)> = Vec::new();
        if running {
            entries.push(("Pin to bar", sel!(itemPin:)));
            entries.push(("Quit", sel!(itemQuit:)));
        } else {
            entries.push(("Open", sel!(itemOpen:)));
            entries.push(("Reveal in Finder", sel!(itemReveal:)));
            entries.push(("Set icon…", sel!(itemIcon:)));
            entries.push(("Remove from bar", sel!(itemRemove:)));
        }
        for (title, action) in entries {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(marker()),
                    &util::ns(title),
                    Some(action),
                    ns_string!(""),
                )
            };
            unsafe { item.setTarget(Some(util::obj_ref(self))) };
            menu.addItem(&item);
        }
        NSMenu::popUpContextMenu_withEvent_forView(&menu, event, self)
    }
}

// MARK: - Command button

#[derive(Default)]
struct CommandIvars {
    hovered: Cell<bool>,
    cell_size: Cell<f64>,
}

// The button that opens the command panel: one cell at the end of the bar,
// drawn in the accent colour and skipped by the item maths above.
define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBCommandButton"]
    #[ivars = CommandIvars]
    struct CommandButton;

    impl CommandButton {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            if bounds.size.width <= 0.0 || !self.ivars().hovered.get() {
                return;
            }
            let cell_size = self.ivars().cell_size.get();
            store::with_config(|config| {
                util::color(&config.accent_hex, config.hover_opacity).setFill();
                let highlight = util::rect(
                    (bounds.size.width - cell_size - 12.0) / 2.0,
                    bounds.size.height - cell_size - 12.0,
                    cell_size + 12.0,
                    cell_size + 12.0,
                );
                util::rounded(highlight, 10.0).fill();
            });
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            self.layout_by_hand();
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            for area in self.trackingAreas().iter() {
                self.removeTrackingArea(&area);
            }
            let options = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    options,
                    Some(util::obj_ref(self)),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hovered.set(true);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hovered.set(false);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            crate::cmdbar::toggle();
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let mtm = marker();
            let menu = NSMenu::new(mtm);
            let entries: [(&str, objc2::runtime::Sel); 3] = [
                ("Command panel", sel!(commandPanel:)),
                ("Command help", sel!(commandHelp:)),
                ("Settings…", sel!(commandSettings:)),
            ];
            for (title, action) in entries {
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(marker()),
                        &util::ns(title),
                        Some(action),
                        ns_string!(""),
                    )
                };
                unsafe { item.setTarget(Some(util::obj_ref(self))) };
                menu.addItem(&item);
            }
            NSMenu::popUpContextMenu_withEvent_forView(&menu, event, self)
        }

        #[unsafe(method(commandPanel:))]
        fn menu_panel(&self, _sender: &AnyObject) {
            crate::cmdbar::show();
        }

        #[unsafe(method(commandHelp:))]
        fn menu_help(&self, _sender: &AnyObject) {
            crate::cmdbar::run_line("help");
        }

        #[unsafe(method(commandSettings:))]
        fn menu_settings(&self, _sender: &AnyObject) {
            settings::show();
        }
    }
);

impl CommandButton {
    fn make(mtm: MainThreadMarker) -> Retained<Self> {
        let cell = store::with_config(|config| config.item_size).max(20.0);
        let frame = util::rect(0.0, 0.0, cell + 12.0, cell + 12.0);
        let view: Retained<Self> = unsafe { msg_send![Self::alloc(mtm), initWithFrame: frame] };
        view.ivars().cell_size.set(cell);

        let icon = symbol("terminal")
            .or_else(|| symbol("command"))
            .unwrap_or_else(world_icon);
        let icon_view = NSImageView::imageViewWithImage(&icon, mtm);
        icon_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        icon_view.setContentTintColor(Some(&util::color("#FFFFFF", 0.9)));
        util::set_tooltip(&icon_view, "Command panel");
        view.addSubview(&icon_view);
        util::set_tooltip(&view, "Command panel");
        view
    }

    /// Centres the glyph and takes the current accent colour.
    fn layout_by_hand(&self) {
        let bounds = self.bounds();
        let cell_size = self.ivars().cell_size.get().max(12.0);
        let icon_rect = util::rect(
            (bounds.size.width - cell_size) / 2.0,
            8.0,
            cell_size,
            cell_size,
        );
        let tint = store::with_config(|config| util::color(&config.accent_hex, 0.9));
        for sub in self.subviews().iter() {
            if !sub.isKindOfClass(NSImageView::class()) {
                continue;
            }
            sub.setFrame(icon_rect);
            let image_view = unsafe { &*(Retained::as_ptr(&sub) as *const NSImageView) };
            image_view.setContentTintColor(Some(&tint));
        }
    }
}

// MARK: - Custom widgets

/// A user's widget or button on the bar: a small rounded box with text. The
/// text is the live value for a clock or a weather widget, and the title for a
/// button. A click runs the widget's Barscript line through the command panel.
#[derive(Default)]
struct WidgetIvars {
    index: Cell<usize>,
    text: RefCell<String>,
    label: RefCell<Option<Retained<NSTextField>>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBWidgetView"]
    #[ivars = WidgetIvars]
    struct WidgetView;

    impl WidgetView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            util::color("#FFFFFF", 0.08).setFill();
            util::rounded(bounds, 8.0).fill();
            let outline = util::rounded(bounds, 8.0);
            outline.setLineWidth(1.0);
            util::color("#FFFFFF", 0.14).setStroke();
            outline.stroke();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            // The command is copied out first: `run_line` reads the config
            // again, and the store lock must not be held across it.
            let index = self.ivars().index.get();
            let command = store::with_config(|config| {
                config
                    .widgets
                    .get(index)
                    .map(|widget| widget.command.clone())
                    .unwrap_or_default()
            });
            if !command.trim().is_empty() {
                crate::cmdbar::run_line(&command);
            }
        }
    }

    unsafe impl NSObjectProtocol for WidgetView {}
);

impl WidgetView {
    fn make(
        mtm: MainThreadMarker,
        index: usize,
        widget: &Widget,
        config: &Config,
    ) -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, 80.0, 24.0);
        let view: Retained<Self> = unsafe { msg_send![Self::alloc(mtm), initWithFrame: frame] };
        view.ivars().index.set(index);

        let size = (config.label_size + 2.5).clamp(9.0, 14.0);
        let text = crate::widgets::shown(widget);
        let label = NSTextField::labelWithString(&util::ns(&text), mtm);
        label.setFont(Some(&util::bold_font(size)));
        label.setTextColor(Some(&util::color(&widget.color, 0.95)));
        label.setAlignment(NSTextAlignment::Center);
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        view.addSubview(&label);
        *view.ivars().label.borrow_mut() = Some(label);
        *view.ivars().text.borrow_mut() = text;
        view.layout_by_hand();

        let tooltip = if widget.command.trim().is_empty() {
            format!("{} ({})", widget.label(), widget.kind.name())
        } else {
            format!("{} → {}", widget.label(), widget.command)
        };
        util::set_tooltip(&view, &tooltip);
        view
    }

    /// Takes a fresher value from the cache; quiet when nothing changed.
    fn refresh_text(&self) {
        let index = self.ivars().index.get();
        let Some(widget) = store::with_config(|config| config.widgets.get(index).cloned()) else {
            return;
        };
        let text = crate::widgets::shown(&widget);
        if *self.ivars().text.borrow() == text {
            return;
        }
        if let Some(label) = self.ivars().label.borrow().as_ref() {
            label.setStringValue(&util::ns(&text));
        }
        *self.ivars().text.borrow_mut() = text;
        self.setNeedsDisplay(true);
    }

    /// Roughly the width the text needs; the bar lays the widgets out by hand.
    fn preferred_width(&self) -> f64 {
        let letters = self.ivars().text.borrow().chars().count() as f64;
        (letters * 7.4 + 22.0).clamp(46.0, 180.0)
    }

    fn layout_by_hand(&self) {
        let bounds = self.bounds();
        if let Some(label) = self.ivars().label.borrow().as_ref() {
            label.setFrame(util::rect(
                8.0,
                (bounds.size.height - 16.0) / 2.0,
                (bounds.size.width - 16.0).max(0.0),
                16.0,
            ));
        }
    }
}
