//! The parts of LivelyMac that need no window.
//!
//! These modules compile and pass their tests on Linux and on macOS.  The
//! window, the wallpaper engine and the presets use AppKit and are built only
//! on macOS.

pub mod library;
pub mod lockscreen;
pub mod models;
pub mod store;

#[cfg(target_os = "macos")]
pub mod engine;
#[cfg(target_os = "macos")]
pub mod login;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
pub mod presets;
#[cfg(target_os = "macos")]
pub mod sessions;
#[cfg(target_os = "macos")]
pub mod ui;
