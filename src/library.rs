//! Catalogue links and the pack importer.
//!
//! The importer is the only part that writes wallpaper files.  It copies a
//! pack into Application Support and refuses paths, links and archives that
//! could leave the pack folder or fill the disk.

use std::ffi::CString;
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::models::{has_ext, kind_for, new_id, WallpaperItem, IMAGE_EXT, VIDEO_EXT, WEB_EXT};

pub const MAX_PACK_BYTES: u64 = 4 * 1024 * 1024 * 1024;
pub const MAX_PACK_FILES: usize = 20_000;
pub const MAX_ZIP_ENTRIES: usize = MAX_PACK_FILES;
pub const MAX_ZIP_RATIO: u64 = 200;
pub const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
pub const MANIFESTS: &[&str] = &["project.json", "LivelyInfo.json", "livelyinfo.json"];
pub const MANIFEST_KEYS: &[&str] = &["file", "File", "FileName", "filename"];

/// The limits on one import.  The tests use small values.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_pack_bytes: u64,
    pub max_pack_files: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_pack_bytes: MAX_PACK_BYTES,
            max_pack_files: MAX_PACK_FILES,
        }
    }
}

/// A pack could not be installed.  The text is shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError(pub String);

impl ImportError {
    fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }
}

impl fmt::Display for ImportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}

pub struct Catalogue {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub symbol: &'static str,
    pub browse: &'static str,
    pub links: &'static [(&'static str, &'static str)],
}

pub const CATALOGUES: &[Catalogue] = &[
    Catalogue {
        id: "lively",
        name: "Lively Wallpaper",
        summary: "91 animated wallpapers made for Lively. Download them with the Lively app, then install the pack here.",
        symbol: "sparkles",
        browse: "https://livelywallpaper.net/wallpapers/",
        links: &[
            ("All wallpapers", "https://livelywallpaper.net/wallpapers/"),
            ("Games", "https://livelywallpaper.net/categories/games/"),
            ("Space", "https://livelywallpaper.net/categories/space/"),
            ("Nature", "https://livelywallpaper.net/categories/nature/"),
            ("Abstract", "https://livelywallpaper.net/categories/abstract/"),
            ("Minimal", "https://livelywallpaper.net/categories/minimal/"),
            ("Cozy", "https://livelywallpaper.net/categories/cozy/"),
            ("Pixel Art", "https://livelywallpaper.net/categories/pixels/"),
            ("3D", "https://livelywallpaper.net/categories/3d/"),
            ("Neon", "https://livelywallpaper.net/categories/neon/"),
            ("Dark", "https://livelywallpaper.net/categories/dark/"),
            ("Cute", "https://livelywallpaper.net/categories/cute/"),
            ("Productivity", "https://livelywallpaper.net/categories/productivity/"),
        ],
    },
    Catalogue {
        id: "engineSpace",
        name: "Wallpaper Engine Space",
        summary: "A catalogue of Steam Workshop wallpapers. Subscribe in Steam to get the files.",
        symbol: "square.grid.2x2",
        browse: "https://www.wallpaperengine.space/wallpaper",
        links: &[
            ("Discover", "https://www.wallpaperengine.space/wallpaper"),
            ("Popular", "https://www.wallpaperengine.space/wallpaper?sort=popular"),
            ("Trending", "https://www.wallpaperengine.space/wallpaper?sort=trending"),
            ("New", "https://www.wallpaperengine.space/wallpaper?sort=added"),
            ("Categories", "https://www.wallpaperengine.space/categories"),
            ("Collections", "https://www.wallpaperengine.space/collections"),
        ],
    },
    Catalogue {
        id: "engineOfficial",
        name: "Wallpaper Engine",
        summary: "The Windows app and the Steam Workshop. Wallpapers are free to subscribe.",
        symbol: "pc",
        browse: "https://www.wallpaperengine.io/en",
        links: &[
            ("Official site", "https://www.wallpaperengine.io/en"),
            ("Steam Workshop", "https://steamcommunity.com/app/431960/workshop/"),
            ("Get the app on Steam", "https://store.steampowered.com/app/431960/"),
            ("Android app", "https://www.wallpaperengine.io/android/en"),
        ],
    },
];

fn inside(base: &Path, target: &Path) -> bool {
    let base = fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let target = resolve(target);
    target == base || target.starts_with(&base)
}

/// Resolve a path the way `realpath` does, also when the last part is missing.
fn resolve(path: &Path) -> PathBuf {
    if let Ok(real) = fs::canonicalize(path) {
        return real;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => fs::canonicalize(parent)
            .map(|folder| folder.join(name))
            .unwrap_or_else(|_| path.to_path_buf()),
        _ => path.to_path_buf(),
    }
}

/// Join a manifest path to its pack, or refuse a path outside the pack.
pub fn confined(relative: &str, folder: &Path) -> Option<PathBuf> {
    if relative.is_empty() || relative.contains('\0') || relative.starts_with('/') {
        return None;
    }
    let target = folder.join(relative);
    if !inside(folder, &target) {
        return None;
    }
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return None;
        }
    }
    let real_parent = fs::canonicalize(target.parent()?).ok()?;
    let folder_real = fs::canonicalize(folder).ok()?;
    if !inside(&folder_real, &real_parent) {
        return None;
    }
    Some(target)
}

fn safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.contains('\0')
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains(':')
    {
        return false;
    }
    !name
        .replace('\\', "/")
        .split('/')
        .any(|part| part == ".." || part == ".")
}

/// Free space on the disk that holds a folder, or -1 when unknown.
pub fn free_bytes(folder: Option<&Path>) -> i64 {
    let fallback = std::env::temp_dir();
    let folder = folder.unwrap_or(&fallback);
    let Ok(text) = CString::new(folder.as_os_str().as_bytes()) else {
        return -1;
    };
    // SAFETY: `text` is a valid C string, and `stat` is a plain output buffer.
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(text.as_ptr(), &mut stat) != 0 {
            return -1;
        }
        (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64) as i64
    }
}

/// Read the zip index before extraction.  Return the unpacked size.
///
/// Unsafe content is refused here, before anything is written.
pub fn validate_zip(path: &str) -> Result<u64, ImportError> {
    validate_zip_with(path, &Limits::default())
}

fn validate_zip_with(path: &str, limits: &Limits) -> Result<u64, ImportError> {
    let file =
        File::open(path).map_err(|_| ImportError::new("The .zip file could not be opened."))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|_| ImportError::new("The .zip file could not be opened."))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(ImportError::new("The .zip file holds too many files."));
    }
    let mut total: u64 = 0;
    let mut compressed: u64 = 0;
    for index in 0..archive.len() {
        let info = archive
            .by_index(index)
            .map_err(|_| ImportError::new("The .zip file is not valid. It was not opened."))?;
        if !safe_name(info.name()) {
            return Err(ImportError::new(
                "The .zip file holds an unsafe path. It was not opened.",
            ));
        }
        if info.encrypted() {
            return Err(ImportError::new(
                "The .zip file is encrypted. It was not opened.",
            ));
        }
        if let Some(mode) = info.unix_mode() {
            if (mode & 0xF000) == 0xA000 {
                return Err(ImportError::new(
                    "The .zip file holds a link. It was not opened.",
                ));
            }
        }
        total = total.saturating_add(info.size());
        compressed = compressed.saturating_add(info.compressed_size());
        if total > limits.max_pack_bytes {
            return Err(ImportError::new("This pack is larger than 4 GB."));
        }
        // Check each entry as well: one small file can hide a bomb.
        if info.compressed_size() > 0 && info.size() / info.compressed_size() > MAX_ZIP_RATIO {
            return Err(ImportError::new(
                "The .zip file expands too much. It was not opened.",
            ));
        }
        if compressed > 0 && total / compressed > MAX_ZIP_RATIO {
            return Err(ImportError::new(
                "The .zip file expands too much. It was not opened.",
            ));
        }
    }
    Ok(total)
}

/// Write the checked entries under `destination`.  The names are checked again
/// here, so a changed archive cannot escape the folder.
fn extract_zip(path: &str, destination: &Path, limits: &Limits) -> Result<(), ImportError> {
    let file =
        File::open(path).map_err(|_| ImportError::new("The .zip file could not be opened."))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|_| ImportError::new("The .zip file could not be opened."))?;
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| ImportError::new("The .zip file is not valid. It was not opened."))?;
        if !safe_name(entry.name()) || entry.encrypted() {
            return Err(ImportError::new(
                "The .zip file holds an unsafe path. It was not opened.",
            ));
        }
        let mut target = destination.to_path_buf();
        for part in entry.name().replace('\\', "/").split('/') {
            if !part.is_empty() {
                target.push(part);
            }
        }
        if entry.is_dir() || entry.name().ends_with('/') {
            fs::create_dir_all(&target).map_err(|error| ImportError::new(error.to_string()))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| ImportError::new(error.to_string()))?;
        }
        let mut output =
            File::create(&target).map_err(|error| ImportError::new(error.to_string()))?;
        let remaining = limits.max_pack_bytes.saturating_sub(total);
        let copied = io::copy(&mut entry.by_ref().take(remaining + 1), &mut output)
            .map_err(|error| ImportError::new(error.to_string()))?;
        total = total.saturating_add(copied);
        if copied > remaining || total > limits.max_pack_bytes {
            return Err(ImportError::new("This pack is larger than 4 GB."));
        }
    }
    Ok(())
}

/// Copy the real files of a pack.  Links are skipped, and size and count are capped.
pub fn copy_folder(source: &Path, support_dir: &Path) -> Result<PathBuf, ImportError> {
    copy_folder_with(source, support_dir, &Limits::default())
}

fn copy_folder_with(
    source: &Path,
    support_dir: &Path,
    limits: &Limits,
) -> Result<PathBuf, ImportError> {
    let destination = support_dir.join("Wallpapers").join(new_id());
    fs::create_dir_all(&destination).map_err(|error| ImportError::new(error.to_string()))?;
    let mut copied_bytes: u64 = 0;
    let mut copied_files: usize = 0;
    let result = copy_folder_walk(
        source,
        &destination,
        Path::new(""),
        &mut copied_bytes,
        &mut copied_files,
        limits,
    );
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&destination);
        return Err(error);
    }
    Ok(destination)
}

fn copy_folder_walk(
    source: &Path,
    destination: &Path,
    relative: &Path,
    copied_bytes: &mut u64,
    copied_files: &mut usize,
    limits: &Limits,
) -> Result<(), ImportError> {
    let target_dir = destination.join(relative);
    fs::create_dir_all(&target_dir).map_err(|error| ImportError::new(error.to_string()))?;
    let entries = fs::read_dir(source).map_err(|error| ImportError::new(error.to_string()))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_text) = name.to_str() else {
            continue;
        };
        if name_text.starts_with('.') {
            continue;
        }
        let full = entry.path();
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue; // a link is not copied
        }
        if meta.is_dir() {
            copy_folder_walk(
                &full,
                destination,
                &relative.join(name_text),
                copied_bytes,
                copied_files,
                limits,
            )?;
        } else if meta.is_file() {
            *copied_bytes = copied_bytes.saturating_add(meta.len());
            if *copied_bytes > limits.max_pack_bytes {
                return Err(ImportError::new("This pack is larger than 4 GB."));
            }
            *copied_files += 1;
            if *copied_files > limits.max_pack_files {
                return Err(ImportError::new("This pack holds too many files."));
            }
            fs::copy(&full, target_dir.join(name_text))
                .map_err(|error| ImportError::new(error.to_string()))?;
        }
        // A pipe or another special file is not copied.
    }
    Ok(())
}

fn detect_pack(folder: &Path) -> Option<(Option<String>, PathBuf)> {
    for manifest_name in MANIFESTS {
        let manifest = folder.join(manifest_name);
        let Ok(meta) = fs::metadata(&manifest) else {
            continue;
        };
        if meta.len() > MAX_MANIFEST_BYTES {
            continue; // a huge manifest must not fill the memory
        }
        let Ok(text) = fs::read_to_string(&manifest) else {
            continue;
        };
        let Ok(row) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if !row.is_object() {
            continue;
        }
        let title = row
            .get("title")
            .and_then(|value| value.as_str())
            .or_else(|| row.get("Title").and_then(|value| value.as_str()))
            .map(str::to_string);
        let mut candidates: Vec<String> = Vec::new();
        for key in MANIFEST_KEYS {
            if let Some(value) = row.get(*key).and_then(|value| value.as_str()) {
                candidates.push(value.to_string());
            }
        }
        if let Some(names) = row.get("FileNames").and_then(|value| value.as_array()) {
            candidates.extend(
                names
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string)),
            );
        }
        for candidate in candidates.iter().take(200) {
            if candidate
                .replace('\\', "/")
                .split('/')
                .any(|part| part.starts_with('.'))
            {
                continue; // the copy skips dot files and dot folders
            }
            let Some(media) = confined(candidate, folder) else {
                continue;
            };
            if media.is_file() {
                return Some((title, media));
            }
        }
    }
    None
}

fn find_media(folder: &Path) -> Option<PathBuf> {
    let mut fallback: Option<PathBuf> = None;
    match find_media_walk(folder, 0, &mut fallback) {
        Some(found) => Some(found),
        None => fallback,
    }
}

fn find_media_walk(folder: &Path, depth: usize, fallback: &mut Option<PathBuf>) -> Option<PathBuf> {
    let mut folders: Vec<PathBuf> = Vec::new();
    let entries = fs::read_dir(folder).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_text) = name.to_str() else {
            continue;
        };
        if name_text.starts_with('.') {
            continue;
        }
        let full = entry.path();
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if depth < 3 && folders.len() < 32 {
                folders.push(full);
            }
        } else if meta.is_file() {
            let lower = name_text.to_ascii_lowercase();
            if has_ext(&lower, VIDEO_EXT) {
                return Some(full);
            }
            if fallback.is_none() && (has_ext(&lower, WEB_EXT) || has_ext(&lower, IMAGE_EXT)) {
                *fallback = Some(full);
            }
        }
    }
    for child in folders {
        if let Some(found) = find_media_walk(&child, depth + 1, fallback) {
            return Some(found);
        }
    }
    None
}

/// The folder a local page may read: its own pack root, when it has one.
///
/// The importer copies the whole pack, and a page in a subfolder still needs
/// the files next to the manifest (`../assets/style.css`).
pub fn read_root(media: &str) -> String {
    let mut folder = match Path::new(media).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => return media.to_string(),
    };
    for _ in 0..4 {
        let Some(parent) = folder.parent() else { break };
        if parent.as_os_str().is_empty() || parent == folder {
            break;
        }
        if MANIFESTS.iter().any(|name| parent.join(name).is_file()) {
            folder = parent.to_path_buf();
        } else {
            break;
        }
    }
    folder.to_string_lossy().into_owned()
}

/// True when this file is a video, picture or web page we can show.
pub fn supported(path: &str) -> bool {
    has_ext(path, VIDEO_EXT) || has_ext(path, WEB_EXT) || has_ext(path, IMAGE_EXT)
}

/// Copy one media file into the library, so it stays when the original moves.
pub fn copy_file(source: &str, support_dir: &Path) -> Result<String, ImportError> {
    let source_path = Path::new(source);
    let meta =
        fs::metadata(source_path).map_err(|_| ImportError::new("This file cannot be read."))?;
    if !meta.is_file() {
        return Err(ImportError::new("This file cannot be read."));
    }
    if meta.len() > MAX_PACK_BYTES {
        return Err(ImportError::new("This file is larger than 4 GB."));
    }
    let folder = support_dir.join("Wallpapers").join(new_id());
    fs::create_dir_all(&folder).map_err(|error| ImportError::new(error.to_string()))?;
    let Some(file_name) = source_path.file_name() else {
        let _ = fs::remove_dir_all(&folder);
        return Err(ImportError::new("This file cannot be read."));
    };
    let target = folder.join(file_name);
    let result = (|| -> Result<(), ImportError> {
        fs::copy(source_path, &target).map_err(|error| ImportError::new(error.to_string()))?;
        // The file can grow while it is copied, so check the copy again.
        let size = fs::metadata(&target)
            .map_err(|error| ImportError::new(error.to_string()))?
            .len();
        if size > MAX_PACK_BYTES {
            return Err(ImportError::new("This file is larger than 4 GB."));
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&folder);
        return Err(error);
    }
    Ok(target.to_string_lossy().into_owned())
}

fn install_pack(
    media: &Path,
    title: Option<&str>,
    fallback_name: Option<&str>,
    support_dir: &Path,
    pack_root: Option<&Path>,
    limits: &Limits,
) -> Result<WallpaperItem, ImportError> {
    let media_text = media.to_string_lossy();
    if !supported(&media_text) {
        return Err(ImportError::new(
            "This format is not supported. A Wallpaper Engine scene.pkg cannot be played. Use a video, web page or picture wallpaper.",
        ));
    }
    let root = match pack_root {
        Some(root) => root,
        None => media.parent().unwrap_or(Path::new("")),
    };
    let destination = copy_folder_with(root, support_dir, limits)?;
    let relative = media.strip_prefix(root).unwrap_or(media);
    let installed = destination.join(relative);
    let name = title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| fallback_name.map(str::to_string))
        .unwrap_or_else(|| {
            media
                .file_stem()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
    let installed_text = installed.to_string_lossy().into_owned();
    Ok(WallpaperItem::new(
        name,
        kind_for(&installed_text),
        installed_text,
    ))
}

type Pack = (PathBuf, (Option<String>, PathBuf), String);

fn packs_in(folder: &Path) -> Vec<Pack> {
    let mut children = Vec::new();
    let Ok(entries) = fs::read_dir(folder) else {
        return children;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_text) = name.to_str() else {
            continue;
        };
        if name_text.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        if let Some(pack) = detect_pack(&path) {
            children.push((path, pack, name_text.to_string()));
        }
    }
    children
}

fn install_folder(
    folder: &Path,
    fallback_name: Option<&str>,
    support_dir: &Path,
    notes: &mut Vec<String>,
    limits: &Limits,
) -> Result<Vec<WallpaperItem>, ImportError> {
    let mut found: Vec<WallpaperItem> = Vec::new();
    let mut children = packs_in(folder);
    if children.is_empty() {
        // A .zip often holds one top folder, and the packs sit inside it.
        // Look one level deeper before the folder is treated as one pack.
        if let Ok(entries) = fs::read_dir(folder) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name_text) = name.to_str() else {
                    continue;
                };
                if name_text.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    continue;
                }
                children.extend(packs_in(&path));
            }
        }
    }

    // One pack in a .zip takes the name of the zip file, not the name of the
    // folder inside it.  A folder of several packs keeps the child names.
    let fallback = if children.len() == 1 {
        fallback_name
    } else {
        None
    };
    for (path, (title, media), child_name) in &children {
        let chosen = fallback.unwrap_or(child_name);
        match install_pack(
            media,
            title.as_deref(),
            Some(chosen),
            support_dir,
            Some(path),
            limits,
        ) {
            Ok(item) => found.push(item),
            Err(error) => notes.push(format!("{child_name}: {error}")),
        }
    }
    if !found.is_empty() {
        return Ok(found);
    }

    if let Some((title, media)) = detect_pack(folder) {
        found.push(install_pack(
            &media,
            title.as_deref(),
            fallback_name,
            support_dir,
            Some(folder),
            limits,
        )?);
        return Ok(found);
    }

    let Some(media) = find_media(folder) else {
        return Err(ImportError::new(
            "No video, picture or web page was found in this folder.",
        ));
    };
    found.push(install_pack(
        &media,
        None,
        fallback_name,
        support_dir,
        Some(folder),
        limits,
    )?);
    Ok(found)
}

/// Install downloads and folders.  Returns the items and user-facing notes.
pub fn import_contents(paths: &[String], support_dir: &Path) -> (Vec<WallpaperItem>, Vec<String>) {
    import_contents_with_limits(paths, support_dir, Limits::default())
}

/// The same import, with explicit limits.  The tests use small limits.
pub fn import_contents_with_limits(
    paths: &[String],
    support_dir: &Path,
    limits: Limits,
) -> (Vec<WallpaperItem>, Vec<String>) {
    let limits = &limits;
    let mut items: Vec<WallpaperItem> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    for path in paths {
        let trimmed = path.trim_end_matches('/');
        let name = Path::new(trimmed)
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        let result: Result<(), ImportError> = (|| {
            let source = Path::new(path);
            if source.is_dir() {
                items.extend(install_folder(
                    source,
                    None,
                    support_dir,
                    &mut notes,
                    limits,
                )?);
                return Ok(());
            }
            if has_ext(path, &["zip"]) {
                let total = validate_zip_with(path, limits)?;
                // The pack is unpacked and then copied, so it needs about
                // twice its size.  Refuse now, not halfway through.
                let free = free_bytes(None).min(free_bytes(Some(support_dir)));
                if free >= 0 && (total as i64).saturating_mul(2) + 32 * 1024 * 1024 > free {
                    return Err(ImportError::new(
                        "Not enough free disk space. This pack needs about twice its size.",
                    ));
                }
                let temp = std::env::temp_dir().join(format!("livelymac-{}", new_id()));
                fs::create_dir_all(&temp).map_err(|error| ImportError::new(error.to_string()))?;
                let result = (|| -> Result<(), ImportError> {
                    extract_zip(path, &temp, limits)?;
                    let stem = Path::new(&name)
                        .file_stem()
                        .map(|value| value.to_string_lossy().into_owned());
                    items.extend(install_folder(
                        &temp,
                        stem.as_deref(),
                        support_dir,
                        &mut notes,
                        limits,
                    )?);
                    Ok(())
                })();
                let _ = fs::remove_dir_all(&temp);
                return result;
            }
            if supported(path) {
                let installed = copy_file(path, support_dir)?;
                let stem = Path::new(path)
                    .file_stem()
                    .map(|value| value.to_string_lossy().into_owned())
                    .unwrap_or_default();
                items.push(WallpaperItem::new(stem, kind_for(&installed), installed));
                return Ok(());
            }
            Err(ImportError::new(
                "This format is not supported. Use a video, web page or picture wallpaper.",
            ))
        })();
        if let Err(error) = result {
            notes.push(format!("{name}: {error}"));
        }
    }

    (items, notes)
}

/// True when the file is a special file (a pipe, a socket or a device).
pub fn is_special(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let mode = meta.mode() & 0o170000;
            mode != 0o100000 && mode != 0o040000 && mode != 0o120000
        }
        Err(_) => false,
    }
}
