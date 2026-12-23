//! Linux: the same actions, through the usual freedesktop tools.
//!
//! Nothing here is a hard dependency: every function looks for the tool it
//! needs and says what to install when it is missing. That keeps the binary
//! free of GTK/Qt and of compile-time system packages.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// MARK: - Helpers

fn spawn(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn failed(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if output.status.success() {
        None
    } else {
        Some(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

// MARK: - Opening things

pub fn open_path(path: &str) -> bool {
    if !Path::new(path).exists() {
        return false;
    }
    spawn("xdg-open", &[path])
}

pub fn open_url(url: &str) -> bool {
    spawn("xdg-open", &[url])
}

/// A command on `PATH` or the full path of a desktop entry matching `name`.
pub fn find_app(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if let Some(path) = which(name).or_else(|| which(&lower)) {
        return Some(path);
    }
    let mut directories = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
        home().join(".local/share/applications"),
    ];
    directories.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    for directory in directories {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().to_string();
            if !file.ends_with(".desktop") {
                continue;
            }
            if let Some(display) = desktop_name(&entry.path()) {
                if display.to_ascii_lowercase() == lower {
                    return Some(entry.path().to_string_lossy().to_string());
                }
            }
        }
    }
    None
}

fn desktop_name(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("Name=") {
            return Some(name.trim().to_string());
        }
    }
    None
}

pub fn open_app(name: &str) -> Result<String, String> {
    if Path::new(name).exists() && open_path(name) {
        return Ok(format!("↗ {name}"));
    }
    if let Some(path) = find_app(name) {
        if path.to_ascii_lowercase().ends_with(".desktop") {
            // `gtk-launch` wants the desktop id (the file stem); `gio` and
            // `xdg-open` want the whole path of the entry file.
            let id = Path::new(&path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&path)
                .to_string();
            if spawn("gtk-launch", &[&id])
                || spawn("gio", &["launch", &path])
                || spawn("xdg-open", &[&path])
            {
                return Ok(format!("↗ {name}"));
            }
        } else if spawn(&path, &[]) {
            return Ok(format!("↗ {name}"));
        }
    }
    Err(format!(
        "couldn't find `{name}` — try a command on $PATH, a .desktop entry, or a path"
    ))
}

fn which(program: &str) -> Option<String> {
    if program.is_empty() || program.contains('/') {
        return None;
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|directory| directory.join(program))
            .find(|candidate| super::executable(candidate))
            .map(|candidate| candidate.to_string_lossy().to_string())
    })
}

// MARK: - Calendar and music

/// `khal` if installed, otherwise the month grid from `cal`.
pub fn calendar(days: u64) -> Result<String, String> {
    if super::have("khal") {
        let span = format!("{days}d");
        let output = Command::new("khal")
            .args(["list", "now", &span])
            .output()
            .map_err(|error| format!("couldn't read khal: {error}"))?;
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Ok(if text.is_empty() {
            format!("nothing in your calendar for the next {days} day(s)")
        } else {
            super::truncate(text, 2_000)
        });
    }
    if let Some(text) = run("cal", &["-3"]) {
        if !text.is_empty() {
            return Ok(format!(
                "{text}\n\n(install `khal` to read your calendars: apt install khal)"
            ));
        }
    }
    Err("no calendar tool found — install `khal` (apt install khal)".to_string())
}

/// Any MPRIS player through `playerctl`; Spotify is preferred when it is there.
pub fn player(player: &str, action: &str, level: Option<u32>) -> Result<String, String> {
    if !super::have("playerctl") {
        return Err(
            "music control needs `playerctl` — install it with `sudo apt install playerctl`"
                .to_string(),
        );
    }
    let players = run("playerctl", &["-l"]).unwrap_or_default();
    let spotify = players.lines().any(|line| line.contains("spotify"));
    let mut args: Vec<String> = Vec::new();
    if player == "Spotify" && spotify {
        args.push("-p".to_string());
        args.push("spotify".to_string());
    }
    let label = if args.is_empty() {
        "the default player"
    } else {
        "Spotify"
    };
    match action {
        "play" | "resume" => {
            args.push("play".to_string());
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            failed("playerctl", &args)
                .map(|error| Err(format!("playerctl: {error}")))
                .unwrap_or_else(|| Ok(format!("▶ {label}")))
        }
        "pause" => {
            args.push("pause".to_string());
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            failed("playerctl", &args)
                .map(|error| Err(format!("playerctl: {error}")))
                .unwrap_or_else(|| Ok(format!("⏸ {label}")))
        }
        "next" | "skip" => {
            args.push("next".to_string());
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            failed("playerctl", &args)
                .map(|error| Err(format!("playerctl: {error}")))
                .unwrap_or_else(|| Ok("next track".to_string()))
        }
        "prev" | "previous" | "back" => {
            args.push("previous".to_string());
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            failed("playerctl", &args)
                .map(|error| Err(format!("playerctl: {error}")))
                .unwrap_or_else(|| Ok("previous track".to_string()))
        }
        "track" | "now" | "status" => {
            args.push("metadata".to_string());
            args.push("--format".to_string());
            args.push("{{title}} — {{artist}}".to_string());
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let text = run("playerctl", &args).unwrap_or_default();
            Ok(if text.is_empty() {
                "nothing playing".to_string()
            } else {
                text
            })
        }
        "volume" => {
            let Some(level) = level else {
                return Err("volume needs a level — try `music volume 40`".to_string());
            };
            let level = level.min(100);
            args.push("volume".to_string());
            args.push(format!("{:.2}", level as f64 / 100.0));
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            failed("playerctl", &args)
                .map(|error| Err(format!("playerctl: {error}")))
                .unwrap_or_else(|| Ok(format!("volume {level}")))
        }
        "open" => Err("no player to open — start Spotify and try `spotify play`".to_string()),
        other => Err(format!(
            "`{other}` is not a music action — play, pause, next, prev, track or volume"
        )),
    }
}

// MARK: - System

/// Puts a screenshot on the clipboard. Only the Wayland pair is wired up:
/// `grim` draws the PNG to stdout and `wl-copy` reads it from stdin. Without
/// both, say what is missing instead of claiming success.
fn screenshot_to_clipboard() -> Result<String, String> {
    use std::io::Write;
    if !(super::have("grim") && super::have("wl-copy")) {
        return Err(
            "copying a screenshot needs `grim` and `wl-clipboard` (Wayland); \
             without them, `screenshot` saves a file instead"
                .to_string(),
        );
    }
    let shot = Command::new("grim")
        .args(["-t", "png", "-"])
        .output()
        .map_err(|error| format!("couldn't take a screenshot: {error}"))?;
    if !shot.status.success() || shot.stdout.is_empty() {
        return Err("grim could not take a screenshot".to_string());
    }
    let mut copy = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("couldn't copy the screenshot: {error}"))?;
    if let Some(mut stdin) = copy.stdin.take() {
        let _ = stdin.write_all(&shot.stdout);
    }
    match copy.wait() {
        Ok(status) if status.success() => Ok("screenshot copied to the clipboard".to_string()),
        _ => Err("couldn't copy the screenshot to the clipboard".to_string()),
    }
}

pub fn screenshot(clip: bool) -> Result<String, String> {
    if clip {
        return screenshot_to_clipboard();
    }
    let stamp = run("date", &["+%Y-%m-%d at %H.%M.%S"]).unwrap_or_else(|| "now".to_string());

    let pictures = home().join("Pictures");
    let directory = if pictures.is_dir() { pictures } else { home() };
    let path = directory.join(format!("Screen Shot {stamp}.png"));
    let target = path.to_string_lossy().to_string();

    let attempts: [(&str, Vec<&str>); 4] = [
        ("grim", vec![&target]),
        ("gnome-screenshot", vec!["-f", &target]),
        ("spectacle", vec!["-b", "-n", "-o", &target]),
        ("scrot", vec!["-z", &target]),
    ];
    for (tool, args) in attempts {
        if !super::have(tool) {
            continue;
        }
        let status = Command::new(tool).args(&args).status();
        if matches!(status, Ok(status) if status.success()) && path.exists() {
            return Ok(format!(
                "saved · {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
    }
    Err("no screenshot tool found — install `grim`, `gnome-screenshot` or `scrot`".to_string())
}

pub fn lock() -> Result<String, String> {
    if spawn("loginctl", &["lock-session"]) {
        return Ok("locked".to_string());
    }
    if spawn("xdg-screensaver", &["lock"]) {
        return Ok("locked".to_string());
    }
    if spawn("gnome-screensaver-command", &["-l"]) {
        return Ok("locked".to_string());
    }
    if spawn("swaylock", &[]) {
        return Ok("locked".to_string());
    }
    Err("no lock tool found — try `loginctl lock-session` by hand".to_string())
}

pub fn display_sleep() -> Result<String, String> {
    if spawn("xset", &["dpms", "force", "off"]) {
        return Ok("display off".to_string());
    }
    if spawn("swaymsg", &["output", "*", "dpms", "off"]) {
        return Ok("display off".to_string());
    }
    if spawn("hyprctl", &["dispatch", "dpms", "off"]) {
        return Ok("display off".to_string());
    }
    Err("no display control found — install `xset` (x11-xserver-utils)".to_string())
}

pub fn keep_awake(seconds: u64) -> Result<String, String> {
    let timeout = seconds.to_string();
    if spawn(
        "systemd-inhibit",
        &[
            "--what=idle:sleep",
            "--why=MacPaws is keeping the session awake",
            "--mode=block",
            "sleep",
            &timeout,
        ],
    ) {
        return Ok(format!(
            "awake for {}",
            crate::script::human_duration(seconds)
        ));
    }
    Err("keeping awake needs `systemd-inhibit` (systemd)".to_string())
}

pub fn battery() -> Result<String, String> {
    let root = PathBuf::from("/sys/class/power_supply");
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Err("no power supply on this machine".to_string());
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("BAT") {
            continue;
        }
        let capacity = std::fs::read_to_string(entry.path().join("capacity"))
            .ok()
            .map(|text| text.trim().to_string());
        let status = std::fs::read_to_string(entry.path().join("status"))
            .ok()
            .map(|text| text.trim().to_ascii_lowercase());
        if let Some(capacity) = capacity {
            return Ok(match status.as_deref() {
                Some("charging") => format!("{capacity}% · charging"),
                Some("discharging") => format!("{capacity}% · on battery"),
                Some("full") => format!("{capacity}% · full"),
                _ => format!("{capacity}%"),
            });
        }
    }
    Err("no battery on this machine".to_string())
}

pub fn ip() -> Result<String, String> {
    if let Some(text) = run("hostname", &["-I"]) {
        if let Some(first) = text.split_whitespace().next() {
            return Ok(first.to_string());
        }
    }
    if let Some(text) = run("ip", &["-4", "-o", "addr", "show", "scope", "global"]) {
        if let Some(address) = text
            .split_whitespace()
            .skip_while(|word| *word != "inet")
            .nth(1)
        {
            return Ok(address.to_string());
        }
    }
    Err("no network address — is this machine online?".to_string())
}

pub fn volume(level: u32) -> Result<String, String> {
    let level = level.min(100);
    if spawn(
        "wpctl",
        &[
            "set-volume",
            "@DEFAULT_AUDIO_SINK@",
            &format!("{:.2}", level as f64 / 100.0),
        ],
    ) {
        return Ok(format!("volume {level}"));
    }
    if spawn(
        "pactl",
        &["set-sink-volume", "@DEFAULT_SINK@", &format!("{level}%")],
    ) {
        return Ok(format!("volume {level}"));
    }
    if spawn("amixer", &["-q", "sset", "Master", &format!("{level}%")]) {
        return Ok(format!("volume {level}"));
    }
    Err("no mixer found — install `pactl` (pulseaudio-utils) or `wpctl`".to_string())
}

pub fn say(text: &str) -> Result<String, String> {
    if spawn("spd-say", &["-w", text]) || spawn("espeak", &[text]) {
        return Ok(format!("🗣 {text}"));
    }
    Err("speaking needs `spd-say` (speech-dispatcher) or `espeak`".to_string())
}

pub fn shortcut(name: &str) -> Result<String, String> {
    let _ = name;
    Err(
        "`shortcut` is macOS-only — on Linux bind a command in your desktop's shortcut settings: \
         macpaws --exec \"…\""
            .to_string(),
    )
}

pub fn notify(title: &str, body: &str) {
    if spawn("notify-send", &["-a", "MacPaws", title, body]) {
        return;
    }
    // No notification daemon: the terminal front end is the fallback.
    println!("🔔 {title} · {body}");
}

// MARK: - New helpers

pub fn copy_to_clipboard(text: &str) -> Result<String, String> {
    use std::io::Write;
    if super::have("wl-copy") {
        let mut child = Command::new("wl-copy")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|error| format!("couldn't copy: {error}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
        return Ok("copied to the clipboard".to_string());
    }
    if super::have("xclip") {
        let mut child = Command::new("xclip")
            .args(["-selection", "clipboard"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|error| format!("couldn't copy: {error}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
        return Ok("copied to the clipboard".to_string());
    }
    if super::have("xsel") {
        let mut child = Command::new("xsel")
            .args(["--clipboard", "--input"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|error| format!("couldn't copy: {error}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
        return Ok("copied to the clipboard".to_string());
    }
    Err("copying needs `wl-clipboard`, `xclip` or `xsel`".to_string())
}

pub fn uptime() -> Result<String, String> {
    if let Ok(text) = std::fs::read_to_string("/proc/uptime") {
        let secs: f64 = text
            .split_whitespace()
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.0);
        let total = secs as u64;
        let days = total / 86_400;
        let hours = (total % 86_400) / 3_600;
        let mins = (total % 3_600) / 60;
        let mut parts: Vec<String> = Vec::new();
        if days > 0 {
            parts.push(format!("{days}d"));
        }
        if hours > 0 {
            parts.push(format!("{hours}h"));
        }
        parts.push(format!("{mins}m"));
        let mut out = format!("up {}", parts.join(" "));
        if let Ok(load) = std::fs::read_to_string("/proc/loadavg") {
            let fields: Vec<&str> = load.split_whitespace().collect();
            if fields.len() >= 3 {
                out.push_str(&format!(
                    " · load {} {} {}",
                    fields[0], fields[1], fields[2]
                ));
            }
        }
        return Ok(out);
    }
    if let Some(text) = run("uptime", &[]) {
        if !text.is_empty() {
            return Ok(text);
        }
    }
    Err("couldn't read the uptime".to_string())
}

pub fn disk() -> Result<String, String> {
    let text = run("df", &["-h", "/"]);
    match text {
        Some(text) if !text.is_empty() => Ok(super::truncate(text, 1_200)),
        _ => Err("couldn't read disk usage — `df` is missing".to_string()),
    }
}

pub fn mem() -> Result<String, String> {
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        let mut total_kb: Option<u64> = None;
        let mut avail_kb: Option<u64> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                total_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                avail_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
            }
        }
        if let (Some(total), Some(avail)) = (total_kb, avail_kb) {
            let used = total.saturating_sub(avail);
            return Ok(format!(
                "{:.1} / {:.1} GiB used · {:.1} GiB free",
                used as f64 / 1024.0 / 1024.0,
                total as f64 / 1024.0 / 1024.0,
                avail as f64 / 1024.0 / 1024.0
            ));
        }
    }
    Err("couldn't read memory usage".to_string())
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
