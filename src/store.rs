//! The library state and its file.
//!
//! The store holds the list of wallpapers, the active one and the settings.
//! It writes them to library.json and tells the engine when they change.  No
//! AppKit here, so it runs and its tests pass on any system.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{json, Value};
use url::{Host, Url};

use crate::library;
use crate::models::{
    kind_for, new_id, preset_items, public_host, UserError, WallpaperItem, FIT_MODES,
};

/// The item and settings that the engine needs to show a wallpaper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub paused: bool,
    pub click_through: bool,
    pub muted: bool,
    pub fit: String,
    pub span: bool,
    pub pause_fullscreen: bool,
}

/// What the store asks the engine to do.
pub trait EngineHooks {
    /// Show the item.  Return false when it cannot be shown.
    fn apply(&self, item: &WallpaperItem, options: &Options) -> bool;
    fn clear(&self);
    /// The item left the library.  Stop its surface, if any.
    fn forget(&self, _item: &WallpaperItem) {}
}

/// Launch at Login.  The macOS build gives the ServiceManagement version.
pub trait LoginItem {
    fn is_supported(&self) -> bool;
    fn is_enabled(&self) -> bool;
    fn set(&self, enabled: bool) -> bool;
}

pub fn default_support_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    // The old variable name still works, so an update keeps its settings.
    let override_dir = std::env::var("LIVEMAC_SUPPORT_DIR")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            std::env::var("LIVELY_SUPPORT_DIR")
                .ok()
                .filter(|value| !value.is_empty())
        });
    default_support_dir_in(&home, override_dir.as_deref())
}

pub fn default_support_dir_in(home: &Path, override_dir: Option<&str>) -> PathBuf {
    if let Some(dir) = override_dir.filter(|value| !value.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = home.join("Library").join("Application Support");
    let folder = base.join("LiveMac");
    let old = base.join("LivelyMac");
    // An earlier install keeps its wallpaper list.
    if !folder.exists() && old.is_dir() {
        return old;
    }
    folder
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Null => false,
        Value::Number(number) => number.as_f64().map(|n| n != 0.0).unwrap_or(true),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

pub struct WallpaperStore {
    pub support_dir: PathBuf,
    pub login_item: Option<Rc<dyn LoginItem>>,
    pub engine: Option<Rc<dyn EngineHooks>>,
    pub items: Vec<WallpaperItem>,
    pub active_id: Option<String>,
    pub paused: bool,
    pub click_through: bool,
    pub mute_video: bool,
    pub fit: String,
    pub span: bool,
    pub pause_fullscreen: bool,
    pub login_unavailable: bool,
    pub launch_at_login: bool,
    pub is_loading: bool,
}

impl WallpaperStore {
    pub const SETTING_NAMES: &'static [&'static str] = &[
        "paused",
        "click_through",
        "mute_video",
        "fit",
        "launch_at_login",
        "span",
        "pause_fullscreen",
    ];

    pub fn new(support_dir: Option<&Path>, login_item: Option<Rc<dyn LoginItem>>) -> Self {
        let support_dir = support_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(default_support_dir);
        let mut store = Self {
            support_dir,
            login_item,
            engine: None,
            items: Vec::new(),
            active_id: None,
            paused: false,
            click_through: true,
            mute_video: true,
            fit: "fill".to_string(),
            span: false,
            pause_fullscreen: true,
            login_unavailable: false,
            launch_at_login: false,
            is_loading: true,
        };
        let _ = fs::create_dir_all(&store.support_dir);
        store.load();
        store.is_loading = false;
        store
    }

    // ---------------------------------------------------------- helpers
    pub fn library_path(&self) -> PathBuf {
        self.support_dir.join("library.json")
    }

    pub fn active_item(&self) -> Option<&WallpaperItem> {
        let wanted = self.active_id.as_deref()?;
        self.items.iter().find(|row| row.id == wanted)
    }

    pub fn built_in_items(&self) -> Vec<&WallpaperItem> {
        self.items.iter().filter(|row| row.is_built_in).collect()
    }

    pub fn imported_items(&self) -> Vec<&WallpaperItem> {
        self.items.iter().filter(|row| !row.is_built_in).collect()
    }

    pub fn options(&self) -> Options {
        Options {
            paused: self.paused,
            click_through: self.click_through,
            muted: self.mute_video,
            fit: self.fit.clone(),
            span: self.span,
            pause_fullscreen: self.pause_fullscreen,
        }
    }

    // ---------------------------------------------------------- actions
    /// Make an item active and show it.  On failure the old one comes back.
    fn show(&mut self, item: Option<WallpaperItem>) -> bool {
        let previous = self.active_id.clone();
        self.active_id = item.map(|row| row.id);
        self.save();
        if self.apply() {
            return true;
        }
        self.active_id = previous;
        self.save();
        self.apply();
        false
    }

    /// Show an item.  Returns false and keeps the old one when it fails.
    pub fn activate(&mut self, item: &WallpaperItem) -> bool {
        if self.active_id.as_deref() == Some(item.id.as_str()) {
            // Show it again: the engine may have lost its window, and this
            // is how the user gets the wallpaper back.
            return self.apply();
        }
        self.show(Some(item.clone()))
    }

    /// Copy one file into the library and show it.
    pub fn import_file(&mut self, path: &str) -> Result<WallpaperItem, UserError> {
        if !library::supported(path) {
            return Err(UserError(
                "This format is not supported. Use a video, GIF, picture or web page.".to_string(),
            ));
        }
        let installed = library::copy_file(path, &self.support_dir).map_err(|e| UserError(e.0))?;
        let name = Path::new(path)
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        let item = WallpaperItem::new(name, kind_for(&installed), installed);
        self.items.push(item.clone());
        if !self.show(Some(item.clone())) {
            // A file that cannot be shown must not stay in the library.
            self.items.retain(|row| row.id != item.id);
            self.save();
            self.remove_cached_files(&item);
            return Err(UserError(
                "This file cannot be shown. Check that it plays.".to_string(),
            ));
        }
        Ok(item)
    }

    /// Add a web page.  Return the error text, or Ok(()) when it was added.
    pub fn add_web_wallpaper(&mut self, raw: &str) -> Result<(), UserError> {
        let text = raw.trim();
        // Only https: a plain http page can be changed by the network.
        if text.is_empty()
            || text.contains('\\')
            || text.contains('\0')
            || text.chars().any(char::is_whitespace)
        {
            return Err(UserError("Enter a full https web address.".to_string()));
        }
        let parts = Url::parse(text)
            .map_err(|_| UserError("Enter a full https web address.".to_string()))?;
        if parts.port() == Some(0) {
            return Err(UserError("Enter a full https web address.".to_string()));
        }
        // Reject a user name hidden with an empty user field ("https://@host/").
        let authority = text
            .splitn(2, "://")
            .nth(1)
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("");
        if authority.contains('@') {
            return Err(UserError(
                "Enter a public https web address. A local address is not allowed.".to_string(),
            ));
        }
        if parts.scheme() != "https" || !parts.username().is_empty() || parts.password().is_some() {
            return Err(UserError(
                "Enter a public https web address. A local address is not allowed.".to_string(),
            ));
        }
        let host = match parts.host() {
            Some(Host::Domain(name)) => name.to_string(),
            Some(Host::Ipv4(address)) => address.to_string(),
            Some(Host::Ipv6(address)) => address.to_string(),
            None => {
                return Err(UserError(
                    "Enter a public https web address. A local address is not allowed.".to_string(),
                ))
            }
        };
        if !public_host(&host) {
            return Err(UserError(
                "Enter a public https web address. A local address is not allowed.".to_string(),
            ));
        }
        // The same page must not sit in the library twice, even when the
        // address differs only by case or a trailing slash.
        let normalized = parts.to_string();
        if let Some(existing) = self
            .items
            .iter()
            .find(|row| {
                row.is_remote()
                    && Url::parse(&row.source)
                        .map(|value| value.to_string())
                        .unwrap_or_else(|_| row.source.clone())
                        == normalized
            })
            .cloned()
        {
            if !self.activate(&existing) {
                return Err(UserError(
                    "This web page could not be shown. Check the address.".to_string(),
                ));
            }
            return Ok(());
        }
        // The path tells two pages on one site apart.
        let path = parts.path().trim_end_matches('/');
        let name: String = format!("{host}{path}").chars().take(60).collect();
        let item = WallpaperItem::new(name, "web", text);
        self.items.push(item.clone());
        if !self.show(Some(item.clone())) {
            self.items.retain(|row| row.id != item.id);
            self.save();
            return Err(UserError(
                "This web page could not be shown. Check the address.".to_string(),
            ));
        }
        Ok(())
    }

    /// Add imported items and show the first one.  Return how many stayed.
    pub fn add_imported(&mut self, new_items: Vec<WallpaperItem>) -> usize {
        if new_items.is_empty() {
            return 0;
        }
        let mut added: Vec<WallpaperItem> = Vec::new();
        for mut item in new_items {
            item.id = new_id();
            item.is_built_in = false;
            self.items.push(item.clone());
            added.push(item);
        }
        let count = added.len();
        if !self.show(Some(added[0].clone())) {
            // Keep the library clean: drop the item that cannot be shown.
            let failed = &added[0];
            self.items.retain(|row| row.id != failed.id);
            self.save();
            self.remove_cached_files(failed);
            return count - 1;
        }
        count
    }

    pub fn remove(&mut self, item: &WallpaperItem) {
        if item.is_built_in {
            return;
        }
        let index = self.items.iter().position(|row| row.id == item.id);
        self.items.retain(|row| row.id != item.id);
        if self.active_id.as_deref() == Some(item.id.as_str()) {
            // Show the neighbour, not always the first wallpaper.
            self.active_id = if self.items.is_empty() {
                None
            } else {
                let wanted = index.unwrap_or(0).min(self.items.len() - 1);
                Some(self.items[wanted].id.clone())
            };
        }
        self.save();
        self.apply();
        if let Some(engine) = self.engine.clone() {
            engine.forget(item);
        }
        self.remove_cached_files(item);
    }

    /// Delete only the copy that the importer made.
    pub fn remove_cached_files(&self, item: &WallpaperItem) {
        if item.is_remote() {
            return;
        }
        let root = self.support_dir.join("Wallpapers");
        let Ok(root_path) = fs::canonicalize(&root) else {
            return;
        };
        let source = canonical_or_resolved(Path::new(&item.source));
        let Ok(relative) = source.strip_prefix(&root_path) else {
            return;
        };
        let Some(first) = relative.components().next() else {
            return;
        };
        let name = first.as_os_str().to_string_lossy().into_owned();
        if name.is_empty() || name == "." || name == ".." {
            return;
        }
        let folder = root_path.join(&name);
        if fs::canonicalize(&folder)
            .map(|real| real.parent() != Some(root_path.as_path()))
            .unwrap_or(true)
        {
            return;
        }
        let _ = fs::remove_dir_all(&folder);
    }

    pub fn cycle_next(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let index = self
            .items
            .iter()
            .position(|row| Some(&row.id) == self.active_id.as_ref())
            .map(|value| value as isize)
            .unwrap_or(-1);
        let next = ((index + 1).rem_euclid(self.items.len() as isize)) as usize;
        let item = self.items[next].clone();
        self.activate(&item);
    }

    // ---------------------------------------------------------- settings
    pub fn set_setting(&mut self, name: &str, value: &Value) {
        if !Self::SETTING_NAMES.contains(&name) {
            return;
        }
        if name == "fit" {
            let Some(fit) = value.as_str() else { return };
            if !FIT_MODES.contains(&fit) {
                return;
            }
            if self.fit == fit {
                return;
            }
            self.fit = fit.to_string();
        } else {
            let flag = truthy(value);
            let current = match name {
                "paused" => self.paused,
                "click_through" => self.click_through,
                "mute_video" => self.mute_video,
                "launch_at_login" => self.launch_at_login,
                "span" => self.span,
                "pause_fullscreen" => self.pause_fullscreen,
                _ => return,
            };
            if current == flag {
                return;
            }
            match name {
                "paused" => self.paused = flag,
                "click_through" => self.click_through = flag,
                "mute_video" => self.mute_video = flag,
                "launch_at_login" => self.launch_at_login = flag,
                "span" => self.span = flag,
                "pause_fullscreen" => self.pause_fullscreen = flag,
                _ => {}
            }
        }
        if self.is_loading {
            return;
        }
        if name == "launch_at_login" {
            self.sync_login_item();
            return;
        }
        self.save();
        self.apply();
    }

    pub fn sync_login_item(&mut self) {
        let Some(login) = self.login_item.clone() else {
            // Nothing can register the app, so the switch must not stay on.
            self.launch_at_login = false;
            self.login_unavailable = true;
            self.save();
            return;
        };
        if !login.set(self.launch_at_login) {
            self.launch_at_login = login.is_enabled();
            self.login_unavailable = true;
            self.save();
            return;
        }
        self.login_unavailable = false;
        self.save();
    }

    // ---------------------------------------------------------- engine
    /// Ask the engine to show the active item.  False when it refused.
    pub fn apply(&self) -> bool {
        if self.is_loading {
            return true;
        }
        let Some(item) = self.active_item() else {
            if let Some(engine) = &self.engine {
                engine.clear();
            }
            return true;
        };
        let Some(engine) = &self.engine else {
            return true;
        };
        engine.apply(item, &self.options())
    }

    // ---------------------------------------------------------- file
    pub fn load(&mut self) {
        let presets = preset_items();
        let snapshot: Value = match self.read_snapshot() {
            Ok(value) => value,
            Err(LoadProblem::Corrupt) => {
                // Keep a copy of a broken file, so the old list is not lost.
                let path = self.library_path();
                let _ = fs::copy(&path, path.with_extension("json.corrupt"));
                self.reset_to_presets(presets);
                return;
            }
            Err(LoadProblem::Missing) => {
                self.reset_to_presets(presets);
                return;
            }
        };

        // A wrong file must not stop the app.
        let snapshot = if snapshot.is_object() {
            snapshot
        } else {
            json!({})
        };
        let rows = snapshot
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut merged: Vec<WallpaperItem> = Vec::new();
        let mut seen_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for row in rows.iter().filter(|row| row.is_object()) {
            let mut item = WallpaperItem::from_json(row);
            if item.source.is_empty() {
                continue;
            }
            if !seen_ids.insert(item.id.clone()) {
                // A hand-edited file can repeat an id.  Two cards with one id
                // cannot be told apart, and Remove would delete both rows.
                item.id = new_id();
                seen_ids.insert(item.id.clone());
            }
            merged.push(item);
        }
        let known: std::collections::HashSet<String> = merged
            .iter()
            .filter(|row| row.is_built_in)
            .map(|row| row.source.clone())
            .collect();
        for row in presets {
            if !known.contains(&row.source) {
                merged.push(row);
            }
        }
        let wanted = snapshot
            .get("activeID")
            .and_then(Value::as_str)
            .map(str::to_string);
        self.active_id = wanted
            .filter(|id| merged.iter().any(|row| &row.id == id))
            .or_else(|| merged.first().map(|row| row.id.clone()));
        self.items = merged;

        self.paused = snapshot.get("paused").map(truthy).unwrap_or(false);
        self.click_through = snapshot.get("clickThrough").map(truthy).unwrap_or(true);
        self.mute_video = snapshot.get("muteVideo").map(truthy).unwrap_or(true);
        self.fit = snapshot
            .get("fit")
            .and_then(Value::as_str)
            .filter(|fit| FIT_MODES.contains(fit))
            .unwrap_or("fill")
            .to_string();
        self.span = snapshot.get("span").map(truthy).unwrap_or(false);
        self.pause_fullscreen = snapshot.get("pauseFullscreen").map(truthy).unwrap_or(true);
        self.apply_login_state();
        self.show_preset_when_file_gone();
    }

    fn read_snapshot(&self) -> Result<Value, LoadProblem> {
        let path = self.library_path();
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(LoadProblem::Missing)
            }
            Err(_) => return Err(LoadProblem::Missing),
        };
        if meta.len() > 8 * 1024 * 1024 {
            return Err(LoadProblem::Corrupt);
        }
        let text = fs::read_to_string(&path).map_err(|_| LoadProblem::Missing)?;
        serde_json::from_str(&text).map_err(|_| LoadProblem::Corrupt)
    }

    fn reset_to_presets(&mut self, presets: Vec<WallpaperItem>) {
        self.active_id = presets.first().map(|row| row.id.clone());
        self.items = presets;
        self.apply_login_state();
        self.save();
    }

    /// A local file that went away must not leave the desktop empty.
    ///
    /// The item stays in the library, so the user can see it and remove it.
    pub fn show_preset_when_file_gone(&mut self) {
        let Some(item) = self.active_item().cloned() else {
            return;
        };
        if item.is_remote() || item.kind == "preset" {
            return;
        }
        if Path::new(&item.source).exists() {
            return;
        }
        let first = self.items.iter().find(|row| row.kind == "preset").cloned();
        if let Some(first) = first {
            if Some(&first.id) != self.active_id.as_ref() {
                self.active_id = Some(first.id);
                self.save();
            }
        }
    }

    pub fn apply_login_state(&mut self) {
        let Some(login) = self.login_item.clone() else {
            return;
        };
        if !login.is_supported() {
            // No bundle, or an old macOS: tell the page to disable the switch.
            self.launch_at_login = false;
            self.login_unavailable = true;
            return;
        }
        self.launch_at_login = login.is_enabled();
        self.login_unavailable = false;
    }

    pub fn save(&self) {
        let snapshot = json!({
            "items": self.items.iter().map(WallpaperItem::to_json).collect::<Vec<_>>(),
            "activeID": self.active_id,
            "paused": self.paused,
            "clickThrough": self.click_through,
            "muteVideo": self.mute_video,
            "fit": self.fit,
            "span": self.span,
            "pauseFullscreen": self.pause_fullscreen,
        });
        if let Err(error) = fs::create_dir_all(&self.support_dir) {
            println!("LiveMac: could not save library: {error}");
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.support_dir, fs::Permissions::from_mode(0o700));
        }
        let path = self.library_path();
        static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let temp = path.with_file_name(format!(
            "library.json.tmp.{}-{}",
            std::process::id(),
            SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let text = match serde_json::to_string_pretty(&snapshot) {
            Ok(text) => text,
            Err(error) => {
                println!("LiveMac: could not save library: {error}");
                return;
            }
        };
        if let Err(error) = fs::write(&temp, text) {
            println!("LiveMac: could not save library: {error}");
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&temp, fs::Permissions::from_mode(0o600));
        }
        if let Err(error) = fs::rename(&temp, &path) {
            println!("LiveMac: could not save library: {error}");
        }
    }
}

enum LoadProblem {
    Corrupt,
    Missing,
}

fn canonical_or_resolved(path: &Path) -> PathBuf {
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
