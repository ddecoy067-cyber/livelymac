//! Font tools for LiveMac, written in Rust only.
//!
//! The crate has seven parts:
//!
//! * [`image`] loads pictures into a small grey image.
//! * [`shapes`] finds text lines and letters in a picture.
//! * [`trace`] turns letter shapes into a TrueType font.
//! * [`font`] reads font files and compares their metrics.
//! * [`scrape`] reads a page and separates the main video from other assets.
//! * [`subsets`] stores finished extracts on GitHub and downloads them again.
//! * [`pipeline`] joins the parts into one "make a font from a wallpaper" run.

pub mod font;
pub mod image;
pub mod pipeline;
pub mod scrape;
pub mod shapes;
pub mod subsets;
pub mod trace;

/// The version written into each subset manifest.
pub const TOOL_VERSION: &str = "fontkit 1.0.0";
