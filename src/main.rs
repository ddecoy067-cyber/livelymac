//! LivelyMac: an animated wallpaper app for macOS.

fn main() {
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("LiveMac needs macOS 13 or later. It cannot run on Linux or Windows.");
        std::process::exit(1);
    }
    #[cfg(target_os = "macos")]
    {
        std::process::exit(livelymac::ui::run());
    }
}
