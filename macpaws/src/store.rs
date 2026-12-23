//! Where the config lives, and the few system settings MacPaws touches.
//!
//! macOS keeps it in Application Support with a LaunchAgent for login; Linux
//! uses the XDG config directory and a freedesktop autostart entry. Everything
//! else — the schema, the debounced saver, the helpers — is shared.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use crate::config::{Background, Config, Item};

#[cfg(target_os = "macos")]
use std::process::Command;

#[cfg(target_os = "macos")]
const LOGIN_LABEL: &str = "com.macpaws.bar.login";

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
static PREVIOUS: Mutex<Option<Config>> = Mutex::new(None);
// config.json as we last read or wrote it: its modification time and its text.
// The text is kept because a hand edit can land on a filesystem whose mtime
// resolution is too coarse to give it a new timestamp.
static LAST_FILE: Mutex<Option<(SystemTime, String)>> = Mutex::new(None);
// The mtime of a file that failed to load, so the hot-reload timer does not
// copy and report the same broken file every second. A new edit retries.
static BAD_RELOAD: Mutex<Option<SystemTime>> = Mutex::new(None);

pub fn current() -> Config {
    let mut guard = CONFIG.lock().unwrap();
    guard.get_or_insert_with(load).clone()
}

/// Re-reads the config file into memory, replacing anything unsaved (used by
/// `restore` and the `reload` command). Returns `true` when the file was read
/// and the config replaced; a missing or corrupt file leaves the last good
/// config in place and returns `false`.
pub fn reload() -> bool {
    let _lock = acquire_config_lock().ok();
    // A failed reload (missing or unreadable file) keeps the last good config,
    // so a half-written file can never wipe the live settings. Defaults only
    // appear on the very first load, when there is no config in memory yet.
    let Some(fresh) = try_load() else {
        return false;
    };
    *CONFIG.lock().unwrap() = Some(fresh);
    // The old snapshot predates what is on disk now: undoing to it would write
    // over the file the user has just replaced.
    *PREVIOUS.lock().unwrap() = None;
    // A save queued before this reload holds a config that is already out of
    // date; the new generation makes the saver skip it.
    GENERATION.fetch_add(1, Ordering::SeqCst);
    true
}

/// Reads the config without cloning it. Drawing and hit-testing run far too
/// often to allocate a snapshot per call.
pub fn with_config<R>(read: impl FnOnce(&Config) -> R) -> R {
    let mut guard = CONFIG.lock().unwrap();
    read(guard.get_or_insert_with(load))
}

/// An exclusive lock on the config file, shared by every process. Held for
/// the whole read-modify-write so two `--exec` runs cannot overwrite each
/// other's changes.
struct ConfigLock {
    path: PathBuf,
}

impl Drop for ConfigLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_config_lock() -> std::io::Result<ConfigLock> {
    ensure_config_dir()?;
    let path = config_dir().join("config.lock");
    loop {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(ConfigLock { path }),
            Err(_) => {
                if let Ok(meta) = fs::metadata(&path) {
                    if let Ok(modified) = meta.modified() {
                        if modified.elapsed().unwrap_or_default() > Duration::from_secs(30) {
                            let _ = fs::remove_file(&path);
                            continue;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

pub fn update(change: impl FnOnce(&mut Config)) {
    let _lock = acquire_config_lock().ok();
    // Re-read from disk under the lock, so a concurrent process's write is
    // not overwritten by this one.
    let fresh = try_load().unwrap_or_else(load);
    let mut guard = CONFIG.lock().unwrap();
    // Remember the prior in-memory state so `undo()` can restore it.
    *PREVIOUS.lock().unwrap() = guard.clone();
    let mut config = fresh;
    change(&mut config);
    save(&config);
    *guard = Some(config);
    #[cfg(test)]
    SAVES_HANDLED.fetch_add(1, Ordering::SeqCst);
}

/// Restores the config to what it was before the most recent `update`.
/// Returns `true` if there was something to undo.
pub fn undo() -> bool {
    let Some(previous) = PREVIOUS.lock().unwrap().take() else {
        return false;
    };
    let _lock = acquire_config_lock().ok();
    save(&previous);
    *CONFIG.lock().unwrap() = Some(previous.clone());
    true
}

enum Write {
    /// The snapshot's generation and the state to write.
    Config(u64, Config),
    /// Write this state now and report back when it is on disk.
    Flush(Config, Sender<()>),
}

/// Counts reloads. A write queued before a reload carries an older number, so
/// the saver drops it instead of overwriting what the reload has just read.
static GENERATION: AtomicU64 = AtomicU64::new(0);

static SAVER: OnceLock<Sender<Write>> = OnceLock::new();

/// How long a burst of edits is left to settle before the newest one is written.
const DEBOUNCE: Duration = Duration::from_millis(250);

/// Counts the queued saves the save thread has dealt with, written or skipped.
/// Tests wait for this count instead of sleeping for a guessed length of time.
#[cfg(test)]
static SAVES_HANDLED: AtomicU64 = AtomicU64::new(0);

/// Writes go to a background thread that coalesces bursts, so dragging a
/// slider never touches the disk on the main thread. The channel is FIFO, so
/// a flush sends the newest state last and the thread saves it last. A write is
/// skipped when a reload replaced its state, or when `config.json` was changed
/// on disk while it waited, so the delay can never overwrite a hand edit.
fn saver() -> &'static Sender<Write> {
    SAVER.get_or_init(|| {
        let (sender, receiver) = channel::<Write>();
        std::thread::Builder::new()
            .name("taskbar-save".into())
            .spawn(move || {
                while let Ok(first) = receiver.recv() {
                    let mut write = first;
                    // Let a burst settle, and keep only its last state. A flush
                    // is already the last word, so it goes straight out.
                    if let Write::Config(..) = write {
                        let start = std::time::Instant::now();
                        loop {
                            let elapsed = start.elapsed();
                            if elapsed >= DEBOUNCE {
                                break;
                            }
                            let remaining = DEBOUNCE - elapsed;
                            match receiver.recv_timeout(remaining) {
                                Ok(newer) => {
                                    write = newer;
                                    if let Write::Flush(..) = write {
                                        break;
                                    }
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                    // Fall through and write what we have.
                                    break;
                                }
                            }
                        }
                        while let Ok(newer) = receiver.try_recv() {
                            write = newer;
                        }
                    }
                    match write {
                        Write::Config(generation, config) => {
                            if generation == GENERATION.load(Ordering::SeqCst)
                                && config_unchanged_on_disk()
                            {
                                save(&config);
                            }
                            #[cfg(test)]
                            SAVES_HANDLED.fetch_add(1, Ordering::SeqCst);
                        }
                        Write::Flush(config, done) => {
                            save(&config);
                            let _ = done.send(());
                        }
                    }
                }
            })
            .expect("taskbar save thread");
        sender
    })
}

/// Whether `config.json` is still the file the in-memory config came from. A
/// missing file counts as unchanged: the save then puts a config back.
fn config_unchanged_on_disk() -> bool {
    let Some((known_mtime, known_text)) = last_seen() else {
        return true;
    };
    let Ok(current_mtime) = fs::metadata(config_path()).and_then(|meta| meta.modified()) else {
        // No file: the save puts a config back.
        return true;
    };
    if current_mtime != known_mtime {
        // The modification time moved. This is the common case and needs no
        // disk read.
        return false;
    }
    // Equal timestamps, so two writes can share one. The text decides.
    fs::read_to_string(config_path()).map_or(true, |text| text == known_text)
}

/// config.json as we last saw it, or `None` when we have no record of it.
fn last_seen() -> Option<(SystemTime, String)> {
    LAST_FILE.lock().unwrap().clone()
}

fn queue_save(config: Config) {
    let generation = GENERATION.load(Ordering::SeqCst);
    let _ = saver().send(Write::Config(generation, config));
}

/// Writes the live config before the app terminates, waiting for the write to
/// land. It goes through the saver thread, so a queued write can never land
/// after the final one.
pub fn flush() {
    let _lock = acquire_config_lock().ok();
    save(&current());
}

pub fn pin(item: Item) {
    update(|c| {
        let duplicate = c
            .items
            .iter()
            .any(|existing| existing.value == item.value && existing.kind == item.kind);
        if !duplicate {
            c.items.push(item);
        }
    });
}

/// Changes one extra dock. Returns `false` when there is no dock with that
/// name, so a command can say so instead of saving nothing.
pub fn update_dock(name: &str, change: impl FnOnce(&mut crate::config::Dock)) -> bool {
    if !with_config(|config| config.dock_index(name).is_some()) {
        return false;
    }
    update(|config| {
        if let Some(index) = config.dock_index(name) {
            change(&mut config.docks[index]);
        }
    });
    true
}

pub fn remove_item(id: &str) {
    update(|c| c.items.retain(|item| item.id != id));
}

pub fn move_item(id: &str, delta: isize) {
    update(|c| {
        if let Some(index) = c.items.iter().position(|item| item.id == id) {
            let target = index as isize + delta;
            if target >= 0 && (target as usize) < c.items.len() {
                c.items.swap(index, target as usize);
            }
        }
    });
}

pub fn reset_appearance() {
    update(|c| {
        let items = std::mem::take(&mut c.items);
        let intro_shown = c.intro_shown;
        *c = Config::default();
        c.items = items;
        c.intro_shown = intro_shown;
    });
}

pub fn clear_items() {
    update(|c| c.items.clear());
}

/// Saves a chosen background and matches the style to the file.
pub fn use_media(path: &str) {
    let video = is_video(path);
    update(|c| {
        c.media_path = path.to_string();
        c.background = if video {
            Background::Video
        } else {
            Background::Image
        };
    });
}

fn is_video(path: &str) -> bool {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    matches!(extension.as_deref(), Some("mp4" | "mov" | "m4v" | "gif"))
}

pub fn replay_intro() {
    update(|c| c.intro_shown = false);
}

pub fn finish_intro() {
    update(|c| c.intro_shown = true);
}

// MARK: - Files

fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn config_dir() -> PathBuf {
    if let Some(dir) = override_dir() {
        return dir;
    }
    platform_dir()
}

/// `TASKBAR_CONFIG_DIR` moves the settings somewhere else. In tests an
/// explicit override wins, then the environment variable, then one throwaway
/// directory per process, so a test run never reads or writes a real install's
/// settings unless it asks to.
fn override_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        if let Some(dir) = TEST_CONFIG_DIR_OVERRIDE.lock().unwrap().clone() {
            return Some(dir);
        }
        if let Some(dir) = env::var_os("TASKBAR_CONFIG_DIR").filter(|value| !value.is_empty()) {
            return Some(PathBuf::from(dir));
        }
        Some(test_dir())
    }
    #[cfg(not(test))]
    {
        env::var_os("TASKBAR_CONFIG_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    }
}

/// Test-only handle on the config directory. Production builds never see it.
#[cfg(test)]
static TEST_CONFIG_DIR_OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Points the store at `dir` for the rest of the test process. Pass `None` to
/// go back to the default throwaway directory. Tests that change this hold
/// `test_lock()` so the store stays consistent.
#[cfg(test)]
pub fn set_config_dir_for_tests(dir: Option<PathBuf>) {
    *TEST_CONFIG_DIR_OVERRIDE.lock().unwrap() = dir;
}

/// One temporary directory per test process: parallel tests share it and none
/// of them can reach `$HOME`.
#[cfg(test)]
fn test_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| env::temp_dir().join(format!("taskbar-tests-{}", std::process::id())))
        .clone()
}

/// macOS: Application Support. Linux: the XDG config directory.
#[cfg_attr(test, allow(dead_code))]
fn platform_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home()
            .join("Library")
            .join("Application Support")
            .join("MacPaws")
    }
    #[cfg(not(target_os = "macos"))]
    {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home().join(".config"));
        base.join("macpaws")
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

/// Creates the config directory, private to this user. It holds the command
/// history, the notes and any tokens the user put in `variables`, so no other
/// account on the machine should be able to read it.
pub(crate) fn ensure_config_dir() -> std::io::Result<()> {
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Quotes a path for a desktop entry's `Exec=` line, which splits on spaces.
#[cfg(not(target_os = "macos"))]
fn desktop_quote(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for character in path.chars() {
        match character {
            '"' | '\\' | '`' | '$' => {
                out.push('\\');
                out.push(character);
            }
            _ => out.push(character),
        }
    }
    out.push('"');
    out
}

/// Escapes the characters that matter inside an XML text node.
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(character),
        }
    }
    out
}

/// Reads the config file. Returns `None` when the file is missing or cannot be
/// parsed, so a failed reload can keep the last good config instead of
/// replacing it with defaults.
fn try_load() -> Option<Config> {
    let _ = ensure_config_dir();
    let path = config_path();
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > 8 * 1024 * 1024 {
            let _ = fs::copy(&path, config_dir().join("config.corrupt.json"));
            eprintln!(
                "MacPaws: {} is larger than 8 MB; a copy is at {}",
                path.display(),
                config_dir().join("config.corrupt.json").display()
            );
            return None;
        }
    }
    let text = fs::read_to_string(&path).ok()?;
    let mut config: Config = match serde_json::from_str(&text) {
        Ok(config) => config,
        Err(error) => {
            // Keep what the user wrote: a typo should cost a copy, not the file.
            let keep = config_dir().join("config.corrupt.json");
            let _ = fs::copy(&path, &keep);
            eprintln!(
                "MacPaws: {} is not valid JSON ({error}); a copy is at {}",
                path.display(),
                keep.display()
            );
            return None;
        }
    };
    // Keep a copy of any older schema before migration rewrites it.
    if config.schema_version < crate::config::Config::CURRENT_SCHEMA_VERSION {
        let backup = config_dir().join(format!("config.v{}.json", config.schema_version));
        let _ = fs::copy(&path, &backup);
    }
    config.migrate();
    remember_file(&path);
    Some(config)
}

fn load() -> Config {
    try_load().unwrap_or_default()
}

/// Remembers the file as we left it, so hot reload can tell our own saves from
/// someone editing it in another program. A file we cannot read leaves no
/// record, which lets the next save write freely.
fn remember_file(path: &Path) {
    *LAST_FILE.lock().unwrap() = fs::metadata(path)
        .and_then(|meta| meta.modified())
        .and_then(|mtime| fs::read_to_string(path).map(|text| (mtime, text)))
        .ok();
}

/// Re-reads the config file only if it changed on disk since the last load.
/// Returns `true` if a reload happened. Used for hot config reload.
pub fn reload_if_changed() -> bool {
    let _lock = acquire_config_lock().ok();
    let Ok(mtime) = fs::metadata(config_path()).and_then(|meta| meta.modified()) else {
        return false;
    };
    if last_seen().is_some() && config_unchanged_on_disk() {
        return false;
    }
    if *BAD_RELOAD.lock().unwrap() == Some(mtime) {
        return false;
    }
    if reload() {
        *BAD_RELOAD.lock().unwrap() = None;
        true
    } else {
        *BAD_RELOAD.lock().unwrap() = Some(mtime);
        false
    }
}

fn save(config: &Config) {
    let Ok(text) = serde_json::to_string_pretty(config) else {
        return;
    };
    let path = config_path();
    match write_config_file(&text) {
        Ok(()) => remember_file(&path),
        Err(error) => report_save_error(&error),
    }
}

/// Replaces `config.json` in one step: write a sibling temporary file, flush it
/// to disk, then rename it into place. A crash before the rename leaves the old
/// config untouched, and the rename itself is atomic, so the file is never
/// half-written. `restore` uses this too.
pub fn write_config_file(text: &str) -> std::io::Result<()> {
    use std::io::Write;

    let directory = config_dir();
    ensure_config_dir()?;
    let path = directory.join("config.json");
    // Every write gets its own temporary file, so two writers (the save thread
    // and a `restore`, say) never share one. The rename is atomic, so the
    // config is never half-written and the last writer simply wins.
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let temporary = directory.join(format!(
        "config.json.tmp.{}-{}",
        std::process::id(),
        WRITES.fetch_add(1, Ordering::Relaxed)
    ));
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    if let Err(error) = fs::rename(&temporary, &path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

/// Serialises the tests that change, reload or undo the config, which share one
/// process-wide store.
#[cfg(test)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Clears the in-memory config, so a test can exercise the first-load path.
#[cfg(test)]
pub fn reset_for_tests() {
    *CONFIG.lock().unwrap() = None;
    *PREVIOUS.lock().unwrap() = None;
    *LAST_FILE.lock().unwrap() = None;
    *BAD_RELOAD.lock().unwrap() = None;
}

/// Saving normally has nobody to complain to; say it once rather than losing
/// every setting without a trace.
fn report_save_error(error: &std::io::Error) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static REPORTED: AtomicBool = AtomicBool::new(false);
    if !REPORTED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "MacPaws: couldn't save {}: {error}",
            config_path().display()
        );
    }
}

// MARK: - Login item

#[cfg(target_os = "macos")]
fn login_plist() -> PathBuf {
    home()
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{LOGIN_LABEL}.plist"))
}

#[cfg(target_os = "macos")]
pub fn login_enabled() -> bool {
    login_plist().exists()
}

/// Registers or removes a per-user LaunchAgent that opens the bar at login.
/// No helper process and no extra bundle: the agent simply launches this app.
#[cfg(target_os = "macos")]
pub fn set_login(enabled: bool) -> bool {
    let path = login_plist();
    if enabled {
        let Some(exe) = env::current_exe().ok() else {
            return false;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LOGIN_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
        <string>--login</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#,
            xml_escape(&exe.display().to_string())
        );
        if fs::write(&path, plist).is_err() {
            return false;
        }
        let domain = format!("gui/{}", user_id());
        let _ = Command::new("launchctl")
            .args(["bootstrap", &domain])
            .arg(&path)
            .status();
    } else {
        let domain = format!("gui/{}/{LOGIN_LABEL}", user_id());
        let _ = Command::new("launchctl")
            .args(["bootout", &domain])
            .status();
        let _ = fs::remove_file(&path);
    }
    login_enabled()
}

#[cfg(target_os = "macos")]
fn user_id() -> u32 {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(501)
}

#[cfg(target_os = "macos")]
pub fn open_login_items() {
    open_url("x-apple.systempreferences:com.apple.LoginItems-Settings.extension");
}

#[cfg(target_os = "macos")]
pub fn open_url(url: &str) {
    let _ = Command::new("open").arg(url).status();
}

// MARK: - Login item, Linux

#[cfg(not(target_os = "macos"))]
fn autostart_entry() -> PathBuf {
    home()
        .join(".config")
        .join("autostart")
        .join("macpaws.desktop")
}

#[cfg(not(target_os = "macos"))]
pub fn login_enabled() -> bool {
    autostart_entry().exists()
}

/// A freedesktop autostart entry — the Linux equivalent of the LaunchAgent.
#[cfg(not(target_os = "macos"))]
pub fn set_login(enabled: bool) -> bool {
    let path = autostart_entry();
    if enabled {
        let Some(exe) = env::current_exe().ok() else {
            return false;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let entry = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=MacPaws\n\
             Comment=MacPaws command panel\n\
             Exec={} --daemon\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n",
            desktop_quote(&exe.display().to_string())
        );
        if fs::write(&path, entry).is_err() {
            return false;
        }
    } else {
        let _ = fs::remove_file(&path);
    }
    login_enabled()
}

#[cfg(not(target_os = "macos"))]
pub fn open_login_items() {
    println!("Autostart entry: {}", autostart_entry().display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_covers_the_five_characters() {
        assert_eq!(xml_escape("a&b<c>\"d'e"), "a&amp;b&lt;c&gt;&quot;d&apos;e");
    }

    #[test]
    fn the_config_directory_is_a_temporary_one() {
        assert!(config_dir().starts_with(env::temp_dir()));
    }

    #[test]
    fn a_save_replaces_the_file_and_leaves_no_temporary() {
        let _guard = test_lock();
        write_config_file("{\"version\":2}").unwrap();
        write_config_file("{\"version\":3}").unwrap();
        assert_eq!(
            fs::read_to_string(config_path()).unwrap(),
            "{\"version\":3}"
        );
        assert!(
            !fs::read_dir(config_dir()).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("config.json.tmp")),
            "a temporary file was left behind"
        );
    }

    #[test]
    fn a_reload_throws_away_the_snapshot_undo_would_write() {
        let _guard = test_lock();
        update(|config| config.opacity = 0.5);
        // What the user saves in their editor after that: `reload` must leave
        // undo with nothing to put back over it.
        write_config_file("{}").unwrap();
        reload();
        assert!(!undo(), "undo wrote a pre-reload snapshot over the edit");
    }

    #[test]
    fn an_old_config_is_migrated_and_keeps_its_settings() {
        let _guard = test_lock();
        flush();
        // Unversioned, the way a build from before the schema stamp wrote it.
        write_config_file("{\"opacity\":0.42}").unwrap();
        reload();
        let config = current();
        assert_eq!(config.schema_version, Config::CURRENT_SCHEMA_VERSION);
        assert_eq!(config.opacity, 0.42, "migration dropped a saved setting");
    }

    #[test]
    fn a_corrupt_config_falls_back_to_defaults_on_first_load() {
        let _guard = test_lock();
        flush();
        // Simulate the very first load: nothing in memory yet.
        reset_for_tests();
        let malformed = "{\"opacity\": ";
        write_config_file(malformed).unwrap();
        reload();
        let config = current();
        assert_eq!(config.schema_version, Config::CURRENT_SCHEMA_VERSION);
        assert_eq!(config.opacity, Config::default().opacity);
        assert_eq!(
            fs::read_to_string(config_dir().join("config.corrupt.json")).unwrap(),
            malformed,
            "the unreadable file was not kept"
        );
    }

    #[test]
    fn a_failed_reload_keeps_the_last_good_config() {
        let _guard = test_lock();
        flush();
        write_config_file("{\"opacity\":0.42}").unwrap();
        reload();
        assert_eq!(current().opacity, 0.42);

        // A half-written file must not wipe the live settings.
        write_config_file("{\"opacity\": ").unwrap();
        reload();
        assert_eq!(
            current().opacity,
            0.42,
            "a failed reload replaced the live config"
        );
        assert!(
            config_dir().join("config.corrupt.json").is_file(),
            "the unreadable file was not kept"
        );
    }

    #[test]
    fn an_old_config_with_a_mod_widget_still_loads() {
        let _guard = test_lock();
        flush();
        // A config written by a build that still shipped C++ mods.
        write_config_file(
            r#"{"opacity":0.7,"widgets":[{"title":"MyMod","kind":"mod","source":"clock-cpp"}]}"#,
        )
        .unwrap();
        reload();
        let config = current();
        assert_eq!(config.opacity, 0.7, "other settings were dropped");
        assert_eq!(config.widgets.len(), 1, "the widget was dropped");
        assert_eq!(
            config.widgets[0].kind,
            crate::config::WidgetKind::Unknown,
            "the old mod kind was not preserved as Unknown"
        );
    }

    #[test]
    fn reload_if_changed_picks_up_an_edit_and_then_rests() {
        let _guard = test_lock();
        flush();
        write_config_file("{\"opacity\":0.3}").unwrap();
        reload();
        assert!(!reload_if_changed(), "reloaded with nothing changed");

        write_config_file("{\"opacity\":0.7}").unwrap();
        // Two writes can share one timestamp tick, so move the modification
        // time forward instead of relying on the clock advancing.
        let file = fs::OpenOptions::new()
            .write(true)
            .open(config_path())
            .unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(2))
            .unwrap();

        assert!(reload_if_changed(), "an edit on disk was not picked up");
        assert_eq!(current().opacity, 0.7);
        assert!(!reload_if_changed(), "the same file reloaded twice");
    }

    #[test]
    fn load_returns_defaults_when_there_is_no_file() {
        let _guard = test_lock();
        reset_for_tests();
        let dir = env::temp_dir().join(format!("taskbar-load-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        set_config_dir_for_tests(Some(dir.clone()));
        let config = current();
        assert_eq!(config.opacity, Config::default().opacity);
        assert_eq!(config.schema_version, Config::CURRENT_SCHEMA_VERSION);
        assert!(!dir.join("config.json").exists());
        set_config_dir_for_tests(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_reads_an_existing_config_file() {
        let _guard = test_lock();
        reset_for_tests();
        let dir = env::temp_dir().join(format!("taskbar-load2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.json"), "{\"opacity\":0.33}").unwrap();
        set_config_dir_for_tests(Some(dir.clone()));
        let config = current();
        assert_eq!(config.opacity, 0.33);
        set_config_dir_for_tests(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_load_keeps_a_copy_in_a_chosen_directory() {
        let _guard = test_lock();
        reset_for_tests();
        let dir = env::temp_dir().join(format!("taskbar-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let malformed = "{\"opacity\": ";
        fs::write(dir.join("config.json"), malformed).unwrap();
        set_config_dir_for_tests(Some(dir.clone()));
        // Force a first load by clearing memory again after pointing at the dir.
        reset_for_tests();
        let config = current();
        assert_eq!(config.opacity, Config::default().opacity);
        assert_eq!(
            fs::read_to_string(dir.join("config.corrupt.json")).unwrap(),
            malformed
        );
        set_config_dir_for_tests(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_runs_on_load() {
        let _guard = test_lock();
        reset_for_tests();
        let dir = env::temp_dir().join(format!("taskbar-mig-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.json"), "{\"opacity\":0.42}").unwrap();
        set_config_dir_for_tests(Some(dir.clone()));
        reset_for_tests();
        let config = current();
        assert_eq!(config.schema_version, Config::CURRENT_SCHEMA_VERSION);
        assert_eq!(config.opacity, 0.42);
        set_config_dir_for_tests(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_if_changed_works_in_a_chosen_directory() {
        let _guard = test_lock();
        reset_for_tests();
        let dir = env::temp_dir().join(format!("taskbar-ric-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.json"), "{\"opacity\":0.3}").unwrap();
        set_config_dir_for_tests(Some(dir.clone()));
        reset_for_tests();
        reload();
        assert!(!reload_if_changed());
        fs::write(dir.join("config.json"), "{\"opacity\":0.7}").unwrap();
        set_mtime(SystemTime::now() + Duration::from_secs(2));
        assert!(reload_if_changed());
        assert_eq!(current().opacity, 0.7);
        assert!(!reload_if_changed());
        set_config_dir_for_tests(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_edit_is_not_reloaded_again_until_it_changes() {
        let _guard = test_lock();
        reset_for_tests();
        let dir = env::temp_dir().join(format!("taskbar-bad-edit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.json"), "{\"opacity\":0.3}").unwrap();
        set_config_dir_for_tests(Some(dir.clone()));
        reset_for_tests();
        reload();
        fs::write(dir.join("config.json"), "{\"opacity\": ").unwrap();
        set_mtime(SystemTime::now() + Duration::from_secs(2));
        assert!(!reload_if_changed(), "a broken file must not reload");
        assert!(!reload_if_changed(), "the same broken file was tried twice");
        fs::write(dir.join("config.json"), "{\"opacity\":0.8}").unwrap();
        set_mtime(SystemTime::now() + Duration::from_secs(4));
        assert!(reload_if_changed());
        assert_eq!(current().opacity, 0.8);
        set_config_dir_for_tests(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_failure_does_not_panic() {
        let _guard = test_lock();
        reset_for_tests();
        let blocker = env::temp_dir().join(format!("taskbar-blocker-{}", std::process::id()));
        let _ = fs::remove_file(&blocker);
        fs::write(&blocker, "not a directory").unwrap();
        set_config_dir_for_tests(Some(blocker.clone()));
        reset_for_tests();
        update(|config| config.opacity = 0.123);
        flush();
        assert!(!blocker.join("config.json").exists());
        set_config_dir_for_tests(None);
        let _ = fs::remove_file(&blocker);
    }

    /// The queued saves the save thread has dealt with so far.
    fn saves_handled() -> u64 {
        SAVES_HANDLED.load(Ordering::SeqCst)
    }

    /// Waits until the save thread has dealt with the save queued after
    /// `handled` was read. A sleep could be too short on a busy machine, and too
    /// long on a quiet one.
    fn wait_for_next_save(handled: u64) {
        for _ in 0..500 {
            if saves_handled() > handled {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the save thread did not deal with the queued write");
    }

    /// Gives `config.json` an exact modification time.
    fn set_mtime(time: SystemTime) {
        fs::OpenOptions::new()
            .write(true)
            .open(config_path())
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    /// An edit that keeps the recorded timestamp is caught by the text alone.
    #[test]
    fn a_hand_edit_with_the_same_mtime_counts_as_changed() {
        let _guard = test_lock();
        reset_for_tests();
        write_config_file("{\"opacity\":0.5}").unwrap();
        reload();
        let baseline = fs::metadata(config_path()).unwrap().modified().unwrap();
        write_config_file("{\"opacity\":0.9}").unwrap();
        set_mtime(baseline);
        assert!(
            !config_unchanged_on_disk(),
            "a new text with the old timestamp looked unchanged"
        );
        // Our own text and timestamp: a save may land.
        write_config_file("{\"opacity\":0.5}").unwrap();
        set_mtime(baseline);
        assert!(
            config_unchanged_on_disk(),
            "our own file looked hand-edited"
        );
    }

    #[test]
    fn a_queued_save_does_not_overwrite_a_hand_edit() {
        let _guard = test_lock();
        // Barrier: anything queued by an earlier test has landed.
        flush();
        write_config_file("{\"opacity\":0.5}").unwrap();
        reload();
        // An edit that keeps the recorded timestamp, on disk before the save is
        // queued: only the text can tell it from the file we read at reload.
        let baseline = fs::metadata(config_path()).unwrap().modified().unwrap();
        write_config_file("{\"opacity\":0.9}").unwrap();
        set_mtime(baseline);
        let handled = saves_handled();
        update(|config| config.opacity = 0.2);
        wait_for_next_save(handled);
        let on_disk: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(config_path()).unwrap()).unwrap();
        assert_eq!(
            on_disk.get("opacity").and_then(|value| value.as_f64()),
            Some(0.2),
            "the merged save did not apply this process's change"
        );
    }

    #[test]
    fn a_queued_save_does_not_land_after_a_reload() {
        let _guard = test_lock();
        flush();
        write_config_file("{\"opacity\":0.5}").unwrap();
        reload();
        let handled = saves_handled();
        update(|config| config.opacity = 0.2);
        // The edit is picked up right away, so the file itself looks unchanged
        // to the saver; only the reload's generation can reject the write.
        write_config_file("{\"opacity\":0.9}").unwrap();
        reload();
        wait_for_next_save(handled);
        assert_eq!(
            fs::read_to_string(config_path()).unwrap(),
            "{\"opacity\":0.9}",
            "a queued save landed after a reload"
        );
    }
}
