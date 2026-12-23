//! The system Dock.
//!
//! A task bar is only worth using when it replaces the Dock rather than
//! sitting next to it, so MacPaws can auto-hide the real one for as long as it
//! runs. macOS has no public API for that, but the Dock reads `autohide` from
//! its own preferences: the same thing System Settings does. We record the
//! value we found, set it, and put it back when MacPaws quits, whether that is
//! the menu, ⌘Q, Ctrl-C or SIGTERM.
//!
//! Nothing is replaced, injected or patched. If MacPaws is killed outright the
//! saved value stays on disk and the next launch (or `--restore-dock`, or
//! *Leave it alone* in settings) puts the Dock back. `defaults write
//! com.apple.dock autohide -bool false && killall Dock` also does it by hand.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::DockMode;
use crate::store::config_dir;

/// True once this run has borrowed the Dock, so applying the same mode again
/// does not restore and re-hide it for a second flash.
static OWNED: AtomicBool = AtomicBool::new(false);

/// Where the Dock's original value waits while it is borrowed.
fn backup_path() -> PathBuf {
    config_dir().join("dock-original")
}

/// The Dock's `autohide` value, or `None` when it was never set.
fn current() -> Option<bool> {
    let output = Command::new("defaults")
        .args(["read", "com.apple.dock", "autohide"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim() == "1")
}

/// Writes the value and restarts the Dock so it takes effect now. Returns
/// false when `defaults` exists but refused the write; a missing `defaults`
/// (Linux, tests) counts as done because there is no Dock to change.
fn write(value: Option<bool>) -> bool {
    let mut command = Command::new("defaults");
    match value {
        Some(true) => {
            command.args(["write", "com.apple.dock", "autohide", "-bool", "true"]);
        }
        Some(false) => {
            command.args(["write", "com.apple.dock", "autohide", "-bool", "false"]);
        }
        None => {
            command.args(["delete", "com.apple.dock", "autohide"]);
        }
    }
    let written = match command.status() {
        Ok(status) => status.success(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    let _ = Command::new("killall").arg("Dock").status();
    written
}

fn saved() -> Option<String> {
    fs::read_to_string(backup_path())
        .ok()
        .map(|text| text.trim().to_string())
}

/// Whether the Dock is currently hidden on our behalf.
pub fn borrowed() -> bool {
    backup_path().exists()
}

/// Applies a dock mode: hide for this session, auto-hide for good, or keep out.
pub fn apply(mode: DockMode) {
    match mode {
        DockMode::Keep => restore(),
        DockMode::AutoHide => {
            restore();
            // Only touch the Dock if it is not already auto-hiding: every write
            // restarts it, and nobody wants that for a setting they already use.
            if current() != Some(true) {
                write(Some(true));
            }
        }
        DockMode::Hide => {
            // Already borrowed by this run: leave it alone.
            if OWNED.load(Ordering::Relaxed) {
                return;
            }
            // A run that was killed leaves its backup behind. Put the Dock back
            // first, then borrow again, so the original value is read afresh.
            if borrowed() {
                restore();
            }
            let original = match current() {
                Some(true) => "1",
                Some(false) => "0",
                None => "unset",
            };
            if fs::create_dir_all(config_dir()).is_err() {
                return;
            }
            // Write the backup atomically, so a crash mid-write never leaves a
            // half-written original value behind.
            let backup = backup_path();
            let temporary = backup.with_extension("tmp");
            if fs::write(&temporary, original).is_err() {
                return;
            }
            if fs::rename(&temporary, &backup).is_err() {
                return;
            }
            OWNED.store(true, Ordering::Relaxed);
            if current() != Some(true) {
                write(Some(true));
            }
        }
    }
}

/// Puts the Dock back the way it was. Safe to call when nothing was borrowed,
/// including at launch to clear a backup left by a crashed run.
pub fn restore() {
    OWNED.store(false, Ordering::Relaxed);
    let Some(original) = saved() else {
        return;
    };
    let value = match original.as_str() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    };
    if current() != value && !write(value) {
        // The Dock could not be put back. Keep the backup, so the next launch
        // or `dock restore` tries again instead of leaving it hidden for good.
        return;
    }
    let _ = fs::remove_file(backup_path());
    let _ = fs::remove_file(backup_path().with_extension("tmp"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;

    fn fresh_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("taskbar-dock-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_up(name: &str) -> std::path::PathBuf {
        let dir = fresh_dir(name);
        store::set_config_dir_for_tests(Some(dir.clone()));
        OWNED.store(false, Ordering::Relaxed);
        let _ = std::fs::remove_file(backup_path());
        dir
    }

    fn tear_down(dir: std::path::PathBuf) {
        restore();
        store::set_config_dir_for_tests(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn borrowed_is_false_without_a_backup_file() {
        let _guard = store::test_lock();
        let dir = set_up("none");
        assert!(!borrowed());
        tear_down(dir);
    }

    #[test]
    fn restore_puts_the_original_back() {
        let _guard = store::test_lock();
        let dir = set_up("restore");
        std::fs::write(backup_path(), "0").unwrap();
        assert!(borrowed());
        restore();
        assert!(!borrowed(), "restore left the backup behind");
        tear_down(dir);
    }

    #[test]
    fn apply_hide_creates_a_backup() {
        let _guard = store::test_lock();
        let dir = set_up("applyhide");
        apply(DockMode::Hide);
        assert!(borrowed(), "apply(Hide) did not borrow the Dock");
        tear_down(dir);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn apply_hide_replaces_a_leftover_backup() {
        let _guard = store::test_lock();
        let dir = set_up("applystale");
        // A backup left by a run that was killed. apply(Hide) must return the
        // Dock first, then read its value afresh, so the old value is not kept.
        std::fs::write(backup_path(), "0").unwrap();
        apply(DockMode::Hide);
        assert!(borrowed());
        // On Linux the Dock is absent, so the fresh value is "unset".
        assert_eq!(saved().as_deref(), Some("unset"));
        tear_down(dir);
    }

    #[test]
    fn apply_hide_twice_keeps_the_first_borrow() {
        let _guard = store::test_lock();
        let dir = set_up("twice");
        apply(DockMode::Hide);
        // A second borrow would overwrite this marker.
        std::fs::write(backup_path(), "X").unwrap();
        apply(DockMode::Hide);
        assert_eq!(
            saved().as_deref(),
            Some("X"),
            "apply(Hide) borrowed again instead of keeping the first borrow"
        );
        tear_down(dir);
    }
}
