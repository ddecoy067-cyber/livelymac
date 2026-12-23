//! MacPaws — a floating task bar for macOS, and the same command panel,
//! language and timers on Linux.
//!
//! The shared half (`color`, `config`, `script`, `shortcuts`, `store`,
//! `sys`, `timers`, `ui`, `widgets`) has no AppKit in it: the macOS window code
//! lives behind `cfg` so the language, the settings file, the widgets and the
//! platform actions can be built and tested on Linux, where the terminal front
//! end (`tui`) runs them.

// The config schema and the platform layer describe both front ends; the
// terminal build genuinely uses less of it than the AppKit one.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod cancel;
mod color;
mod config;
mod script;
mod shortcuts;
mod store;
mod sys;
mod timers;
mod ui;
mod widgets;

#[cfg(target_os = "macos")]
mod actions;
#[cfg(target_os = "macos")]
mod apps;
#[cfg(target_os = "macos")]
mod bar;
#[cfg(target_os = "macos")]
mod cmdbar;
mod dock;
#[cfg(target_os = "macos")]
mod docks;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod live;
#[cfg(target_os = "macos")]
mod settings;
#[cfg(target_os = "macos")]
mod util;

#[cfg(not(target_os = "macos"))]
mod tui;

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    tui::run();
}
