//! The settings window. Everything is an ordinary AppKit control, laid out by
//! hand so there is no layout engine and no SwiftUI runtime in the app.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{define_class, msg_send, sel, AllocAnyThread, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSBezierPath, NSButton, NSButtonType, NSCellImagePosition,
    NSColor, NSColorWell, NSDragOperation, NSDraggingInfo, NSEvent, NSImage, NSImageView,
    NSLineBreakMode, NSPopUpButton, NSScrollView, NSSlider, NSTextAlignment, NSTextField, NSView,
    NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSRect, NSString, NSTimer, NSURL};

use crate::config::{
    Background, Config, DockMode, Edge, Item, ItemAction, ItemKind, PanelPosition, PanelTheme,
    PRESETS,
};
use crate::util;
use crate::{actions, apps, bar, cmdbar, dock, store, sys};

const W_WIDTH: f64 = 900.0;
const W_HEIGHT: f64 = 660.0;
const PAD: f64 = 24.0;
const HEADER: f64 = 58.0;
const LABEL_X: f64 = PAD;
const CONTROL_X: f64 = PAD + 168.0;
const CONTROL_W: f64 = 300.0;
const VALUE_X: f64 = PAD + 480.0;

const F_OPACITY: isize = 1;
const F_ANGLE: isize = 2;
const F_HEIGHT: isize = 3;
const F_LENGTH: isize = 4;
const F_RADIUS: isize = 5;
const F_ITEM_SIZE: isize = 6;
const F_SPACING: isize = 7;
const F_MARGIN: isize = 8;
const F_LABEL_SIZE: isize = 9;
const F_HIDE_DELAY: isize = 10;
const F_HOVER: isize = 11;
const F_GLOW: isize = 12;
const F_PANEL_WIDTH: isize = 21;
const F_PANEL_HEIGHT: isize = 22;
const F_PANEL_FONT: isize = 23;
const F_PANEL_CORNER: isize = 24;
const F_PANEL_OPACITY: isize = 25;

const T_GLOW: isize = 101;
const T_ANIMATIONS: isize = 102;
const T_LABELS: isize = 103;
const T_AUTO_HIDE: isize = 104;
const T_FOLLOW: isize = 105;
const T_RUNNING: isize = 106;
const T_LOGIN: isize = 107;
const T_BORDER: isize = 108;
const T_SEPARATOR: isize = 109;
const T_COMMAND: isize = 110;
const T_PANEL_CHIPS: isize = 111;

const P_BACKGROUND: isize = 201;
const P_EDGE: isize = 202;
const P_DOCK: isize = 203;
const P_PANEL_POSITION: isize = 204;
const P_PANEL_THEME: isize = 205;

const C_FILL: isize = 301;
const C_START: isize = 302;
const C_END: isize = 303;
const C_ACCENT: isize = 304;
const C_PANEL: isize = 305;

const B_ADD_APP: isize = 401;
const B_ADD_FILE: isize = 402;
const B_ADD_FOLDER: isize = 403;
const B_ADD_LINK: isize = 404;
const B_CLEAR_MEDIA: isize = 406;
const B_SHOW_BAR: isize = 407;
const B_HIDE_BAR: isize = 408;
const B_LOGIN_SETTINGS: isize = 410;
const B_RESET: isize = 411;
const B_CLEAR_ITEMS: isize = 412;
const B_REPLAY: isize = 413;
const B_FINISH: isize = 414;
const B_FINE_TUNE: isize = 415;
const B_QUIT: isize = 416;
const B_IMAGE: isize = 417;
const B_VIDEO: isize = 418;
const B_GIF: isize = 419;
const B_COMMANDS: isize = 420;

const ITEM_TAG_BASE: isize = 5000;

/// File extensions the open panel and the drop zone accept.
const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "heic", "heif", "tiff", "webp", "bmp", "gif",
];
const VIDEO_EXTS: &[&str] = &["mp4", "mov", "m4v", "mpg", "mpeg"];
const GIF_EXTS: &[&str] = &["gif"];
const MEDIA_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "heic", "heif", "tiff", "webp", "bmp", "gif", "mp4", "mov", "m4v", "mpg",
    "mpeg",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Welcome,
    Background,
    Bar,
    Items,
    Command,
    Behaviour,
    About,
}

impl Panel {
    const ALL: [Panel; 7] = [
        Panel::Welcome,
        Panel::Background,
        Panel::Bar,
        Panel::Items,
        Panel::Command,
        Panel::Behaviour,
        Panel::About,
    ];

    fn title(self) -> &'static str {
        match self {
            Panel::Welcome => "Welcome",
            Panel::Background => "Background",
            Panel::Bar => "Bar",
            Panel::Items => "Items",
            Panel::Command => "Commands",
            Panel::Behaviour => "Behaviour",
            Panel::About => "About",
        }
    }

    fn index(self) -> usize {
        Panel::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    fn from_index(index: usize) -> Panel {
        Panel::ALL.get(index).copied().unwrap_or(Panel::Background)
    }
}

thread_local! {
    static WINDOW: RefCell<Option<Retained<NSWindow>>> = const { RefCell::new(None) };
    static CONTENT: RefCell<Option<Retained<Content>>> = const { RefCell::new(None) };
    static HANDLER: RefCell<Option<Retained<Handler>>> = const { RefCell::new(None) };
    static PANEL_POPUP: RefCell<Option<Retained<NSPopUpButton>>> = const { RefCell::new(None) };
    static PANEL_KIND: Cell<Panel> = const { Cell::new(Panel::Background) };
    static VALUES: RefCell<Vec<(isize, Retained<NSTextField>)>> = const { RefCell::new(Vec::new()) };
    static PREVIEW: RefCell<Option<Retained<Preview>>> = const { RefCell::new(None) };
    static SCROLL: RefCell<Option<Retained<NSScrollView>>> = const { RefCell::new(None) };
    static WIDTH: Cell<f64> = const { Cell::new(W_WIDTH) };
    static VIEWPORT: Cell<f64> = const { Cell::new(W_HEIGHT - HEADER) };
}

fn marker() -> MainThreadMarker {
    MainThreadMarker::new().expect("MacPaws runs on the main thread")
}

/// The window is resizable, so every panel is laid out from the live width.
fn width() -> f64 {
    WIDTH.with(|width| width.get())
}

fn handler() -> Retained<Handler> {
    HANDLER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(unsafe { msg_send![Handler::alloc(), init] });
        }
        slot.as_ref().unwrap().clone()
    })
}

#[allow(deprecated)]
pub fn show() {
    let mtm = marker();
    let window = WINDOW.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(make_window(mtm));
        }
        slot.as_ref().unwrap().clone()
    });

    // The intro greets a new user once; afterwards the window opens on the
    // panel people actually want.
    if !store::current().intro_shown {
        PANEL_KIND.with(|kind| kind.set(Panel::Welcome));
    } else if PANEL_KIND.with(|kind| kind.get()) == Panel::Welcome {
        PANEL_KIND.with(|kind| kind.set(Panel::Background));
    }
    rebuild();

    let app = NSApplication::sharedApplication(mtm);
    app.activateIgnoringOtherApps(true);
    window.makeKeyAndOrderFront(None)
}

pub fn close() {
    WINDOW.with(|slot| {
        if let Some(window) = slot.borrow().as_ref() {
            window.orderOut(None);
        }
    });
}

fn make_window(mtm: MainThreadMarker) -> Retained<NSWindow> {
    let root = RootView::make(mtm);
    root.setFrame(util::rect(0.0, 0.0, W_WIDTH, W_HEIGHT));

    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(marker()),
            util::rect(0.0, 0.0, W_WIDTH, W_HEIGHT),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&util::ns("MacPaws"));
    unsafe { window.setReleasedWhenClosed(false) };
    window.setRestorable(false);
    window.setContentMinSize(util::size(720.0, 520.0));
    window.setContentView(Some(&root));
    window.center();
    window
}

fn rebuild() {
    let content = CONTENT.with(|slot| slot.borrow().clone());
    let Some(content) = content else { return };
    let panel = PANEL_KIND.with(|kind| kind.get());
    content.build(panel);

    PANEL_POPUP.with(|slot| {
        if let Some(popup) = slot.borrow().as_ref() {
            popup.selectItemAtIndex(panel.index() as isize);
        }
    });
}

fn redraw_preview() {
    PREVIEW.with(|slot| {
        if let Some(preview) = slot.borrow().as_ref() {
            preview.setNeedsDisplay(true);
        }
    });
}

fn schedule_rebuild() {
    let target = handler();
    unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            0.0,
            util::obj_ref(&*target),
            sel!(rebuildNow:),
            None,
            false,
        );
    }
}

/// Asks for a file of the given kinds, then uses it as the bar background.
fn choose_media(title: &str, extensions: &[&str]) {
    let Some(path) = actions::pick_media(title, extensions) else {
        return;
    };
    use_media(&path);
}

fn use_media(path: &str) {
    store::use_media(path);
    bar::reload();
    schedule_rebuild();
}

// MARK: - Views

#[derive(Default)]
struct RootIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBSettingsRoot"]
    #[ivars = RootIvars]
    struct RootView;

    impl RootView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            NSColor::separatorColor().setFill();
            NSBezierPath::fillRect(util::rect(0.0, HEADER - 1.0, self.bounds().size.width, 1.0));
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            let bounds = self.bounds();
            let w = bounds.size.width;
            let h = (bounds.size.height - HEADER).max(0.0);
            VIEWPORT.with(|viewport| viewport.set(h));

            PANEL_POPUP.with(|slot| {
                if let Some(popup) = slot.borrow().as_ref() {
                    popup.setFrame(util::rect(w - PAD - 260.0, 14.0, 260.0, 28.0));
                }
            });
            SCROLL.with(|slot| {
                if let Some(scroll) = slot.borrow().as_ref() {
                    scroll.setFrame(util::rect(0.0, HEADER, w, h));
                }
            });

            // Re-flowing the hand-placed controls rebuilds every view, which
            // stutters mid-drag. The drag only stretches the content; the
            // controls are rebuilt once, when the drag ends.
            let changed = WIDTH.with(|width| width.replace(w)) != w;
            if self.inLiveResize() {
                CONTENT.with(|slot| {
                    if let Some(content) = slot.borrow().as_ref() {
                        let mut frame = content.frame();
                        frame.size.width = w;
                        content.setFrame(frame);
                    }
                });
            } else if changed {
                rebuild();
            }
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(viewDidEndLiveResize))]
        fn did_end_live_resize(&self) {
            rebuild();
        }

        #[unsafe(method(onPanel:))]
        fn on_panel(&self, sender: &NSPopUpButton) {
            PANEL_KIND.with(|kind| kind.set(Panel::from_index(sender.indexOfSelectedItem() as usize)));
            rebuild();
        }
    }
);

impl RootView {
    fn make(mtm: MainThreadMarker) -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, W_WIDTH, W_HEIGHT);
        let view: Retained<Self> =
            unsafe { msg_send![Self::alloc(marker()), initWithFrame: frame] };
        view.setFrame(util::rect(0.0, 0.0, W_WIDTH, W_HEIGHT));

        let title = label(mtm, "MacPaws", 15.0, true, false);
        place(&view, &title, PAD, 18.0, 200.0, 20.0);

        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(marker()),
            util::rect(W_WIDTH - PAD - 260.0, 14.0, 260.0, 28.0),
            false,
        );
        let titles: Vec<Retained<NSString>> =
            Panel::ALL.iter().map(|p| util::ns(p.title())).collect();
        popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
        unsafe { popup.setTarget(Some(util::obj_ref(&*view))) };
        unsafe { popup.setAction(Some(sel!(onPanel:))) };
        view.addSubview(&popup);
        PANEL_POPUP.with(|slot| *slot.borrow_mut() = Some(popup));

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(marker()),
            util::rect(0.0, HEADER, W_WIDTH, W_HEIGHT - HEADER),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        scroll.setAutohidesScrollers(true);

        let content = Content::make(mtm);
        content.setFrame(util::rect(0.0, 0.0, W_WIDTH, W_HEIGHT - HEADER));
        scroll.setDocumentView(Some(&content));
        view.addSubview(&scroll);
        CONTENT.with(|slot| *slot.borrow_mut() = Some(content));
        SCROLL.with(|slot| *slot.borrow_mut() = Some(scroll));
        view
    }
}

#[derive(Default)]
struct ContentIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBSettingsContent"]
    #[ivars = ContentIvars]
    struct Content;

    impl Content {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl Content {
    fn make(_mtm: MainThreadMarker) -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, 0.0, 0.0);
        unsafe { msg_send![Self::alloc(marker()), initWithFrame: frame] }
    }

    fn build(&self, panel: Panel) {
        let _mtm = marker();
        for sub in self.subviews().iter() {
            sub.removeFromSuperview();
        }
        VALUES.with(|values| values.borrow_mut().clear());
        PREVIEW.with(|slot| *slot.borrow_mut() = None);

        let config = store::current();
        let target = handler();
        let mut b = Builder::new();

        match panel {
            Panel::Welcome => b.welcome(self, &target, &config),
            Panel::Background => b.background(self, &target, &config),
            Panel::Bar => b.bar_panel(self, &target, &config),
            Panel::Items => b.items(self, &target, &config),
            Panel::Command => b.command_panel(self, &target, &config),
            Panel::Behaviour => b.behaviour(self, &target, &config),
            Panel::About => b.about(self, &target, &config),
        }

        let height = (b.y + 20.0).max(VIEWPORT.with(|viewport| viewport.get()));
        self.setFrame(util::rect(0.0, 0.0, width(), height));
    }
}

#[derive(Default)]
struct PreviewIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBSettingsPreview"]
    #[ivars = PreviewIvars]
    struct Preview;

    impl Preview {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            store::with_config(|config| bar::paint_background(config, bounds, 12.0));

            let outline = util::rounded(bounds, 12.0);
            outline.setLineWidth(1.0);
            util::color("#FFFFFF", 0.1).setStroke();
            outline.stroke();
        }
    }
);

impl Preview {
    fn make(_mtm: MainThreadMarker) -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, 0.0, 0.0);
        unsafe { msg_send![Self::alloc(marker()), initWithFrame: frame] }
    }
}

#[derive(Default)]
struct DropIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBSettingsDrop"]
    #[ivars = DropIvars]
    struct DropZone;

    impl DropZone {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            util::color("#FFFFFF", 0.04).setFill();
            util::rounded(bounds, 10.0).fill();

            let border = util::rounded(bounds, 10.0);
            let dash: [f64; 2] = [5.0, 4.0];
            unsafe { border.setLineDash_count_phase(dash.as_ptr(), 2, 0.0) };
            border.setLineWidth(1.0);
            util::color("#FFFFFF", 0.16).setStroke();
            border.stroke();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            choose_media("Choose a background", MEDIA_EXTS);
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, _sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _sender: &ProtocolObject<dyn NSDraggingInfo>) {}

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_for_drag(&self, _sender: &ProtocolObject<dyn NSDraggingInfo>) -> Bool {
            Bool::YES
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> Bool {
            let Some(path) = dropped_path(sender) else {
                return Bool::NO;
            };
            use_media(&path);
            Bool::YES
        }
    }
);

impl DropZone {
    fn make() -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, 0.0, 0.0);
        let view: Retained<Self> =
            unsafe { msg_send![Self::alloc(marker()), initWithFrame: frame] };
        let types = NSArray::from_retained_slice(&[util::ns("NSFilenamesPboardType")]);
        view.registerForDraggedTypes(&types);
        view
    }
}

/// The first path of a drag: Finder lists paths, other apps publish a URL.
fn dropped_path(sender: &ProtocolObject<dyn NSDraggingInfo>) -> Option<String> {
    let pasteboard = sender.draggingPasteboard();
    if let Some(url) = pasteboard.stringForType(&util::ns("public.file-url")) {
        if let Some(path) = NSURL::URLWithString(&url).and_then(|url| url.path()) {
            return Some(path.to_string());
        }
    }
    let list = pasteboard.propertyListForType(&util::ns("NSFilenamesPboardType"))?;
    let count: usize = unsafe { msg_send![&*list, count] };
    if count == 0 {
        return None;
    }
    let first: Retained<NSString> = unsafe { msg_send![&*list, objectAtIndex: 0usize] };
    Some(first.to_string())
}

// MARK: - Layout helpers

fn label(
    mtm: MainThreadMarker,
    text: &str,
    size: f64,
    bold: bool,
    secondary: bool,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&util::ns(text), mtm);
    let font = if bold {
        util::bold_font(size)
    } else {
        util::font(size)
    };
    field.setFont(Some(&font));
    let tint = if secondary {
        util::secondary_color()
    } else {
        util::label_color()
    };
    field.setTextColor(Some(&tint));
    field
}

fn place(parent: &NSView, view: &NSView, x: f64, y: f64, width: f64, height: f64) {
    view.setFrame(util::rect(x, y, width, height));
    parent.addSubview(view);
}

fn note(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    let field = label(mtm, text, 11.0, false, true);
    field.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    field.setMaximumNumberOfLines(0);
    field
}

fn note_height(text: &str, width: f64) -> f64 {
    let per_line = (width / 6.2) as usize;
    let lines = (text.len() / per_line.max(12)) + 1;
    (lines as f64) * 15.0
}

struct Builder {
    y: f64,
}

impl Builder {
    fn new() -> Builder {
        Builder { y: 22.0 }
    }

    fn gap(&mut self, height: f64) {
        self.y += height;
    }

    fn heading(&mut self, parent: &NSView, title: &str, subtitle: Option<&str>) {
        let mtm = marker();
        let title_label = label(mtm, title, 13.0, true, false);
        place(parent, &title_label, PAD, self.y, width() - PAD * 2.0, 18.0);
        self.y += 21.0;
        if let Some(text) = subtitle {
            let sub = label(mtm, text, 11.0, false, true);
            place(parent, &sub, PAD, self.y, width() - PAD * 2.0, 16.0);
            self.y += 18.0;
        }
        self.y += 4.0;
    }

    fn text(&mut self, parent: &NSView, body: &str) {
        let mtm = marker();
        let width = width() - PAD * 2.0;
        let field = note(mtm, body);
        let height = note_height(body, width);
        place(parent, &field, PAD, self.y, width, height);
        self.y += height + 8.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn slider(
        &mut self,
        parent: &NSView,
        sender: &Handler,
        title: &str,
        tag: isize,
        value: f64,
        min: f64,
        max: f64,
        text: String,
    ) {
        let mtm = marker();
        let name = label(mtm, title, 12.0, false, false);
        place(parent, &name, LABEL_X, self.y + 4.0, 160.0, 18.0);

        let slider = unsafe {
            NSSlider::sliderWithValue_minValue_maxValue_target_action(
                value,
                min,
                max,
                Some(util::obj_ref(&**sender)),
                Some(sel!(onSlider:)),
                mtm,
            )
        };
        slider.setTag(tag);
        slider.setContinuous(true);
        place(parent, &slider, CONTROL_X, self.y, CONTROL_W, 24.0);

        let readout = label(mtm, &text, 11.0, false, true);
        readout.setAlignment(NSTextAlignment::Right);
        place(parent, &readout, VALUE_X, self.y + 4.0, 90.0, 18.0);
        VALUES.with(|values| values.borrow_mut().push((tag, readout)));
        self.y += 32.0;
    }

    fn toggle(
        &mut self,
        parent: &NSView,
        sender: &Handler,
        title: &str,
        detail: Option<&str>,
        tag: isize,
        on: bool,
    ) {
        let mtm = marker();
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &util::ns(title),
                Some(util::obj_ref(&**sender)),
                Some(sel!(onToggle:)),
                mtm,
            )
        };
        button.setButtonType(NSButtonType::Switch);
        button.setState(if on { 1 } else { 0 });
        button.setTag(tag);
        place(parent, &button, PAD, self.y, width() - PAD * 2.0, 22.0);
        self.y += 26.0;

        if let Some(text) = detail {
            let width = width() - PAD * 2.0 - 24.0;
            let field = note(mtm, text);
            let height = note_height(text, width);
            place(parent, &field, PAD + 24.0, self.y, width, height);
            self.y += height + 6.0;
        }
        self.y += 2.0;
    }

    fn popup(
        &mut self,
        parent: &NSView,
        sender: &Handler,
        title: &str,
        tag: isize,
        options: &[&str],
        selected: usize,
    ) {
        let mtm = marker();
        let name = label(mtm, title, 12.0, false, false);
        place(parent, &name, LABEL_X, self.y + 4.0, 160.0, 18.0);

        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(marker()),
            util::rect(CONTROL_X, self.y, CONTROL_W.min(240.0), 26.0),
            false,
        );
        let titles: Vec<Retained<NSString>> =
            options.iter().map(|option| util::ns(option)).collect();
        popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
        popup.selectItemAtIndex(selected as isize);
        popup.setTag(tag);
        unsafe { popup.setTarget(Some(util::obj_ref(&**sender))) };
        unsafe { popup.setAction(Some(sel!(onPopup:))) };
        place(
            parent,
            &popup,
            CONTROL_X,
            self.y,
            CONTROL_W.min(240.0),
            26.0,
        );
        self.y += 32.0;
    }

    fn color_row(&mut self, parent: &NSView, sender: &Handler, title: &str, tag: isize, hex: &str) {
        let mtm = marker();
        let name = label(mtm, title, 12.0, false, false);
        place(parent, &name, LABEL_X, self.y + 3.0, 160.0, 18.0);

        let well = NSColorWell::initWithFrame(
            NSColorWell::alloc(marker()),
            util::rect(CONTROL_X, self.y, 58.0, 24.0),
        );
        well.setColor(&util::color(hex, 1.0));
        well.setTag(tag);
        unsafe { well.setTarget(Some(util::obj_ref(&**sender))) };
        unsafe { well.setAction(Some(sel!(onColor:))) };
        place(parent, &well, CONTROL_X, self.y, 58.0, 24.0);
        self.y += 30.0;
    }

    fn buttons(&mut self, parent: &NSView, sender: &Handler, items: &[(&str, isize)]) {
        let mtm = marker();
        let mut x = PAD;
        for (title, tag) in items {
            let width = ((title.len() as f64) * 7.2 + 28.0).max(84.0);
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &util::ns(title),
                    Some(util::obj_ref(&**sender)),
                    Some(sel!(onButton:)),
                    mtm,
                )
            };
            button.setTag(*tag);
            place(parent, &button, x, self.y, width, 26.0);
            x += width + 8.0;
        }
        self.y += 34.0;
    }

    // MARK: Panels

    fn welcome(&mut self, parent: &NSView, sender: &Handler, _config: &Config) {
        let mtm = marker();
        let title = label(mtm, "MacPaws", 34.0, true, false);
        place(parent, &title, PAD, self.y, width() - PAD * 2.0, 44.0);
        self.y += 46.0;

        let subtitle = label(mtm, "A task bar you can make your own.", 17.0, false, true);
        place(parent, &subtitle, PAD, self.y, width() - PAD * 2.0, 24.0);
        self.y += 30.0;

        self.text(
            parent,
            "macOS has no task bar you can restyle, so MacPaws draws its own: a quiet floating bar with \
             your apps, files and links, sitting over a background that is yours. It is a single small \
             process, with no helper daemons and no background agents.",
        );

        self.heading(parent, "Start with a background", None);
        self.presets(parent, sender);
        self.gap(8.0);

        self.heading(parent, "What you get", None);
        for (title, detail) in [
            (
                "Any background",
                "Colour, gradient, image, video or an animated GIF behind your apps.",
            ),
            (
                "What you use, where you want it",
                "Pin apps, files, folders and links, then reorder them.",
            ),
            (
                "Lives on your desktop",
                "Floats above your windows, follows every Space, fades away when you leave it.",
            ),
            (
                "Featherweight",
                "Rust and AppKit. One window, one panel, no helper processes.",
            ),
        ] {
            let heading = label(mtm, title, 12.0, true, false);
            place(parent, &heading, PAD, self.y, width() - PAD * 2.0, 17.0);
            self.y += 18.0;
            self.text(parent, detail);
        }

        self.buttons(
            parent,
            sender,
            &[("Show the bar", B_FINISH), ("Fine-tune first", B_FINE_TUNE)],
        );
    }

    fn presets(&mut self, parent: &NSView, sender: &Handler) {
        let button_width = 196.0;
        let per_row =
            (((width() - PAD * 2.0 + 8.0) / (button_width + 8.0)).floor() as usize).max(1);
        let start = self.y;
        for (index, preset) in PRESETS.iter().enumerate() {
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &util::ns(&format!("{} — {}", preset.title, preset.detail)),
                    Some(util::obj_ref(&**sender)),
                    Some(sel!(onPreset:)),
                    marker(),
                )
            };
            button.setTag(index as isize);
            let x = PAD + (index % per_row) as f64 * (button_width + 8.0);
            let y = start + (index / per_row) as f64 * 34.0;
            place(parent, &button, x, y, button_width, 26.0);
        }
        let rows = PRESETS.len().div_ceil(per_row).max(1);
        self.y = start + rows as f64 * 34.0;
    }

    fn background(&mut self, parent: &NSView, sender: &Handler, config: &Config) {
        self.heading(
            parent,
            "Background",
            Some("Anything you like behind your apps."),
        );
        self.popup(
            parent,
            sender,
            "Style",
            P_BACKGROUND,
            &["Colour", "Gradient", "Image", "Video / GIF"],
            config.background.index(),
        );

        match config.background {
            Background::Color => {
                self.color_row(parent, sender, "Colour", C_FILL, &config.color_hex);
            }
            Background::Gradient => {
                self.color_row(parent, sender, "Start", C_START, &config.gradient_start);
                self.color_row(parent, sender, "End", C_END, &config.gradient_end);
                self.slider(
                    parent,
                    sender,
                    "Angle",
                    F_ANGLE,
                    config.gradient_angle,
                    0.0,
                    360.0,
                    format!("{}°", config.gradient_angle.round() as i64),
                );
            }
            Background::Image | Background::Video => {
                let name = if config.media_path.is_empty() {
                    "Nothing chosen yet".to_string()
                } else {
                    std::path::Path::new(&config.media_path)
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_else(|| config.media_path.clone())
                };
                let current = label(marker(), &name, 11.0, false, true);
                place(parent, &current, PAD, self.y, width() - PAD * 2.0, 16.0);
                self.y += 22.0;
                self.buttons(
                    parent,
                    sender,
                    &[
                        ("Image…", B_IMAGE),
                        ("Video…", B_VIDEO),
                        ("GIF…", B_GIF),
                        ("Clear", B_CLEAR_MEDIA),
                    ],
                );
                let hint = label(
                    marker(),
                    "Drop an image, GIF or video, or click to choose",
                    11.0,
                    false,
                    true,
                );
                place(parent, &hint, PAD, self.y, width() - PAD * 2.0, 16.0);
                self.y += 20.0;
                let drop = DropZone::make();
                place(parent, &drop, PAD, self.y, width() - PAD * 2.0, 54.0);
                self.y += 62.0;
            }
        }

        self.slider(
            parent,
            sender,
            "Opacity",
            F_OPACITY,
            config.opacity,
            0.2,
            1.0,
            format!("{}%", (config.opacity * 100.0).round() as i64),
        );

        self.gap(10.0);
        self.heading(
            parent,
            "Presets",
            Some("One click for a good starting point."),
        );
        self.presets(parent, sender);

        self.gap(10.0);
        self.heading(parent, "Preview", None);
        let preview = Preview::make(marker());
        place(parent, &preview, PAD, self.y, width() - PAD * 2.0, 96.0);
        PREVIEW.with(|slot| *slot.borrow_mut() = Some(preview));
        self.y += 104.0;
    }

    fn bar_panel(&mut self, parent: &NSView, sender: &Handler, config: &Config) {
        self.heading(
            parent,
            "Size and shape",
            Some("Tune the bar until it feels right."),
        );
        self.popup(
            parent,
            sender,
            "Edge",
            P_EDGE,
            &["Bottom", "Left", "Right"],
            config.edge.index(),
        );
        self.slider(
            parent,
            sender,
            "Height",
            F_HEIGHT,
            config.bar_height,
            44.0,
            140.0,
            format!("{} pt", config.bar_height.round() as i64),
        );
        self.slider(
            parent,
            sender,
            "Length",
            F_LENGTH,
            config.width_fraction,
            0.25,
            1.0,
            format!("{}%", (config.width_fraction * 100.0).round() as i64),
        );
        self.slider(
            parent,
            sender,
            "Corner radius",
            F_RADIUS,
            config.corner_radius,
            0.0,
            42.0,
            format!("{} pt", config.corner_radius.round() as i64),
        );
        self.slider(
            parent,
            sender,
            "Item size",
            F_ITEM_SIZE,
            config.item_size,
            24.0,
            72.0,
            format!("{} pt", config.item_size.round() as i64),
        );
        self.slider(
            parent,
            sender,
            "Item spacing",
            F_SPACING,
            config.item_spacing,
            2.0,
            28.0,
            format!("{} pt", config.item_spacing.round() as i64),
        );
        self.slider(
            parent,
            sender,
            "Screen margin",
            F_MARGIN,
            config.margin,
            0.0,
            120.0,
            format!("{} pt", config.margin.round() as i64),
        );

        self.gap(12.0);
        self.heading(parent, "Look", Some("Small details, kept quiet."));
        self.toggle(
            parent,
            sender,
            "Glow and depth",
            Some("A soft light and shadow around the bar."),
            T_GLOW,
            config.glow,
        );
        if config.glow {
            self.slider(
                parent,
                sender,
                "Glow strength",
                F_GLOW,
                config.glow_strength,
                0.0,
                1.0,
                format!("{}%", (config.glow_strength * 100.0).round() as i64),
            );
        }
        self.toggle(
            parent,
            sender,
            "Separator",
            Some("A one-point capsule between pinned and open apps."),
            T_SEPARATOR,
            config.separator,
        );
        self.toggle(
            parent,
            sender,
            "Hairline border",
            Some("A bright edge across the top of the bar."),
            T_BORDER,
            config.border,
        );
        self.color_row(parent, sender, "Accent", C_ACCENT, &config.accent_hex);
        self.slider(
            parent,
            sender,
            "Hover tint",
            F_HOVER,
            config.hover_opacity,
            0.0,
            0.5,
            format!("{}%", (config.hover_opacity * 100.0).round() as i64),
        );
        self.toggle(
            parent,
            sender,
            "Animations",
            Some("Fade the bar in and out."),
            T_ANIMATIONS,
            config.animations,
        );
        self.toggle(
            parent,
            sender,
            "Labels",
            Some("Show names under icons."),
            T_LABELS,
            config.show_labels,
        );
        if config.show_labels {
            self.slider(
                parent,
                sender,
                "Label size",
                F_LABEL_SIZE,
                config.label_size,
                8.0,
                12.0,
                format!("{} pt", config.label_size.round() as i64),
            );
        }
    }

    fn items(&mut self, parent: &NSView, sender: &Handler, config: &Config) {
        let mtm = marker();
        self.heading(parent, "Pinned", Some("Apps, files, folders and links."));

        if config.items.is_empty() {
            let empty = label(
                mtm,
                "Nothing pinned yet. Add your first app below.",
                12.0,
                false,
                true,
            );
            place(parent, &empty, PAD, self.y, width() - PAD * 2.0, 18.0);
            self.y += 26.0;
        }

        for (index, item) in config.items.iter().enumerate() {
            let icon = item
                .icon_path
                .as_deref()
                .and_then(|path| {
                    objc2_app_kit::NSImage::initWithContentsOfFile(
                        objc2_app_kit::NSImage::alloc(),
                        &util::ns(path),
                    )
                })
                .or_else(|| match item.kind {
                    ItemKind::Url => None,
                    _ => apps::icon_for_path(&item.value),
                });
            if let Some(icon) = icon {
                let view = NSImageView::imageViewWithImage(&icon, mtm);
                place(parent, &view, PAD, self.y - 2.0, 22.0, 22.0);
            }

            // Controls are laid out from the right edge so the window can be
            // resized without pushing them out of view.
            let mut right = width() - PAD;
            for (label_text, op) in [("✕", 2isize), ("↓", 1), ("↑", 0)] {
                let button = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &util::ns(label_text),
                        Some(util::obj_ref(&**sender)),
                        Some(sel!(onButton:)),
                        mtm,
                    )
                };
                button.setTag(ITEM_TAG_BASE + index as isize * 10 + op);
                button.setBordered(false);
                button.setEnabled(match op {
                    0 => index > 0,
                    1 => index + 1 < config.items.len(),
                    _ => true,
                });
                util::set_tooltip(
                    &button,
                    match op {
                        0 => "Move up",
                        1 => "Move down",
                        _ => "Remove",
                    },
                );
                right -= 30.0;
                place(parent, &button, right, self.y, 30.0, 24.0);
                right -= 4.0;
            }
            let set_icon = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &util::ns(""),
                    Some(util::obj_ref(&**sender)),
                    Some(sel!(onButton:)),
                    mtm,
                )
            };
            set_icon.setTag(ITEM_TAG_BASE + index as isize * 10 + 3);
            set_icon.setBordered(false);
            set_icon.setImagePosition(NSCellImagePosition::ImageOnly);
            if let Some(glyph) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &util::ns("photo"),
                None,
            ) {
                set_icon.setImage(Some(&glyph));
            }
            util::set_tooltip(&set_icon, "Set icon");
            right -= 30.0;
            place(parent, &set_icon, right, self.y, 30.0, 24.0);
            right -= 4.0;
            if matches!(item.kind, ItemKind::File | ItemKind::Folder) {
                let picker = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(marker()),
                    util::rect(0.0, 0.0, 140.0, 24.0),
                    false,
                );
                let titles: Vec<Retained<NSString>> = ItemAction::ALL
                    .iter()
                    .map(|action| util::ns(action.label()))
                    .collect();
                picker.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
                picker.selectItemAtIndex(item.action.index() as isize);
                picker.setTag(index as isize);
                unsafe { picker.setTarget(Some(util::obj_ref(&**sender))) };
                unsafe { picker.setAction(Some(sel!(onItemAction:))) };
                right -= 140.0;
                place(parent, &picker, right, self.y, 140.0, 24.0);
                right -= 8.0;
            }

            let text_width = (right - (PAD + 30.0)).max(80.0);
            let title = label(mtm, &item.display_title(), 12.0, false, false);
            place(parent, &title, PAD + 30.0, self.y, text_width, 17.0);
            let kind = label(mtm, item.kind.label(), 10.0, false, true);
            place(parent, &kind, PAD + 30.0, self.y + 16.0, text_width, 14.0);

            self.y += 34.0;
        }

        self.gap(6.0);
        self.buttons(
            parent,
            sender,
            &[
                ("Add app…", B_ADD_APP),
                ("Add file…", B_ADD_FILE),
                ("Add folder…", B_ADD_FOLDER),
                ("Add link…", B_ADD_LINK),
            ],
        );

        self.gap(12.0);
        self.heading(parent, "On the bar", Some("The rest of your task bar."));
        self.toggle(
            parent,
            sender,
            "Show running apps",
            Some("Apps that are open appear automatically."),
            T_RUNNING,
            config.show_running,
        );
    }

    fn command_panel(&mut self, parent: &NSView, sender: &Handler, config: &Config) {
        let (width, height) = config.panel_size();
        self.heading(
            parent,
            "Command panel",
            Some("The console the bar opens with ⌘K. Each control applies as you change it."),
        );
        self.slider(
            parent,
            sender,
            "Width",
            F_PANEL_WIDTH,
            width,
            360.0,
            900.0,
            format!("{width:.0} pt"),
        );
        self.slider(
            parent,
            sender,
            "Height",
            F_PANEL_HEIGHT,
            height,
            300.0,
            820.0,
            format!("{height:.0} pt"),
        );
        self.slider(
            parent,
            sender,
            "Type size",
            F_PANEL_FONT,
            config.panel_font_size(),
            9.0,
            18.0,
            format!("{:.1} pt", config.panel_font_size()),
        );
        self.slider(
            parent,
            sender,
            "Corner radius",
            F_PANEL_CORNER,
            config.panel_corner_radius(),
            0.0,
            30.0,
            format!("{:.0} pt", config.panel_corner_radius()),
        );
        self.slider(
            parent,
            sender,
            "Opacity",
            F_PANEL_OPACITY,
            config.panel_alpha(),
            0.4,
            1.0,
            format!("{}%", (config.panel_alpha() * 100.0).round() as i64),
        );
        let positions: Vec<&str> = PanelPosition::ALL.iter().map(|spot| spot.label()).collect();
        self.popup(
            parent,
            sender,
            "Opens at",
            P_PANEL_POSITION,
            &positions,
            config.panel_position.index(),
        );
        self.popup(
            parent,
            sender,
            "Background",
            P_PANEL_THEME,
            &[PanelTheme::Bar.label(), PanelTheme::Solid.label()],
            config.panel_theme.index(),
        );
        self.color_row(parent, sender, "Panel colour", C_PANEL, &config.panel_color);
        self.toggle(
            parent,
            sender,
            "Show snippets",
            Some("The grid of prebuilt commands under the console."),
            T_PANEL_CHIPS,
            config.panel_chips,
        );
        self.buttons(parent, sender, &[("Open the panel", B_COMMANDS)]);

        self.heading(
            parent,
            "Keys",
            Some("A key is a command with a shortcut. Add and remove them from the panel itself:"),
        );
        self.text(
            parent,
            "bind cmd+shift+t timer 25m Focus\nbinds\nunbind cmd+shift+t",
        );
        if config.shortcuts.is_empty() {
            self.text(
                parent,
                "No keys yet — the Actions menu fills up as you add them.",
            );
        } else {
            for shot in &config.shortcuts {
                let keys = crate::shortcuts::parse(&shot.keys)
                    .map(|chord| chord.label())
                    .unwrap_or_else(|_| shot.keys.clone());
                self.text(parent, &format!("  {keys}  →  {}", shot.command));
            }
        }
    }

    fn behaviour(&mut self, parent: &NSView, sender: &Handler, config: &Config) {
        self.heading(
            parent,
            "Behaviour",
            Some("How the bar sits on your desktop."),
        );
        self.toggle(
            parent,
            sender,
            "Auto-hide",
            Some("Fade away until the pointer comes close."),
            T_AUTO_HIDE,
            config.auto_hide,
        );
        if config.auto_hide {
            self.slider(
                parent,
                sender,
                "Hide delay",
                F_HIDE_DELAY,
                config.hide_delay,
                0.0,
                2.0,
                format!("{:.1} s", config.hide_delay),
            );
        }

        let displays = objc2_app_kit::NSScreen::screens(marker()).len();
        let pointer_detail = if displays > 1 {
            "Move the bar to the display the pointer is on."
        } else {
            "Only one display is connected, so this does nothing yet."
        };
        self.toggle(
            parent,
            sender,
            "Follow the pointer",
            Some(pointer_detail),
            T_FOLLOW,
            config.follow_pointer,
        );

        let login = store::login_enabled();
        let login_detail = if login {
            "Opens with the bar only, never the settings window."
        } else {
            "Starts MacPaws when you log in, bar only, no window."
        };
        self.toggle(
            parent,
            sender,
            "Open at login",
            Some(login_detail),
            T_LOGIN,
            login,
        );
        self.buttons(parent, sender, &[("Open Login Items", B_LOGIN_SETTINGS)]);

        self.popup(
            parent,
            sender,
            "System Dock",
            P_DOCK,
            &[
                DockMode::Hide.label(),
                DockMode::AutoHide.label(),
                DockMode::Keep.label(),
            ],
            config.dock.index(),
        );
        self.text(
            parent,
            "MacPaws can hide the Dock macOS shows while the bar runs, so the two never sit on top of each other. It changes the same setting System Settings does, and puts it back when MacPaws quits.",
        );

        self.buttons(
            parent,
            sender,
            &[("Show the bar", B_SHOW_BAR), ("Hide the bar", B_HIDE_BAR)],
        );

        self.gap(12.0);
        self.heading(
            parent,
            "Command panel",
            Some("A console at the end of the bar."),
        );
        self.toggle(
            parent,
            sender,
            "Command button",
            Some("A small terminal button at the end of the bar opens the panel."),
            T_COMMAND,
            config.command_button,
        );
        self.buttons(parent, sender, &[("Open command panel", B_COMMANDS)]);
        self.text(
            parent,
            "The panel runs Barscript: one command per line, chained with |. Timers, Calendar, \
             Spotify and Music, opening apps, notifications, screenshots and shell commands are \
             all words in it. Type help in the panel for the whole language, or click a snippet.",
        );

        self.gap(12.0);
        self.heading(
            parent,
            "Reset",
            Some("Start again without losing your apps."),
        );
        self.buttons(
            parent,
            sender,
            &[
                ("Reset appearance", B_RESET),
                ("Clear pinned items", B_CLEAR_ITEMS),
                ("Replay introduction", B_REPLAY),
            ],
        );
        self.text(
            parent,
            "Resetting the appearance keeps your pinned items and only returns size, background and animation settings to their defaults.",
        );
    }

    fn about(&mut self, parent: &NSView, sender: &Handler, _config: &Config) {
        let mtm = marker();
        self.heading(parent, "MacPaws", Some("A task bar you can make your own."));
        for (name, value) in [
            ("Version", sys::sys().version()),
            ("Built with", "Rust, AppKit and AVFoundation".to_string()),
            (
                "Footprint",
                "One window, one panel, no helper processes".to_string(),
            ),
        ] {
            let key = label(mtm, name, 12.0, false, true);
            place(parent, &key, PAD, self.y, 120.0, 18.0);
            let text = label(mtm, &value, 12.0, false, false);
            place(
                parent,
                &text,
                PAD + 130.0,
                self.y,
                width() - PAD * 2.0 - 130.0,
                18.0,
            );
            self.y += 24.0;
        }

        self.gap(14.0);
        self.heading(parent, "A note on the system", None);
        self.text(
            parent,
            "MacPaws draws its own floating bar because macOS has no restylable system task bar. \
             It never modifies system files, runs background helpers, or asks for extra permissions. \
             The System Dock setting in Behaviour changes one Dock preference, restarts the Dock \
             once, and puts the previous value back when MacPaws quits.",
        );
        self.buttons(parent, sender, &[("Quit MacPaws", B_QUIT)]);
    }
}

// MARK: - Actions

#[derive(Default)]
struct HandlerIvars;

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[name = "TBSettingsHandler"]
    #[ivars = HandlerIvars]
    struct Handler;

    impl Handler {
        #[unsafe(method(onSlider:))]
        fn on_slider(&self, sender: &NSSlider) {
            let tag = sender.tag();
            let value = sender.doubleValue();
            match tag {
                F_OPACITY => store::update(|c| c.opacity = value.clamp(0.2, 1.0)),
                F_ANGLE => store::update(|c| c.gradient_angle = value),
                F_HEIGHT => store::update(|c| c.bar_height = value),
                F_LENGTH => store::update(|c| c.width_fraction = value),
                F_RADIUS => store::update(|c| c.corner_radius = value),
                F_ITEM_SIZE => store::update(|c| c.item_size = value),
                F_SPACING => store::update(|c| c.item_spacing = value),
                F_MARGIN => store::update(|c| c.margin = value),
                F_LABEL_SIZE => store::update(|c| c.label_size = value),
                F_HIDE_DELAY => store::update(|c| c.hide_delay = value),
                F_HOVER => store::update(|c| c.hover_opacity = value.clamp(0.0, 1.0)),
                F_GLOW => store::update(|c| c.glow_strength = value),
                F_PANEL_WIDTH => store::update(|c| c.panel_width = value),
                F_PANEL_HEIGHT => store::update(|c| c.panel_height = value),
                F_PANEL_FONT => store::update(|c| c.panel_font = value),
                F_PANEL_CORNER => store::update(|c| c.panel_corner = value),
                F_PANEL_OPACITY => store::update(|c| c.panel_opacity = value.clamp(0.4, 1.0)),
                _ => {}
            }
            // The panel is rebuilt for its own settings; the bar only needs a
            // reload when the label size changes the views.
            if matches!(
                tag,
                F_PANEL_WIDTH
                    | F_PANEL_HEIGHT
                    | F_PANEL_FONT
                    | F_PANEL_CORNER
                    | F_PANEL_OPACITY
            ) {
                cmdbar::reload();
            } else if tag == F_LABEL_SIZE {
                bar::reload();
            } else {
                bar::refresh();
            }
            set_value_text(tag, value);
            redraw_preview();
        }

        #[unsafe(method(onToggle:))]
        fn on_toggle(&self, sender: &NSButton) {
            let on = sender.state() == 1;
            match sender.tag() {
                T_GLOW => store::update(|c| c.glow = on),
                T_ANIMATIONS => store::update(|c| c.animations = on),
                T_LABELS => store::update(|c| c.show_labels = on),
                T_AUTO_HIDE => store::update(|c| c.auto_hide = on),
                T_FOLLOW => store::update(|c| c.follow_pointer = on),
                T_RUNNING => store::update(|c| c.show_running = on),
                T_BORDER => store::update(|c| c.border = on),
                T_SEPARATOR => store::update(|c| c.separator = on),
                T_COMMAND => store::update(|c| c.command_button = on),
                T_PANEL_CHIPS => store::update(|c| c.panel_chips = on),
                T_LOGIN => {
                    store::set_login(on);
                }
                _ => {}
            }
            bar::reload();
            schedule_rebuild();
        }

        #[unsafe(method(onPopup:))]
        fn on_popup(&self, sender: &NSPopUpButton) {
            let index = sender.indexOfSelectedItem().max(0) as usize;
            match sender.tag() {
                P_BACKGROUND => {
                    store::update(|c| c.background = Background::from_index(index));
                    bar::reload();
                    schedule_rebuild();
                }
                P_EDGE => {
                    store::update(|c| c.edge = Edge::from_index(index));
                    bar::reload();
                }
                P_DOCK => {
                    let mode = DockMode::from_index(index);
                    store::update(|c| c.dock = mode);
                    dock::apply(mode);
                    schedule_rebuild();
                }
                P_PANEL_POSITION => {
                    store::update(|c| c.panel_position = PanelPosition::from_index(index));
                    cmdbar::reload();
                }
                P_PANEL_THEME => {
                    store::update(|c| c.panel_theme = PanelTheme::from_index(index));
                    cmdbar::reload();
                }
                _ => {}
            }
        }

        #[unsafe(method(onItemAction:))]
        fn on_item_action(&self, sender: &NSPopUpButton) {
            let index = sender.tag() as usize;
            let action = ItemAction::from_index(sender.indexOfSelectedItem().max(0) as usize);
            if let Some(item) = store::current().items.get(index) {
                let id = item.id.clone();
                store::update(|c| {
                    if let Some(found) = c.items.iter_mut().find(|entry| entry.id == id) {
                        found.action = action;
                    }
                });
            }
        }

        #[unsafe(method(onColor:))]
        fn on_color(&self, sender: &NSColorWell) {
            let hex = util::hex_from_color(&sender.color());
            match sender.tag() {
                C_FILL => store::update(|c| c.color_hex = hex),
                C_START => store::update(|c| c.gradient_start = hex),
                C_END => store::update(|c| c.gradient_end = hex),
                C_ACCENT => store::update(|c| c.accent_hex = hex),
                C_PANEL => {
                    store::update(|c| c.panel_color = hex);
                    cmdbar::reload();
                }
                _ => {}
            }
            bar::refresh();
            redraw_preview();
        }

        #[unsafe(method(onPreset:))]
        fn on_preset(&self, sender: &NSButton) {
            if let Some(preset) = PRESETS.get(sender.tag().max(0) as usize) {
                store::update(|c| (preset.apply)(c));
                bar::reload();
                schedule_rebuild();
            }
        }

        #[unsafe(method(onButton:))]
        fn on_button(&self, sender: &NSButton) {
            let tag = sender.tag();
            if tag >= ITEM_TAG_BASE {
                let index = ((tag - ITEM_TAG_BASE) / 10) as usize;
                let Some(item) = store::current().items.get(index).cloned() else {
                    return;
                };
                match (tag - ITEM_TAG_BASE) % 10 {
                    0 => store::move_item(&item.id, -1),
                    1 => store::move_item(&item.id, 1),
                    2 => store::remove_item(&item.id),
                    3 => {
                        let Some(path) = actions::pick_media("Choose an icon", IMAGE_EXTS) else {
                            return;
                        };
                        store::update(|c| {
                            if let Some(matched) = c.items.iter_mut().find(|it| it.id == item.id) {
                                matched.icon_path = Some(path);
                            }
                        });
                    }
                    _ => {}
                }
                bar::reload();
                schedule_rebuild();
                return;
            }

            match tag {
                B_ADD_APP => {
                    if let Some(path) = crate::actions::pick_file("Pin an app", false, Some("/Applications")) {
                        let title = apps::title_for(ItemKind::App, &path);
                        store::pin(Item::new(ItemKind::App, path, title));
                        bar::reload();
                        schedule_rebuild();
                    }
                }
                B_ADD_FILE => {
                    if let Some(path) = crate::actions::pick_file("Pin a file", false, None) {
                        let title = apps::title_for(ItemKind::File, &path);
                        store::pin(Item::new(ItemKind::File, path, title));
                        bar::reload();
                        schedule_rebuild();
                    }
                }
                B_ADD_FOLDER => {
                    if let Some(path) = crate::actions::pick_file("Pin a folder", true, None) {
                        let title = apps::title_for(ItemKind::Folder, &path);
                        store::pin(Item::new(ItemKind::Folder, path, title));
                        bar::reload();
                        schedule_rebuild();
                    }
                }
                B_ADD_LINK => {
                    if let Some(link) = crate::actions::ask_for_link() {
                        let title = apps::title_for(ItemKind::Url, &link);
                        store::pin(Item::new(ItemKind::Url, link, title));
                        bar::reload();
                        schedule_rebuild();
                    }
                }
                B_IMAGE => choose_media("Choose an image", IMAGE_EXTS),
                B_VIDEO => choose_media("Choose a video", VIDEO_EXTS),
                B_GIF => choose_media("Choose an animation", GIF_EXTS),
                B_CLEAR_MEDIA => {
                    store::update(|c| c.media_path.clear());
                    bar::reload();
                    schedule_rebuild();
                }
                B_SHOW_BAR => bar::show(),
                B_HIDE_BAR => bar::hide(),
                B_LOGIN_SETTINGS => store::open_login_items(),
                B_RESET => {
                    store::reset_appearance();
                    bar::reload();
                    schedule_rebuild();
                }
                B_CLEAR_ITEMS => {
                    store::clear_items();
                    bar::reload();
                    schedule_rebuild();
                }
                B_REPLAY => {
                    store::replay_intro();
                    PANEL_KIND.with(|kind| kind.set(Panel::Welcome));
                    schedule_rebuild();
                }
                B_FINISH => {
                    store::finish_intro();
                    bar::show();
                    close();
                }
                B_FINE_TUNE => {
                    store::finish_intro();
                    PANEL_KIND.with(|kind| kind.set(Panel::Background));
                    schedule_rebuild();
                }
                B_COMMANDS => crate::cmdbar::show(),
                B_QUIT => {
                    NSApplication::sharedApplication(marker()).terminate(None);
                }
                _ => {}
            }
        }

        #[unsafe(method(rebuildNow:))]
        fn rebuild_now(&self, _timer: &NSTimer) {
            rebuild();
        }
    }
);

fn set_value_text(tag: isize, value: f64) {
    let text = match tag {
        F_OPACITY => format!("{}%", (value * 100.0).round() as i64),
        F_ANGLE => format!("{}°", value.round() as i64),
        F_LENGTH => format!("{}%", (value * 100.0).round() as i64),
        F_HIDE_DELAY => format!("{value:.1} s"),
        F_HOVER | F_GLOW | F_PANEL_OPACITY => format!("{}%", (value * 100.0).round() as i64),
        _ => format!("{} pt", value.round() as i64),
    };
    VALUES.with(|values| {
        for (stored, field) in values.borrow().iter() {
            if *stored == tag {
                field.setStringValue(&util::ns(&text));
            }
        }
    });
}
