#[cfg(target_os = "macos")]
mod engine;
#[cfg(target_os = "macos")]
mod lockscreen;
#[cfg(target_os = "macos")]
mod login;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod presets;
#[cfg(target_os = "macos")]
mod sessions;
#[cfg(target_os = "macos")]
pub mod ui;

// Platform-free core (needed by the macOS modules above).
mod library;
mod models;
mod store;

#[cfg(target_os = "macos")]
pub use engine::WallpaperEngine;
