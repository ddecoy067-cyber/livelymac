//! Small helpers that bridge Rust and Objective-C.  macOS only.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSColor;
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSArray, NSNumber, NSString, NSURL};

/// A new `NSString` from a Rust string.
pub fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

pub fn url_from_path(path: &str) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&ns(path))
}

pub fn url_from_string(text: &str) -> Option<Retained<NSURL>> {
    NSURL::URLWithString(&ns(text))
}

/// Cast an Objective-C or Core Foundation object to `AnyObject`.
///
/// # Safety
///
/// `value` must be a valid Objective-C object or a toll-free bridged CFTyped
/// value that the receiver can retain (for example `CGColor` or `CGImage`).
pub unsafe fn as_any<T: ?Sized>(value: &T) -> &AnyObject {
    &*(value as *const T as *const AnyObject)
}

/// A small list of numbers, as `NSArray<NSNumber>`.
pub fn number_array(values: &[f64]) -> Retained<NSArray<NSNumber>> {
    let rows: Vec<Retained<NSNumber>> = values
        .iter()
        .map(|value| NSNumber::numberWithDouble(*value))
        .collect();
    NSArray::from_retained_slice(&rows)
}

/// A small list of objects, as `NSArray<AnyObject>`.
///
/// # Safety
///
/// Every value must be a valid Objective-C object.
pub unsafe fn any_array(values: &[&AnyObject]) -> Retained<NSArray> {
    NSArray::from_slice(values)
}

pub fn srgb(red: f64, green: f64, blue: f64, alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, alpha)
}

pub fn cg_color(color: &NSColor) -> Retained<CGColor> {
    color.CGColor()
}
