//! Extra docks: one panel per configured dock, each on its own screen edge.
//!
//! The main bar is dock zero and keeps the top-level settings in `bar`. These
//! are the others: each has its own edge, item list, size, appearance and key,
//! and they are rebuilt from the config whenever it changes.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSColor, NSEvent, NSGradient, NSGraphicsContext, NSImage,
    NSPanel, NSScreen, NSStatusWindowLevel, NSTextField, NSView, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSRect};

use crate::config::{Background, Dock, Edge, Item};
use crate::util;
use crate::{actions, apps, store};

thread_local! {
    static PANELS: RefCell<Vec<Retained<NSPanel>>> = const { RefCell::new(Vec::new()) };
}

fn marker() -> MainThreadMarker {
    MainThreadMarker::new().expect("MacPaws runs on the main thread")
}

/// Rebuilds every extra dock from the config. Docks that are hidden are left
/// out; the rest are placed on their edge of the main screen.
pub fn reload() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let old = PANELS.with(|panels| std::mem::take(&mut *panels.borrow_mut()));
    for panel in old {
        panel.orderOut(None);
    }
    let docks = store::with_config(|config| config.docks.clone());
    let mut panels = Vec::new();
    for (index, dock) in docks.iter().enumerate() {
        if !dock.visible {
            continue;
        }
        let panel = build(mtm, index, dock);
        panel.orderFrontRegardless();
        panels.push(panel);
    }
    PANELS.with(|slot| *slot.borrow_mut() = panels);
}

/// Shows or hides one dock, and remembers the choice.
pub fn toggle(index: usize) {
    let name = store::with_config(|config| {
        config
            .docks
            .get(index)
            .map(|dock| (dock.name.clone(), dock.visible))
    });
    let Some((name, visible)) = name else {
        return;
    };
    store::update_dock(&name, |dock| dock.visible = !visible);
    reload();
}

fn build(mtm: MainThreadMarker, index: usize, dock: &Dock) -> Retained<NSPanel> {
    let frame = NSScreen::mainScreen(mtm)
        .or_else(|| NSScreen::screens(mtm).iter().next())
        .map(|screen| screen.visibleFrame())
        .unwrap_or(util::rect(0.0, 0.0, 1440.0, 900.0));
    let (width, height) = dock.size((frame.size.width, frame.size.height));
    let (x, y) = match dock.edge {
        Edge::Bottom => (
            frame.origin.x + (frame.size.width - width) / 2.0,
            frame.origin.y + dock.margin,
        ),
        Edge::Left => (
            frame.origin.x + dock.margin,
            frame.origin.y + (frame.size.height - height) / 2.0,
        ),
        Edge::Right => (
            frame.origin.x + frame.size.width - width - dock.margin,
            frame.origin.y + (frame.size.height - height) / 2.0,
        ),
    };

    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        util::rect(x, y, width, height),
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

    let view = DockView::make(index, dock);
    panel.setContentView(Some(&view));
    panel
}

// MARK: - The dock's view

#[derive(Default)]
struct DockIvars {
    index: Cell<usize>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBDockView"]
    #[ivars = DockIvars]
    struct DockView;

    impl DockView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let Some(dock) = self.dock() else {
                return;
            };
            let bounds = self.bounds();
            if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
                return;
            }
            paint(&dock, bounds);
            let accent = store::with_config(|config| config.accent_hex.clone());
            for (item, rect) in dock.items.iter().zip(self.item_rects(&dock, bounds)) {
                match icon_for(item) {
                    Some(icon) => icon.drawInRect(rect),
                    None => {
                        util::color(&accent, 0.25).setFill();
                        util::rounded(rect, 8.0).fill();
                    }
                }
            }
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            let Some(dock) = self.dock() else {
                return;
            };
            if !dock.show_labels {
                return;
            }
            let rects = self.item_rects(&dock, self.bounds());
            for (label, rect) in self.subviews().iter().zip(rects) {
                let size = label.frame().size;
                label.setFrame(util::rect(
                    rect.origin.x + (rect.size.width - size.width) / 2.0,
                    rect.origin.y - size.height - 2.0,
                    size.width,
                    size.height,
                ));
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let Some(dock) = self.dock() else {
                return;
            };
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let bounds = self.bounds();
            for (item, rect) in dock.items.iter().zip(self.item_rects(&dock, bounds)) {
                if util::rect_contains(rect, point) {
                    actions::run(item);
                    return;
                }
            }
        }
    }
);

impl DockView {
    fn make(index: usize, dock: &Dock) -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, 320.0, 64.0);
        let view: Retained<Self> =
            unsafe { msg_send![Self::alloc(marker()), initWithFrame: frame] };
        view.ivars().index.set(index);
        // Labels are subviews, so they are made once and placed in `layout`.
        // A side dock is only as wide as its thickness, so it has no room.
        if dock.show_labels && dock.edge == Edge::Bottom {
            for item in &dock.items {
                let label =
                    NSTextField::labelWithString(&util::ns(&item.display_title()), marker());
                label.setFont(Some(&util::font(dock.label_size)));
                label.setTextColor(Some(&util::color("#FFFFFF", 0.75)));
                label.sizeToFit();
                view.addSubview(&label);
            }
        }
        view
    }

    fn dock(&self) -> Option<Dock> {
        store::with_config(|config| config.docks.get(self.ivars().index.get()).cloned())
    }

    /// Where each item sits: a row along the bottom edge, a column up the side.
    fn item_rects(&self, dock: &Dock, bounds: NSRect) -> Vec<NSRect> {
        let count = dock.items.len();
        if count == 0 {
            return Vec::new();
        }
        let size = dock.item_size;
        let gap = dock.item_spacing;
        let span = count as f64 * size + (count.saturating_sub(1)) as f64 * gap;
        (0..count)
            .map(|position| {
                let offset = position as f64 * (size + gap);
                match dock.edge {
                    Edge::Bottom => util::rect(
                        (bounds.size.width - span) / 2.0 + offset,
                        (bounds.size.height - size) / 2.0,
                        size,
                        size,
                    ),
                    Edge::Left | Edge::Right => util::rect(
                        (bounds.size.width - size) / 2.0,
                        bounds.size.height - (bounds.size.height - span) / 2.0 - offset - size,
                        size,
                        size,
                    ),
                }
            })
            .collect()
    }
}

/// The dock's own background, border and glow, from its own settings.
fn paint(dock: &Dock, bounds: NSRect) {
    let clip = util::rounded(bounds, dock.corner_radius);
    let graphics = NSGraphicsContext::currentContext();
    if let Some(context) = graphics.as_ref() {
        context.saveGraphicsState();
    }
    clip.addClip();

    match dock.background {
        Background::Color => {
            util::color(&dock.color_hex, dock.opacity).setFill();
            NSBezierPath::fillRect(bounds);
        }
        // An image or video background needs the bar's media loader; a dock
        // falls back to its gradient rather than showing nothing.
        Background::Gradient | Background::Image | Background::Video => {
            let start = util::color(&dock.gradient_start, dock.opacity);
            let end = util::color(&dock.gradient_end, dock.opacity);
            if let Some(gradient) =
                NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &start, &end)
            {
                gradient.drawInRect_angle(bounds, dock.gradient_angle);
            }
        }
    }

    if let Some(context) = graphics.as_ref() {
        context.restoreGraphicsState();
    }

    if dock.glow {
        util::color(&dock.gradient_start, 0.3 * dock.glow_strength).setStroke();
        let path = util::rounded(util::inset(bounds, 1.0, 1.0), dock.corner_radius);
        path.setLineWidth(2.0);
        path.stroke();
    }
    if dock.border {
        util::color("#FFFFFF", 0.12).setStroke();
        let path = util::rounded(util::inset(bounds, 0.5, 0.5), dock.corner_radius);
        path.setLineWidth(1.0);
        path.stroke();
    }
}

/// The item's own icon if it has one, else the icon of the file it points at.
fn icon_for(item: &Item) -> Option<Retained<NSImage>> {
    if let Some(path) = &item.icon_path {
        if let Some(image) = NSImage::initWithContentsOfFile(NSImage::alloc(), &util::ns(path)) {
            return Some(image);
        }
    }
    apps::icon_for_path(item.path()?)
}
