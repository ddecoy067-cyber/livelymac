//! Everything that touches the operating system.
//!
//! `script` speaks only in terms of this module, so the language, the settings
//! and the timers are the same on both platforms while the calls underneath
//! are not: AppKit and `osascript` on macOS, the usual freedesktop tools on
//! Linux. Every function here is called once per command the user typed.

use std::process::Command;

#[cfg(target_os = "macos")]
mod mac;

#[cfg(not(target_os = "macos"))]
mod linux;

/// A swappable system backend. `script` talks to the OS only through this
/// trait, so the command table can be exercised on any host by installing a
/// mock.
///
/// `shell`, `weather` and `version` behave the same everywhere and have real
/// defaults. The rest panic by default, so a test mock only implements the
/// commands it exercises; `Platform` implements every one.
pub trait System: Send + Sync {
    fn shell(&self, script: &str) -> Result<String, String> {
        shell(script)
    }
    fn weather(&self, city: &str) -> Result<String, String> {
        weather(city)
    }
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }
    fn open_path(&self, _path: &str) -> bool {
        unimplemented!("not implemented")
    }
    fn open_url(&self, _url: &str) -> bool {
        unimplemented!("not implemented")
    }
    fn open_app(&self, _name: &str) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn calendar(&self, _days: u64) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn player(&self, _player: &str, _action: &str, _level: Option<u32>) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn lock(&self) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn display_sleep(&self) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn keep_awake(&self, _seconds: u64) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn battery(&self) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn ip(&self) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn volume(&self, _level: u32) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn say(&self, _text: &str) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn shortcut(&self, _name: &str) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn screenshot(&self, _clip: bool) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn notify(&self, _title: &str, _body: &str) {
        unimplemented!("not implemented")
    }
    fn copy_to_clipboard(&self, _text: &str) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn uptime(&self) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn disk(&self) -> Result<String, String> {
        unimplemented!("not implemented")
    }
    fn mem(&self) -> Result<String, String> {
        unimplemented!()
    }
    fn date(&self) -> Result<String, String> {
        Command::new("date")
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .map_err(|error| format!("couldn't read the date: {error}"))
    }
    fn hostname(&self) -> Result<String, String> {
        Command::new("hostname")
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .map_err(|error| format!("couldn't read the hostname: {error}"))
    }
    fn whoami(&self) -> Result<String, String> {
        if let Ok(name) = std::env::var("USER").or_else(|_| std::env::var("USERNAME")) {
            if !name.is_empty() {
                return Ok(name);
            }
        }
        Command::new("whoami")
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .map_err(|error| format!("couldn't read the user name: {error}"))
    }
}

/// Zero-sized handle to the real platform backend.
pub struct Platform;

static DEFAULT_SYS: std::sync::OnceLock<std::sync::Arc<dyn System>> = std::sync::OnceLock::new();

fn default_sys() -> std::sync::Arc<dyn System> {
    DEFAULT_SYS
        .get_or_init(|| std::sync::Arc::new(Platform))
        .clone()
}

thread_local! {
    static OVERRIDE: std::cell::RefCell<Option<std::sync::Arc<dyn System>>> =
        std::cell::RefCell::new(None);
}

/// The active system backend: a mock if one was installed on this thread,
/// otherwise the platform implementation.
pub fn sys() -> std::sync::Arc<dyn System> {
    OVERRIDE.with(|cell| cell.borrow().clone().unwrap_or_else(default_sys))
}

/// Installs a mock backend on the current thread. Only test builds need it, so
/// it is compiled only for tests; a release build has no way to swap the
/// backend out.
#[cfg(test)]
pub fn set_sys(system: std::sync::Arc<dyn System>) {
    OVERRIDE.with(|cell| *cell.borrow_mut() = Some(system));
}

/// Clears any mock backend on the current thread. Test builds only, like
/// `set_sys`.
#[cfg(test)]
pub fn reset_sys() {
    OVERRIDE.with(|cell| *cell.borrow_mut() = None);
}

/// A fresh temporary file, private to this user. `create_new` refuses to
/// follow a symlink planted at the name, and the random suffix makes the name
/// hard to guess, so a shared temp directory cannot redirect the write.
///
/// Returns `None` when no file could be made; callers then fall back to
/// discarding the output.
pub fn private_temp(prefix: &str) -> Option<(std::path::PathBuf, std::fs::File)> {
    use std::io::ErrorKind;
    for _ in 0..16 {
        let path = std::env::temp_dir().join(format!("{prefix}-{:016x}", random_u64()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => return Some((path, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// A random number from the OS-seeded hasher, so temp names cannot be guessed.
fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(std::process::id() as u64);
    hasher.finish()
}

/// Runs a shell line and returns stdout and stderr together.
///
/// The child is polled rather than waited on, so `cancel` can stop it. Output
/// goes to temp files: a pipe would fill up and block a chatty child while we
/// are still waiting for it to finish.
pub fn shell(script: &str) -> Result<String, String> {
    let out = private_temp("taskbar-shell");
    let err = private_temp("taskbar-shell");
    let out_path = out.as_ref().map(|(path, _)| path.clone());
    let err_path = err.as_ref().map(|(path, _)| path.clone());

    let mut command = Command::new("/bin/sh");
    command
        .args(["-lc", script])
        .stdin(std::process::Stdio::null());
    match out.as_ref().and_then(|(_, file)| file.try_clone().ok()) {
        Some(stdout) => command.stdout(stdout),
        None => command.stdout(std::process::Stdio::null()),
    };
    match err.as_ref().and_then(|(_, file)| file.try_clone().ok()) {
        Some(stderr) => command.stderr(stderr),
        None => command.stderr(std::process::Stdio::null()),
    };
    drop(out);
    drop(err);

    let mut child = command
        .spawn()
        .map_err(|error| format!("couldn't run it: {error}"))?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            // Sleep a little so a long command does not spin the core.
            Ok(None) if !crate::cancel::requested() => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err("stopped".to_string());
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("couldn't wait for it: {error}"));
            }
        }
    };

    let mut text = out_path
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
        .trim_end()
        .to_string();
    let errors = err_path
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
        .trim_end()
        .to_string();
    for path in [out_path, err_path].into_iter().flatten() {
        let _ = std::fs::remove_file(path);
    }

    let status = status?;
    if !errors.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&errors);
    }
    if text.is_empty() {
        text = if status.success() {
            "done".to_string()
        } else {
            format!("exited with {status}")
        };
    }
    Ok(text)
}

/// True when `path` is a regular file this user is allowed to run.
pub fn executable(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// True when the program is on `PATH` and can be run.
pub fn have(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|directory| executable(&directory.join(program)))
        })
        .unwrap_or(false)
}

/// Cuts long command output down to something a panel can show.
pub fn truncate(mut text: String, limit: usize) -> String {
    if text.chars().count() > limit {
        text = text.chars().take(limit).collect::<String>();
        text.push_str(" …");
    }
    text
}

/// Percent-encodes text for a URL query or path. Only the unreserved
/// characters stay as they are; a space becomes `+`.
pub fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Current weather for a place, via wttr.in (needs curl and a network).
pub fn weather(city: &str) -> Result<String, String> {
    let target = url_encode(city.trim());
    let url = if target.is_empty() {
        "https://wttr.in/?format=3".to_string()
    } else {
        format!("https://wttr.in/{}?format=3", target)
    };
    let program = if have("curl") {
        "curl"
    } else if have("wget") {
        "wget"
    } else {
        return Err("weather needs `curl` — install it first".to_string());
    };
    let output = if program == "curl" {
        Command::new(program)
            .args(["-sS", "--max-time", "8", &url])
            .output()
    } else {
        Command::new(program)
            .args(["-qO-", "--timeout=8", &url])
            .output()
    };
    let output = output.map_err(|error| format!("couldn't fetch weather: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() || text.contains("Unknown location") {
        return Err(format!("couldn't read the weather for `{}`", city.trim()));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_files_are_fresh_and_private() {
        let (first, _) = private_temp("taskbar-test").unwrap();
        let (second, _) = private_temp("taskbar-test").unwrap();
        assert_ne!(first, second, "two temp files shared a name");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&first).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "a temp file was readable by others");
        }
        let _ = std::fs::remove_file(first);
        let _ = std::fs::remove_file(second);
    }

    #[cfg(unix)]
    #[test]
    fn only_runnable_files_count_as_programs() {
        use std::os::unix::fs::PermissionsExt;
        let (path, _) = private_temp("taskbar-exec-test").unwrap();
        assert!(
            !executable(&path),
            "a private data file counted as runnable"
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            executable(&path),
            "an executable file did not count as runnable"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn url_encode_keeps_url_characters_in_place() {
        assert_eq!(url_encode("New York"), "New+York");
        assert_eq!(url_encode("a?b#c&d=e"), "a%3Fb%23c%26d%3De");
    }
}
