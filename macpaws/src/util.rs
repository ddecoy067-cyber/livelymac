//! Small shared helpers. No state lives here.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSBezierPath, NSColor, NSFont, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

pub fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect {
        origin: NSPoint { x, y },
        size: NSSize { width, height },
    }
}

pub fn size(width: f64, height: f64) -> NSSize {
    NSSize { width, height }
}

pub fn rect_contains(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x
        && p.x <= r.origin.x + r.size.width
        && p.y >= r.origin.y
        && p.y <= r.origin.y + r.size.height
}

pub fn inset(r: NSRect, dx: f64, dy: f64) -> NSRect {
    rect(
        r.origin.x + dx,
        r.origin.y + dy,
        (r.size.width - dx * 2.0).max(0.0),
        (r.size.height - dy * 2.0).max(0.0),
    )
}

/// Lets us pass any Objective-C object where `&AnyObject` is expected.
pub fn obj_ref<T: objc2::Message + ?Sized>(obj: &T) -> &AnyObject {
    unsafe { &*(obj as *const T as *const AnyObject) }
}

pub fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// The hover help text AppKit shows for a view (`NSView.toolTip`).
pub fn set_tooltip(view: &NSView, text: &str) {
    let tip = ns(text);
    unsafe {
        let _: () = objc2::msg_send![view, setToolTip: &*tip];
    }
}

/// The colour for a hex string at the given opacity; unknown strings are black.
/// The hex itself is parsed by the shared `color::rgba`.
pub fn color(hex: &str, alpha: f64) -> Retained<NSColor> {
    let parsed = crate::color::rgba(hex);
    let (r, g, b) = parsed.map_or((0, 0, 0), |c| (c.r, c.g, c.b));
    let alpha = parsed.map_or(1.0, |c| c.a as f64 / 255.0) * alpha;
    NSColor::colorWithSRGBRed_green_blue_alpha(
        r as f64 / 255.0,
        g as f64 / 255.0,
        b as f64 / 255.0,
        alpha.clamp(0.0, 1.0),
    )
}

pub fn hex_from_color(color: &NSColor) -> String {
    let channel = |value: f64| (value * 255.0).round().clamp(0.0, 255.0) as i64;
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(color.redComponent()),
        channel(color.greenComponent()),
        channel(color.blueComponent())
    )
}

pub fn font(size: f64) -> Retained<NSFont> {
    NSFont::systemFontOfSize(size)
}

pub fn bold_font(size: f64) -> Retained<NSFont> {
    NSFont::boldSystemFontOfSize(size)
}

/// A fixed-pitch font, so the command console lines up like code.
pub fn mono_font(size: f64) -> Retained<NSFont> {
    NSFont::userFixedPitchFontOfSize(size).unwrap_or_else(|| NSFont::systemFontOfSize(size))
}

pub fn label_color() -> Retained<NSColor> {
    NSColor::labelColor()
}

pub fn secondary_color() -> Retained<NSColor> {
    NSColor::secondaryLabelColor()
}

pub fn rounded(rect: NSRect, radius: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, radius, radius)
}
