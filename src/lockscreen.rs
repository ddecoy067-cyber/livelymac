//! The lock screen shows the selected screen saver, so this installs ours.
//!
//! macOS gives an app no way to draw on the lock screen.  The saver bundle is
//! loaded by the system in its own process; the app copies it into place.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const SAVER_NAME: &str = "LiveMac.saver";
pub const SAVER_ID: &str = "com.livelymac.saver";

pub fn saver_folder() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    saver_folder_in(&home)
}

pub fn saver_folder_in(home: &Path) -> PathBuf {
    home.join("Library").join("Screen Savers").join(SAVER_NAME)
}

/// The bundle identifier of a .saver, or None when it cannot be read.
pub fn identifier(folder: &Path) -> Option<String> {
    let plist_path = folder.join("Contents").join("Info.plist");
    let file = fs::File::open(plist_path).ok()?;
    let value = plist::Value::from_reader(file).ok()?;
    value
        .as_dictionary()?
        .get("CFBundleIdentifier")?
        .as_string()
        .map(str::to_string)
}

/// True only for our own saver, not for a bundle with the same name.
pub fn is_installed() -> bool {
    is_installed_in(&saver_folder())
}

pub fn is_installed_in(folder: &Path) -> bool {
    folder.is_dir() && identifier(folder).as_deref() == Some(SAVER_ID)
}

/// The resource folder of this app bundle.
///
/// The build and the tests can set `LIVEMAC_RESOURCES`.  A normal app launch
/// from Finder has no such variable, so the path next to the binary is used:
/// `<App>.app/Contents/MacOS/<binary>` -> `<App>.app/Contents/Resources`.
fn resources_dir() -> Option<PathBuf> {
    for name in ["LIVEMAC_RESOURCES", "LIVELY_RESOURCES"] {
        if let Some(value) = std::env::var_os(name) {
            if !value.is_empty() {
                return Some(PathBuf::from(value));
            }
        }
    }
    let exe = std::env::current_exe().ok()?;
    let resources = exe.parent()?.parent()?.join("Resources");
    if resources.is_dir() {
        Some(resources)
    } else {
        None
    }
}

/// The saver inside this app, and only when the identifier is ours.
pub fn bundled_saver() -> Option<PathBuf> {
    bundled_saver_in(&resources_dir()?)
}

pub fn bundled_saver_in(resources: &Path) -> Option<PathBuf> {
    let candidate = resources.join(SAVER_NAME);
    if candidate.is_dir() && identifier(&candidate).as_deref() == Some(SAVER_ID) {
        return Some(candidate);
    }
    None
}

fn copy_library(saver: &Path, support_dir: &Path) -> std::io::Result<()> {
    let source = support_dir.join("library.json");
    if !source.exists() {
        return Ok(());
    }
    let target = saver
        .join("Contents")
        .join("Resources")
        .join("library.json");
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(source, target)?;
    Ok(())
}

/// A changed bundle needs a new signature, or macOS may refuse to load it.
fn sign(saver: &Path) {
    let _ = Command::new("/usr/bin/codesign")
        .args(["--force", "--deep", "--sign", "-"])
        .arg(saver)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn copy_tree(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        let meta = fs::symlink_metadata(&from)?;
        if meta.file_type().is_symlink() {
            let link = fs::read_link(&from)?;
            std::os::unix::fs::symlink(link, &to)?;
        } else if meta.is_dir() {
            copy_tree(&from, &to)?;
        } else if meta.is_file() {
            fs::copy(&from, &to)?;
        }
        // A special file is not copied.
    }
    Ok(())
}

/// Copy the saver into place.  Returns an error text, or None.
pub fn install(support_dir: &Path) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    install_with(support_dir, &home, resources_dir().as_deref())
}

/// The same install, with the home and the app resources given directly.
pub fn install_with(
    support_dir: &Path,
    home: &Path,
    resources: Option<&Path>,
) -> Result<(), String> {
    let source = resources.and_then(bundled_saver_in).ok_or_else(|| {
        "The screen saver is not inside this app. Run Scripts/build.sh again.".to_string()
    })?;

    let target = saver_folder_in(home);
    let temp = PathBuf::from(format!("{}.tmp", target.to_string_lossy()));
    let parent = target
        .parent()
        .ok_or_else(|| "Could not copy the saver: no folder.".to_string())?;
    fs::create_dir_all(parent).map_err(|error| format!("Could not copy the saver: {error}"))?;

    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err("A different screen saver already uses this name.".to_string());
        }
        let id = identifier(&target);
        // Remove only our own saver, never another app's.  A folder with
        // no readable bundle is a broken leftover, so a new copy replaces
        // it.  A plain file is not ours either.
        if let Some(id) = &id {
            if id != SAVER_ID {
                return Err("A different screen saver already uses this name.".to_string());
            }
        } else if !meta.is_dir() {
            return Err("A different screen saver already uses this name.".to_string());
        }
    }

    if fs::symlink_metadata(&temp).is_ok() {
        let _ = fs::remove_dir_all(&temp);
        let _ = fs::remove_file(&temp);
    }
    if let Err(error) = copy_tree(&source, &temp) {
        let _ = fs::remove_dir_all(&temp);
        return Err(format!("Could not copy the saver: {error}"));
    }
    if fs::symlink_metadata(&target).is_ok() {
        if target.is_dir()
            && !fs::symlink_metadata(&target)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
        {
            fs::remove_dir_all(&target).map_err(|error| {
                let _ = fs::remove_dir_all(&temp);
                format!("Could not copy the saver: {error}")
            })?;
        } else {
            fs::remove_file(&target).map_err(|error| {
                let _ = fs::remove_dir_all(&temp);
                format!("Could not copy the saver: {error}")
            })?;
        }
    }
    if let Err(error) = fs::rename(&temp, &target) {
        let _ = fs::remove_dir_all(&temp);
        return Err(format!("Could not copy the saver: {error}"));
    }

    // The saver also reads the library from Application Support.
    let _ = copy_library(&target, support_dir);
    sign(&target);
    Ok(())
}
