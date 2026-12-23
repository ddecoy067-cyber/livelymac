//! macOS: AppKit for opening things, `osascript` for the rest.
//!
//! Moved out of `script.rs` so the language itself has no platform code in it.
//! Every call here happens once per command; nothing is polled.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::apps;

// MARK: - Opening things

pub fn open_path(path: &str) -> bool {
    // `apps` is AppKit, so it only runs on the main thread; commands run on a
    // worker, and this hands the opening over.
    let path = path.to_string();
    crate::ui::on_main(move || apps::open_path(&path));
    true
}

pub fn open_url(url: &str) -> bool {
    Command::new("open").arg(url).status().is_ok()
}

/// Finds an app bundle by name: open apps first, then the usual folders, then
/// a prefix match. Five directory reads, only when a command asks for one.
pub fn find_app(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let wanted = if lower.ends_with(".app") {
        lower.clone()
    } else {
        format!("{lower}.app")
    };

    let running = crate::ui::on_main_wait(|| apps::running_apps(None)).unwrap_or_default();
    for app in running {
        if app.name.eq_ignore_ascii_case(name) {
            if let Some(path) = app.path {
                return Some(path);
            }
        }
    }

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut roots: Vec<PathBuf> = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    roots.push(home.join("Applications"));

    let mut best: Option<String> = None;
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if file == wanted {
                return Some(entry.path().to_string_lossy().to_string());
            }
            if best.is_none() && file.starts_with(lower.as_str()) && file.ends_with(".app") {
                best = Some(entry.path().to_string_lossy().to_string());
            }
        }
    }
    best
}

pub fn open_app(name: &str) -> Result<String, String> {
    if let Some(found) = find_app(name) {
        crate::ui::on_main(move || apps::open_application(&found));
        return Ok(format!("↗ {name}"));
    }
    Err(format!(
        "couldn't find `{name}` — try the whole path, or `open /Applications/…`"
    ))
}

// MARK: - Calendar and music

pub fn calendar(days: u64) -> Result<String, String> {
    let script = format!(
        r#"set startDate to (current date)
set endDate to startDate + ({days} * days)
set output to ""
tell application "Calendar"
  repeat with theCalendar in calendars
    set found to (every event of theCalendar whose start date is greater than or equal to startDate and start date is less than or equal to endDate)
    repeat with theEvent in found
      set output to output & "- " & (summary of theEvent) & "  ·  " & ((start date of theEvent) as string) & linefeed
    end repeat
  end repeat
end tell
return output"#
    );
    let text = osascript(&script).map_err(|error| {
        format!("{error} — Calendar may need permission: System Settings › Privacy & Security › Automation")
    })?;
    let text = text.trim();
    if text.is_empty() {
        return Ok(format!("nothing in Calendar for the next {days} day(s)"));
    }
    Ok(text.lines().take(14).collect::<Vec<_>>().join("\n"))
}

/// Spotify or Apple Music through AppleScript. `player` is the app's name.
pub fn player(player: &str, action: &str, level: Option<u32>) -> Result<String, String> {
    let running = format!(r#"if application "{player}" is running then"#);
    let script = match action {
        "play" | "resume" => format!(
            r#"{running}
  tell application "{player}" to play
else
  tell application "{player}" to activate
end if
return "playing {player}""#
        ),
        "pause" => format!(
            r#"if application "{player}" is running then
  tell application "{player}" to pause
  return "paused {player}"
end if
return "{player} is not running""#
        ),
        "next" | "skip" => format!(
            r#"{running}
  tell application "{player}" to next track
  return "next track"
end if
return "{player} is not running""#
        ),
        "prev" | "previous" | "back" => format!(
            r#"{running}
  tell application "{player}" to previous track
  return "previous track"
end if
return "{player} is not running""#
        ),
        "track" | "now" | "status" => format!(
            r#"{running}
  tell application "{player}"
    if player state is playing then
      return (name of current track) & " — " & (artist of current track)
    else
      return "paused · " & (name of current track)
    end if
  end tell
else
  tell application "{player}" to activate
end if
return "opened {player}""#
        ),
        "volume" => {
            let Some(level) = level else {
                return Err("volume needs a level — try `spotify volume 40`".to_string());
            };
            let level = level.min(100);
            format!(
                r#"if application "{player}" is running then
  tell application "{player}" to set sound volume to {level}
  return "volume {level}"
end if
return "{player} is not running""#
            )
        }
        "open" => format!(
            r#"tell application "{player}" to activate
return "opened {player}""#
        ),
        other => {
            return Err(format!(
                "`{other}` is not a {player} action — play, pause, next, prev, track or volume"
            ))
        }
    };
    let text = osascript(&script)?;
    let text = text.trim();
    if text.is_empty() {
        Ok(format!("{player}: done"))
    } else {
        Ok(text.to_string())
    }
}

// MARK: - System

pub fn screenshot(clip: bool) -> Result<String, String> {
    if clip {
        let status = Command::new("screencapture")
            .arg("-c")
            .status()
            .map_err(|error| format!("couldn't take a screenshot: {error}"))?;
        if status.success() {
            return Ok("screenshot copied to the clipboard".to_string());
        }
        return Err("screencapture failed".to_string());
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let stamp = Command::new("date")
        .args(["+%Y-%m-%d at %H.%M.%S"])
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_else(|| "now".to_string());
    let path = home
        .join("Desktop")
        .join(format!("Screen Shot {stamp}.png"));
    let status = Command::new("screencapture")
        .arg("-x")
        .arg(&path)
        .status()
        .map_err(|error| format!("couldn't take a screenshot: {error}"))?;
    if status.success() {
        Ok(format!(
            "saved · {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ))
    } else {
        Err("screencapture failed".to_string())
    }
}

pub fn lock() -> Result<String, String> {
    const CGSESSION: &str =
        "/System/Library/CoreServices/Menu Extras/User.menu/Contents/Resources/CGSession";
    if Path::new(CGSESSION).exists() {
        let _ = Command::new(CGSESSION).arg("-suspend").spawn();
        return Ok("locked".to_string());
    }
    display_sleep()
}

pub fn display_sleep() -> Result<String, String> {
    let _ = Command::new("pmset").arg("displaysleepnow").status();
    Ok("display off".to_string())
}

pub fn keep_awake(seconds: u64) -> Result<String, String> {
    Command::new("caffeinate")
        .args(["-dimsu", "-t", &seconds.to_string()])
        .spawn()
        .map_err(|error| format!("couldn't keep awake: {error}"))?;
    Ok(format!(
        "awake for {}",
        crate::script::human_duration(seconds)
    ))
}

pub fn battery() -> Result<String, String> {
    let output = Command::new("pmset")
        .args(["-g", "batt"])
        .output()
        .map_err(|error| format!("couldn't read the battery: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let source = lines.next().unwrap_or("no battery").trim().to_string();
    let charge = lines
        .next()
        .map(|line| line.trim().to_string())
        .unwrap_or_default();
    Ok(match percent(&charge) {
        Some(value) => format!("{value}% · {source}"),
        None => source,
    })
}

fn percent(line: &str) -> Option<String> {
    let index = line.find('%')?;
    let digits: String = line[..index]
        .chars()
        .rev()
        .take_while(|character| character.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    (!digits.is_empty()).then_some(digits)
}

pub fn ip() -> Result<String, String> {
    for interface in ["en0", "en1"] {
        let output = Command::new("ipconfig")
            .args(["getifaddr", interface])
            .output()
            .map_err(|error| format!("couldn't read the address: {error}"))?;
        if output.status.success() {
            let address = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !address.is_empty() {
                return Ok(format!("{address} ({interface})"));
            }
        }
    }
    Err("no Wi-Fi address — is this Mac online?".to_string())
}

pub fn volume(level: u32) -> Result<String, String> {
    let level = level.min(100);
    osascript(&format!("set volume output volume {level}"))?;
    Ok(format!("volume {level}"))
}

pub fn say(text: &str) -> Result<String, String> {
    Command::new("say")
        .arg(text)
        .spawn()
        .map_err(|error| format!("couldn't speak: {error}"))?;
    Ok(format!("🗣 {text}"))
}

pub fn shortcut(name: &str) -> Result<String, String> {
    let output = Command::new("shortcuts")
        .arg("run")
        .arg(name)
        .output()
        .map_err(|error| format!("couldn't run Shortcuts: {error}"))?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(if text.is_empty() {
            format!("ran “{name}”")
        } else {
            super::truncate(text, 2_400)
        })
    } else {
        Err(format!(
            "“{name}” failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

pub fn copy_to_clipboard(text: &str) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new("pbcopy")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|error| format!("couldn't copy: {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let _ = child.wait();
    Ok("copied to the clipboard".to_string())
}

pub fn uptime() -> Result<String, String> {
    let output = Command::new("uptime")
        .output()
        .map_err(|error| format!("couldn't read the uptime: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return Err("couldn't read the uptime".to_string());
    }
    Ok(text)
}

pub fn disk() -> Result<String, String> {
    let output = Command::new("df")
        .args(["-h", "/"])
        .output()
        .map_err(|error| format!("couldn't read disk usage: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return Err("couldn't read disk usage".to_string());
    }
    Ok(crate::sys::truncate(text, 1_200))
}

pub fn mem() -> Result<String, String> {
    let total = Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|text| text.trim().parse::<u64>().ok());
    let vm = Command::new("vm_stat")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).to_string())
        .unwrap_or_default();
    let page_size: u64 = vm
        .lines()
        .find_map(|line| {
            line.strip_prefix("Mach Virtual Memory Statistics: (page size of ")
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|value| value.trim_end_matches(')').parse().ok())
        })
        .unwrap_or(4096);
    let free_pages: u64 = vm
        .lines()
        .find(|line| line.trim_start().starts_with("Pages free:"))
        .and_then(|line| line.split(':').nth(1))
        .and_then(|value| value.trim().trim_end_matches('.').parse().ok())
        .unwrap_or(0);
    let free_bytes = free_pages * page_size;
    match total {
        Some(total) => Ok(format!(
            "{:.1} / {:.1} GiB used · {:.1} GiB free",
            (total - free_bytes) as f64 / 1024.0 / 1024.0 / 1024.0,
            total as f64 / 1024.0 / 1024.0 / 1024.0,
            free_bytes as f64 / 1024.0 / 1024.0 / 1024.0
        )),
        None => Err("couldn't read memory usage".to_string()),
    }
}

pub fn notify(title: &str, body: &str) {
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        escape(body),
        escape(title)
    );
    let _ = Command::new("osascript").arg("-e").arg(script).status();
}

// MARK: - AppleScript

fn osascript(script: &str) -> Result<String, String> {
    let output = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|error| format!("couldn't talk to macOS: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if error.is_empty() {
            "macOS said no".to_string()
        } else {
            error
        })
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(character),
        }
    }
    out
}

impl super::System for super::Platform {
    fn open_path(&self, path: &str) -> bool {
        open_path(path)
    }
    fn open_url(&self, url: &str) -> bool {
        open_url(url)
    }
    fn open_app(&self, name: &str) -> Result<String, String> {
        open_app(name)
    }
    fn calendar(&self, days: u64) -> Result<String, String> {
        calendar(days)
    }
    fn player(&self, player: &str, action: &str, level: Option<u32>) -> Result<String, String> {
        self::player(player, action, level)
    }
    fn lock(&self) -> Result<String, String> {
        lock()
    }
    fn display_sleep(&self) -> Result<String, String> {
        display_sleep()
    }
    fn keep_awake(&self, seconds: u64) -> Result<String, String> {
        keep_awake(seconds)
    }
    fn battery(&self) -> Result<String, String> {
        battery()
    }
    fn ip(&self) -> Result<String, String> {
        ip()
    }
    fn volume(&self, level: u32) -> Result<String, String> {
        volume(level)
    }
    fn say(&self, text: &str) -> Result<String, String> {
        say(text)
    }
    fn shortcut(&self, name: &str) -> Result<String, String> {
        shortcut(name)
    }
    fn screenshot(&self, clip: bool) -> Result<String, String> {
        screenshot(clip)
    }
    fn notify(&self, title: &str, body: &str) {
        notify(title, body)
    }
    fn copy_to_clipboard(&self, text: &str) -> Result<String, String> {
        copy_to_clipboard(text)
    }
    fn uptime(&self) -> Result<String, String> {
        uptime()
    }
    fn disk(&self) -> Result<String, String> {
        disk()
    }
    fn mem(&self) -> Result<String, String> {
        mem()
    }
}
