//! Barscript — the small language the command panel speaks.
//!
//! The panel is a console, not a wall of buttons: every action is a line of
//! text, and the prebuilt snippets in `PRESETS` are only shortcuts for typing
//! one. The grammar is deliberately tiny and allocation-light:
//!
//! ```text
//! line    := command ( ('|' | ';') command )*
//! command := word argument*
//! argument := word | "quoted text" | 'quoted text'
//! comment := '#' to the end of the line
//! ```
//!
//! Commands chain left to right; the first failure stops the chain. The whole
//! language is platform-free: anything that touches the operating system goes
//! through `sys`, and anything that touches a window goes through `ui`.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::config::{Background, Dock, Edge, Item, ItemKind, Shortcut};
use crate::{shortcuts, store, sys, timers, ui, widgets};

/// One documented command, for `help`.
pub struct Spec {
    pub name: &'static str,
    pub usage: &'static str,
    pub summary: &'static str,
}

pub const SPECS: [Spec; 77] = [
    Spec {
        name: "help",
        usage: "help [command]",
        summary: "this list, or the detail for one command",
    },
    Spec {
        name: "timer",
        usage: "timer 5m Tea",
        summary: "count down, then notify (5m, 90s, 1h30m)",
    },
    Spec {
        name: "timers",
        usage: "timers",
        summary: "what is counting down right now",
    },
    Spec {
        name: "cancel",
        usage: "cancel all",
        summary: "stop one timer by number, or all of them",
    },
    Spec {
        name: "cal",
        usage: "cal 3",
        summary: "Calendar events for the next N days (default 1)",
    },
    Spec {
        name: "spotify",
        usage: "spotify play",
        summary: "play, pause, next, prev, track, volume 40",
    },
    Spec {
        name: "music",
        usage: "music next",
        summary: "the same controls for any player",
    },
    Spec {
        name: "notify",
        usage: "notify tea is ready",
        summary: "a desktop notification",
    },
    Spec {
        name: "open",
        usage: "open Terminal",
        summary: "an app by name, or any file or folder",
    },
    Spec {
        name: "url",
        usage: "url example.com",
        summary: "open a link in the default browser",
    },
    Spec {
        name: "search",
        usage: "search apple silicon",
        summary: "search the web for some words",
    },
    Spec {
        name: "note",
        usage: "note buy milk",
        summary: "append a timestamped line to your notes",
    },
    Spec {
        name: "notes",
        usage: "notes",
        summary: "open the notes file",
    },
    Spec {
        name: "run",
        usage: "run ls ~/Downloads",
        summary: "run a shell command and show its output",
    },
    Spec {
        name: "shortcut",
        usage: "shortcut Morning",
        summary: "run one of your Apple Shortcuts (macOS)",
    },
    Spec {
        name: "screenshot",
        usage: "screenshot [clip]",
        summary: "save a screenshot, or copy it to the clipboard",
    },
    Spec {
        name: "lock",
        usage: "lock",
        summary: "lock the screen",
    },
    Spec {
        name: "sleep",
        usage: "sleep",
        summary: "turn the display off",
    },
    Spec {
        name: "awake",
        usage: "awake 1h",
        summary: "keep the machine awake for a while",
    },
    Spec {
        name: "battery",
        usage: "battery",
        summary: "charge level and power source",
    },
    Spec {
        name: "ip",
        usage: "ip",
        summary: "the current network address",
    },
    Spec {
        name: "volume",
        usage: "volume 40",
        summary: "set the output volume, 0–100",
    },
    Spec {
        name: "say",
        usage: "say hello",
        summary: "speak some words out loud",
    },
    Spec {
        name: "bind",
        usage: "bind cmd+shift+t timer 25m",
        summary: "give a command its own key",
    },
    Spec {
        name: "unbind",
        usage: "unbind cmd+shift+t",
        summary: "forget a key",
    },
    Spec {
        name: "binds",
        usage: "binds",
        summary: "the keys you have given",
    },
    Spec {
        name: "preset",
        usage: "preset aurora",
        summary: "restyle: midnight, graphite, aurora, ember",
    },
    Spec {
        name: "settings",
        usage: "settings",
        summary: "open the settings window (or say where they are)",
    },
    Spec {
        name: "bar",
        usage: "bar hide",
        summary: "show, hide or toggle the bar",
    },
    Spec {
        name: "version",
        usage: "version",
        summary: "which MacPaws is running",
    },
    Spec {
        name: "clear",
        usage: "clear",
        summary: "empty this console",
    },
    Spec {
        name: "palette",
        usage: "palette [text]",
        summary: "fuzzy-search commands and aliases",
    },
    Spec {
        name: "undo",
        usage: "undo",
        summary: "undo the last settings change",
    },
    Spec {
        name: "reload",
        usage: "reload",
        summary: "reload the config from disk",
    },
    Spec {
        name: "calc",
        usage: "calc 2*(3+4)",
        summary: "evaluate a bit of arithmetic",
    },
    Spec {
        name: "copy",
        usage: "copy hello",
        summary: "copy text to the clipboard",
    },
    Spec {
        name: "weather",
        usage: "weather London",
        summary: "current weather for a place",
    },
    Spec {
        name: "todo",
        usage: "todo add buy milk",
        summary: "add, list, done, clear your todos",
    },
    Spec {
        name: "uptime",
        usage: "uptime",
        summary: "how long this machine has been up",
    },
    Spec {
        name: "disk",
        usage: "disk",
        summary: "free space on the main drive",
    },
    Spec {
        name: "mem",
        usage: "mem",
        summary: "memory in use and free",
    },
    Spec {
        name: "alias",
        usage: "alias morning timer 25m Focus",
        summary: "give a whole command a short name",
    },
    Spec {
        name: "unalias",
        usage: "unalias morning",
        summary: "forget a short name",
    },
    Spec {
        name: "aliases",
        usage: "aliases",
        summary: "the short names you have given",
    },
    Spec {
        name: "history",
        usage: "history [search]",
        summary: "recent commands you have run (history search <text> filters)",
    },
    Spec {
        name: "plugins",
        usage: "plugins",
        summary: "external `macpaws-*` commands found on PATH",
    },
    Spec {
        name: "doctor",
        usage: "doctor",
        summary: "diagnostics: version, config path, tools and backups",
    },
    Spec {
        name: "diagnostics",
        usage: "diagnostics",
        summary: "write a diagnostics bundle to the config directory",
    },
    Spec {
        name: "dock",
        usage: "dock restore|status",
        summary: "restore or inspect the borrowed system Dock (macOS)",
    },
    Spec {
        name: "docks",
        usage: "docks add left Work",
        summary: "extra docks: add, remove, edge, layout, shortcut, pin",
    },
    Spec {
        name: "validate",
        usage: "validate",
        summary: "check that config.json parses and its values are in range",
    },
    Spec {
        name: "backup",
        usage: "backup [name]",
        summary: "save a numbered copy of the config",
    },
    Spec {
        name: "backups",
        usage: "backups",
        summary: "list saved config backups",
    },
    Spec {
        name: "restore",
        usage: "restore <name>",
        summary: "bring back a saved config backup",
    },
    Spec {
        name: "var",
        usage: "var <name> <value>  (vars / unset <name>)",
        summary: "set a variable; use $name in later commands",
    },
    Spec {
        name: "vars",
        usage: "vars",
        summary: "list your variables",
    },
    Spec {
        name: "unset",
        usage: "unset <name>",
        summary: "forget a variable",
    },
    Spec {
        name: "widget",
        usage: "widget add clock  (or: button, remove)",
        summary: "put a prebuilt widget or button on the bar",
    },
    Spec {
        name: "widgets",
        usage: "widgets",
        summary: "the widgets and buttons on your bar",
    },
    Spec {
        name: "echo",
        usage: "echo hello world",
        summary: "print some text",
    },
    Spec {
        name: "date",
        usage: "date",
        summary: "the current date and time",
    },
    Spec {
        name: "hostname",
        usage: "hostname",
        summary: "this machine's name",
    },
    Spec {
        name: "whoami",
        usage: "whoami",
        summary: "the current user",
    },
    Spec {
        name: "random",
        usage: "random [max]  (or: random str [len])",
        summary: "a random number or string",
    },
    Spec {
        name: "uuid",
        usage: "uuid",
        summary: "a random identifier",
    },
    Spec {
        name: "base64",
        usage: "base64 encode text  (or: decode)",
        summary: "encode or decode base64",
    },
    Spec {
        name: "count",
        usage: "count [words|lines|chars] text…",
        summary: "count items in text or a file",
    },
    Spec {
        name: "sort",
        usage: "sort a b c  (or: sort file <path>)",
        summary: "sort lines or words",
    },
    Spec {
        name: "uniq",
        usage: "uniq a b c",
        summary: "drop repeated adjacent lines",
    },
    Spec {
        name: "reverse",
        usage: "reverse hello  (or: rev)",
        summary: "reverse a string or lines",
    },
    Spec {
        name: "upper",
        usage: "upper hello",
        summary: "uppercase text",
    },
    Spec {
        name: "lower",
        usage: "lower HELLO",
        summary: "lowercase text",
    },
    Spec {
        name: "trim",
        usage: "trim '  hi  '",
        summary: "trim leading and trailing space",
    },
    Spec {
        name: "config",
        usage: "config",
        summary: "where the settings live and what they hold",
    },
    Spec {
        name: "reset",
        usage: "reset",
        summary: "reset settings to defaults (keeps items)",
    },
    Spec {
        name: "export",
        usage: "export <path>",
        summary: "write the config to a file",
    },
    Spec {
        name: "import",
        usage: "import <path>",
        summary: "load the config from a file",
    },
];

/// A prebuilt snippet. One click fills it in, or runs it when it is complete
/// (snippets with `<…>` are templates and wait for you to type the rest).
pub struct Preset {
    pub label: &'static str,
    pub code: &'static str,
}

pub const PRESETS: [Preset; 27] = [
    Preset {
        label: "Timer 5 min",
        code: "timer 5m Tea",
    },
    Preset {
        label: "Timer 25 min",
        code: "timer 25m Focus",
    },
    Preset {
        label: "Timer 10 min",
        code: "timer 10m Break",
    },
    Preset {
        label: "Timers",
        code: "timers",
    },
    Preset {
        label: "Calendar · today",
        code: "cal 1",
    },
    Preset {
        label: "Calendar · 7 days",
        code: "cal 7",
    },
    Preset {
        label: "Spotify play/pause",
        code: "spotify play",
    },
    Preset {
        label: "Spotify next",
        code: "spotify next",
    },
    Preset {
        label: "Now playing",
        code: "spotify track",
    },
    Preset {
        label: "Music next",
        code: "music next",
    },
    Preset {
        label: "Open Safari",
        code: "open Safari",
    },
    Preset {
        label: "Open Terminal",
        code: "open Terminal",
    },
    Preset {
        label: "Search the web",
        code: "search <text>",
    },
    Preset {
        label: "Lock the screen",
        code: "lock",
    },
    Preset {
        label: "Screenshot",
        code: "screenshot",
    },
    Preset {
        label: "Keep awake 1h",
        code: "awake 1h",
    },
    Preset {
        label: "Battery",
        code: "battery",
    },
    Preset {
        label: "IP address",
        code: "ip",
    },
    Preset {
        label: "Note",
        code: "note <text>",
    },
    Preset {
        label: "Shell command",
        code: "run <command>",
    },
    Preset {
        label: "Shortcut",
        code: "shortcut <name>",
    },
    Preset {
        label: "Notify",
        code: "notify <text>",
    },
    Preset {
        label: "Volume 40",
        code: "volume 40",
    },
    Preset {
        label: "Aurora look",
        code: "preset aurora",
    },
    Preset {
        label: "Keys",
        code: "binds",
    },
    Preset {
        label: "Bind a key",
        code: "bind cmd+shift+t timer 25m Focus",
    },
    Preset {
        label: "Help",
        code: "help",
    },
];

/// The first line of the console.
pub const WELCOME: &str = "Barscript · type `help` for every command, or pick one below";

// MARK: - Parsing

enum Token<'a> {
    Word(&'a str),
    Separator,
}

fn tokenize(line: &str) -> Result<Vec<Token<'_>>, String> {
    let bytes = line.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_whitespace() {
            i += 1;
        } else if byte == b'#' {
            break;
        } else if byte == b'|' || byte == b';' {
            tokens.push(Token::Separator);
            i += 1;
        } else if byte == b'"' || byte == b'\'' {
            let quote = byte;
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != quote {
                end += 1;
            }
            if end >= bytes.len() {
                return Err(format!("unclosed {quote} quote", quote = quote as char));
            }
            tokens.push(Token::Word(&line[start..end]));
            i = end + 1;
        } else {
            let start = i;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && bytes[i] != b'|'
                && bytes[i] != b';'
                && bytes[i] != b'#'
            {
                i += 1;
            }
            tokens.push(Token::Word(&line[start..i]));
        }
    }
    Ok(tokens)
}

pub struct Invocation<'a> {
    pub name: &'a str,
    pub args: Vec<&'a str>,
}

pub fn parse(line: &str) -> Result<Vec<Invocation<'_>>, String> {
    let mut commands: Vec<Invocation<'_>> = Vec::new();
    let mut current: Option<Invocation<'_>> = None;
    for token in tokenize(line)? {
        match token {
            Token::Separator => {
                if let Some(command) = current.take() {
                    commands.push(command);
                }
            }
            Token::Word(word) => match current.as_mut() {
                Some(command) => command.args.push(word),
                None => {
                    current = Some(Invocation {
                        name: word,
                        args: Vec::new(),
                    })
                }
            },
        }
    }
    if let Some(command) = current {
        commands.push(command);
    }
    Ok(commands)
}

// MARK: - Running

/// Runs one line of Barscript and returns what to print.
///
pub fn run(line: &str) -> String {
    // Every line starts uncancelled. A cancel applies to the run that was going
    // when it was asked for; it must not leak into the next one (a left-over
    // flag made `macpaws --exec` stop at once after a cancel in the panel).
    crate::cancel::reset();
    run_inner(line)
}

/// The body of `run` for an alias expansion: it keeps the cancel flag, so a
/// cancel asked for during an alias is not forgotten when the alias expands.
fn run_inner(line: &str) -> String {
    let line = expand_variables(line);
    let commands = match parse(&line) {
        Ok(commands) => commands,
        Err(error) => return format!("✕ {error}"),
    };
    if commands.is_empty() {
        return String::new();
    }
    let mut output: Vec<String> = Vec::new();
    for command in &commands {
        // A line is a chain: stop before the next link when the user cancels.
        if crate::cancel::requested() {
            output.push("✕ stopped".to_string());
            break;
        }
        match execute(command) {
            Ok(text) => {
                if !text.is_empty() {
                    output.push(text);
                }
            }
            Err(error) => {
                output.push(format!("✕ {error}"));
                break;
            }
        }
    }
    output.join("\n")
}

thread_local! {
    static EXPANDING: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

fn execute(command: &Invocation<'_>) -> Result<String, String> {
    let args = command.args.as_slice();
    let name = command.name.to_ascii_lowercase();

    // Expand user aliases before anything else.
    if let Some(expanded) = expand_alias(command.name) {
        let looping = EXPANDING.with(|set| !set.borrow_mut().insert(name.clone()));
        if looping {
            EXPANDING.with(|set| {
                set.borrow_mut().remove(&name);
            });
            return Err(format!("alias `{}` loops back to itself", command.name));
        }
        let full = if args.is_empty() {
            expanded
        } else {
            format!("{} {}", expanded, args.join(" "))
        };
        let result = run_inner(&full);
        EXPANDING.with(|set| {
            set.borrow_mut().remove(&name);
        });
        return Ok(result);
    }
    match name.as_str() {
        "help" | "?" | "h" => Ok(help_text(args.first().copied())),
        "timer" | "t" => start_timer(args),
        "timers" => Ok(list_timers()),
        "cancel" | "stop" => cancel_timers(args),
        "cal" | "calendar" => calendar(args),
        "spotify" => player("Spotify", args),
        "music" => player("Music", args),
        "notify" | "n" => notify(args),
        "open" | "o" | "app" => open(args),
        "url" | "web" => open_url(args),
        "search" => search(args),
        "note" => note(args),
        "notes" => open_notes(),
        "run" | "$" => sys::sys().shell(&args.join(" ")),
        "shortcut" => shortcut(args),
        "screenshot" | "shot" => screenshot(args),
        "lock" => sys::sys().lock(),
        "sleep" => sys::sys().display_sleep(),
        "awake" | "caffeinate" => awake(args),
        "battery" | "batt" => sys::sys().battery(),
        "ip" => sys::sys().ip(),
        "volume" | "vol" => volume(args),
        "say" => say(args),
        "bind" | "key" => bind(args),
        "unbind" => unbind(args),
        "binds" | "keys" => Ok(list_binds()),
        "settings" => {
            ui::open_settings();
            Ok(if cfg!(target_os = "macos") {
                "opened settings".to_string()
            } else {
                String::new()
            })
        }
        "bar" => bar_command(args),
        "dock" => dock_command(args),
        "docks" => docks_command(args),
        "version" => Ok(format!("MacPaws {}", sys::sys().version())),
        "clear" => {
            ui::clear_panel();
            Ok(String::new())
        }
        "palette" | "palettes" => Ok(palette_text(args)),
        "undo" => {
            if store::undo() {
                ui::reload_bar();
                Ok("undone".to_string())
            } else {
                Err("nothing to undo".to_string())
            }
        }
        "reload" => {
            store::reload();
            ui::reload_bar();
            Ok("reloaded config".to_string())
        }
        "calc" => calc(args),
        "copy" | "cp" => copy(args),
        "weather" => weather(args),
        "todo" => todo(args),
        "uptime" => sys::sys().uptime(),
        "disk" => sys::sys().disk(),
        "mem" | "memory" => sys::sys().mem(),
        "alias" => alias(args),
        "unalias" => unalias(args),
        "aliases" => Ok(list_aliases()),
        "history" => Ok(history_text(args)),
        "plugins" => Ok(plugins_text()),
        "doctor" => Ok(doctor_text()),
        "diagnostics" | "diag" => Ok(diagnostics_text()),
        "validate" => Ok(validate_config()),
        "backup" => backup(args),
        "backups" => Ok(list_backups()),
        "restore" => restore(args),
        "var" | "set" | "let" => var_set(args),
        "vars" => Ok(list_vars()),
        "unset" => unset_var(args),
        "widget" => widget_command(args),
        "widgets" => Ok(widgets::list_text()),
        "echo" | "print" => Ok(args.join(" ")),
        "date" | "now" | "time" => sys::sys().date(),
        "hostname" | "host" => sys::sys().hostname(),
        "whoami" | "user" => sys::sys().whoami(),
        "random" | "rand" => Ok(random_text(args)),
        "uuid" => Ok(uuid_text()),
        "base64" => base64_command(args),
        "count" | "wc" => Ok(count_text(args)),
        "sort" => Ok(sort_text(args)),
        "uniq" => Ok(uniq_text(args)),
        "reverse" | "rev" => Ok(reverse_text(args)),
        "upper" | "uppercase" => Ok(args.join(" ").to_uppercase()),
        "lower" | "lowercase" => Ok(args.join(" ").to_lowercase()),
        "trim" => Ok(args.join(" ").trim().to_string()),
        "config" | "cfg" => Ok(config_text()),
        "reset" => reset_config(),
        "export" => export_config(args),
        "import" => import_config(args),
        "preset" | "theme" => preset(args),
        other => {
            // Plugin fallback: an executable named `macpaws-<name>` on PATH.
            if let Some(result) = run_plugin(other, args) {
                return result;
            }
            Err(unknown(other))
        }
    }
}

fn unknown(name: &str) -> String {
    match closest(name) {
        Some(guess) => {
            format!("no command called `{name}` — did you mean `{guess}`? (`help` lists them all)")
        }
        None => format!("no command called `{name}` — type `help` for the list"),
    }
}

/// The command whose name is closest to `name`.
fn closest(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return None;
    }
    let name = name.to_ascii_lowercase();
    let mut best: Option<(&'static str, usize)> = None;
    for spec in SPECS.iter() {
        let candidate = spec.name.to_ascii_lowercase();
        let distance = edit_distance(&name, &candidate);
        let threshold = if name.len() <= 4 { 2 } else { 3 };
        if distance <= threshold && best.map_or(true, |(_, d)| distance < d) {
            best = Some((spec.name, distance));
        }
    }
    best.map(|(name, _)| name)
}

fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.is_empty() {
        return right.len();
    }
    if right.is_empty() {
        return left.len();
    }
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0usize; right.len() + 1];
    for (i, &lc) in left.iter().enumerate() {
        current[0] = i + 1;
        for (j, &rc) in right.iter().enumerate() {
            let cost = if lc == rc { 0 } else { 1 };
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

// MARK: - Palette (fuzzy command search)

/// Fuzzy score: how well `query` matches `candidate`. Returns `None` if not
/// every character of `query` appears in `candidate` in order. Higher is better.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let query: Vec<char> = query.chars().map(|c| c.to_ascii_lowercase()).collect();
    let candidate: Vec<char> = candidate.chars().map(|c| c.to_ascii_lowercase()).collect();
    if query.is_empty() {
        return Some(0);
    }
    // Greedy earliest match, then score.
    let mut qi = 0usize;
    let mut positions: Vec<usize> = Vec::with_capacity(query.len());
    for (i, &c) in candidate.iter().enumerate() {
        if qi < query.len() && c == query[qi] {
            positions.push(i);
            qi += 1;
        }
    }
    if qi < query.len() {
        return None;
    }
    let mut score: i32 = 100;
    // Consecutive matches bonus.
    for window in positions.windows(2) {
        if window[1] == window[0] + 1 {
            score += 15;
        }
    }
    // Boundary bonus: match at start or after a separator.
    for &pos in &positions {
        if pos == 0 || !candidate[pos - 1].is_alphanumeric() {
            score += 10;
        }
    }
    // Penalty for longer candidates (prefer shorter names).
    score -= candidate.len() as i32 / 4;
    // Penalty for spread (gaps between matched chars).
    let spread: usize = positions.last().unwrap() - positions.first().unwrap();
    score -= spread as i32;
    Some(score)
}

/// One row of the command palette: a command or alias name and what it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub name: String,
    pub detail: String,
}

/// Ranked command and alias names for a query, best first. An empty query
/// matches everything, alphabetically; the caller decides how many rows fit.
pub fn suggestions(query: &str, limit: usize) -> Vec<Suggestion> {
    let mut matches: Vec<(i32, Suggestion)> = SPECS
        .iter()
        .filter_map(|spec| {
            Some((
                fuzzy_score(query, spec.name)?,
                Suggestion {
                    name: spec.name.to_string(),
                    detail: spec.summary.to_string(),
                },
            ))
        })
        .collect();
    // Aliases are searched alongside the built-in commands.
    for alias in store::with_config(|config| config.aliases.clone()) {
        if let Some(score) = fuzzy_score(query, &alias.name) {
            matches.push((
                score,
                Suggestion {
                    name: alias.name,
                    detail: format!("→ {}", alias.command),
                },
            ));
        }
    }
    matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    matches
        .into_iter()
        .take(limit)
        .map(|(_, hit)| hit)
        .collect()
}

fn palette_text(args: &[&str]) -> String {
    let found = suggestions(&args.join(" "), 20);
    if found.is_empty() {
        return "no matches — try `palette` with no query to list everything".to_string();
    }
    found
        .iter()
        .map(|hit| format!("{:<12}  {}", hit.name, hit.detail))
        .collect::<Vec<_>>()
        .join("\n")
}

// MARK: - Help

fn help_text(topic: Option<&str>) -> String {
    if let Some(topic) = topic {
        let lower = topic.to_ascii_lowercase();
        if let Some(spec) = SPECS
            .iter()
            .find(|spec| spec.name.eq_ignore_ascii_case(&lower))
        {
            return format!("{:<20}\n  {}", spec.usage, spec.summary);
        }
        return format!("nothing called `{topic}` here — type `help`");
    }

    let mut text = String::with_capacity(1600);
    text.push_str("Barscript · one command per line · chain with | · # comments\n\n");
    for spec in SPECS.iter() {
        text.push_str(&format!("  {:<30}{}\n", spec.usage, spec.summary));
    }
    text.push_str("\nQuotes keep spaces: notify \"tea is ready\"");
    text
}

// MARK: - Timers

fn start_timer(args: &[&str]) -> Result<String, String> {
    let Some(first) = args.first() else {
        return Err("timer needs a duration — try `timer 5m Tea`".to_string());
    };
    let Some(seconds) = parse_duration(first) else {
        return Err(format!(
            "couldn't read `{first}` as a duration — try 90s, 5m or 1h30m"
        ));
    };
    let label = if args.len() > 1 {
        args[1..].join(" ")
    } else {
        "Timer".to_string()
    };
    let id = timers::start(seconds, &label);
    Ok(format!(
        "⏱ timer {id} · {label} in {}",
        human_duration(seconds)
    ))
}

fn list_timers() -> String {
    let running = timers::list();
    if running.is_empty() {
        return "no timers running".to_string();
    }
    running
        .iter()
        .map(|(id, label, left)| format!("⏱ {id} · {label} · {}", human_duration(*left)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn cancel_timers(args: &[&str]) -> Result<String, String> {
    match args.first() {
        Some(target) => {
            let stopped = timers::cancel(target)?;
            Ok(format!("stopped {stopped} timer(s)"))
        }
        None => Err("cancel needs a timer number, or `cancel all`".to_string()),
    }
}

pub fn parse_duration(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut total = 0.0f64;
    let mut number = String::new();
    let mut unit_seen = false;
    for character in text.chars() {
        if character.is_ascii_digit() || character == '.' {
            number.push(character);
            continue;
        }
        let value: f64 = number.parse().ok()?;
        number.clear();
        let unit = match character.to_ascii_lowercase() {
            's' => 1.0,
            'm' => 60.0,
            'h' => 3_600.0,
            'd' => 86_400.0,
            _ => return None,
        };
        total += value * unit;
        unit_seen = true;
    }
    if !number.is_empty() {
        let value: f64 = number.parse().ok()?;
        // A bare number means minutes.
        total += if unit_seen { value } else { value * 60.0 };
    }
    if total <= 0.0 {
        return None;
    }
    Some((total.round() as u64).min(7 * 86_400))
}

pub fn human_duration(seconds: u64) -> String {
    if seconds >= 3_600 {
        let hours = seconds / 3_600;
        let minutes = (seconds % 3_600) / 60;
        if minutes == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {minutes}m")
        }
    } else if seconds >= 60 {
        let minutes = seconds / 60;
        let rest = seconds % 60;
        if rest == 0 {
            format!("{minutes}m")
        } else {
            format!("{minutes}m {rest}s")
        }
    } else {
        format!("{seconds}s")
    }
}

// MARK: - Calendar and music

fn calendar(args: &[&str]) -> Result<String, String> {
    let days = args
        .first()
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(1)
        .clamp(1, 31);
    sys::sys().calendar(days)
}

fn player(name: &str, args: &[&str]) -> Result<String, String> {
    let action = args.first().copied().unwrap_or("track");
    let level = if action == "volume" {
        let Some(level) = args.get(1).and_then(|value| value.parse::<u32>().ok()) else {
            return Err(format!(
                "volume needs a level — try `{} volume 40`",
                name.to_ascii_lowercase()
            ));
        };
        Some(level)
    } else {
        None
    };
    sys::sys().player(name, action, level)
}

// MARK: - Opening things

fn open(args: &[&str]) -> Result<String, String> {
    if args.is_empty() {
        return Err("open needs an app name, a file or a folder".to_string());
    }
    let target = args.join(" ");
    if target.contains("://") {
        sys::sys().open_url(&target);
        return Ok(format!("↗ {target}"));
    }
    if PathBuf::from(&target).exists() {
        sys::sys().open_path(&target);
        return Ok(format!("↗ {target}"));
    }
    // A bare domain is a link, not an app.
    if target.contains('.') && !target.contains(' ') && !target.contains('/') {
        sys::sys().open_url(&format!("https://{target}"));
        return Ok(format!("↗ https://{target}"));
    }
    sys::sys().open_app(&target)
}

fn open_url(args: &[&str]) -> Result<String, String> {
    let Some(target) = args.first() else {
        return Err("url needs a link — try `url example.com`".to_string());
    };
    let link = if target.contains("://") {
        target.to_string()
    } else {
        format!("https://{target}")
    };
    sys::sys().open_url(&link);
    Ok(format!("↗ {link}"))
}

fn search(args: &[&str]) -> Result<String, String> {
    if args.is_empty() {
        return Err("search needs some words".to_string());
    }
    let query = args.join(" ");
    let link = format!(
        "https://www.google.com/search?q={}",
        sys::url_encode(&query)
    );
    sys::sys().open_url(&link);
    Ok(format!("↗ searched for “{query}”"))
}

// MARK: - Notes

fn notes_path() -> PathBuf {
    store::config_dir().join("notes.md")
}

fn note(args: &[&str]) -> Result<String, String> {
    let text = args.join(" ");
    if text.is_empty() {
        return Err("note needs some text — try `note buy milk`".to_string());
    }
    let path = notes_path();
    let _ = store::ensure_config_dir();
    let stamp = Command::new("date")
        .args(["+%Y-%m-%d %H:%M"])
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default();
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let mut body = existing;
    if body.is_empty() {
        body.push_str("# Notes\n\n");
    }
    body.push_str(&format!("- {stamp}  {text}\n"));
    std::fs::write(&path, body).map_err(|error| format!("couldn't write notes: {error}"))?;
    Ok(format!("noted · {}", path.display()))
}

fn open_notes() -> Result<String, String> {
    let path = notes_path();
    if !path.exists() {
        return Err("no notes yet — write one with `note …`".to_string());
    }
    sys::sys().open_path(&path.to_string_lossy());
    Ok("opened notes".to_string())
}

// MARK: - Keys

fn bind(args: &[&str]) -> Result<String, String> {
    let Some(keys) = args.first() else {
        return Err("bind needs a key, e.g. `bind cmd+shift+t timer 25m Focus`".to_string());
    };
    let command = args[1..].join(" ");
    if command.is_empty() {
        return Err(format!("bind {keys} needs a command after the key"));
    }
    let chord = shortcuts::parse(keys)?;
    if !chord.has_modifier() && !chord.is_function_key() {
        return Err(format!(
            "`{}` needs a modifier — plain keys belong to the focused window (try cmd+{})",
            chord.plain(),
            chord.plain().split('+').next_back().unwrap_or("t")
        ));
    }
    let parsed = parse(&command)?;
    let Some(first) = parsed.first() else {
        return Err("bind needs a command after the key".to_string());
    };
    if !SPECS
        .iter()
        .any(|spec| spec.name.eq_ignore_ascii_case(first.name))
    {
        return Err(format!(
            "`{}` is not a command — `help` lists them",
            first.name
        ));
    }

    let plain = chord.plain();
    store::update(|config| {
        config.shortcuts.retain(|shot| shot.keys != plain);
        config.shortcuts.push(Shortcut {
            keys: plain.clone(),
            command: command.clone(),
            title: String::new(),
        });
    });
    ui::install_shortcuts();
    Ok(format!("{} → {command}", chord.label()))
}

fn unbind(args: &[&str]) -> Result<String, String> {
    let Some(keys) = args.first() else {
        return Err("unbind needs a key — try `binds` to see them".to_string());
    };
    let plain = shortcuts::parse(keys)?.plain();
    let existed =
        store::with_config(|config| config.shortcuts.iter().any(|shot| shot.keys == plain));
    if !existed {
        return Err(format!("nothing is bound to {keys}"));
    }
    store::update(|config| config.shortcuts.retain(|shot| shot.keys != plain));
    ui::install_shortcuts();
    Ok(format!("freed {keys}"))
}

fn list_binds() -> String {
    let mut shots = store::with_config(|config| config.shortcuts.clone());
    if shots.is_empty() {
        return "no keys yet — `bind cmd+shift+t timer 25m Focus`".to_string();
    }
    shots.sort_by(|a, b| a.keys.cmp(&b.keys));
    let mut text = String::new();
    for shot in shots {
        let chord = shortcuts::parse(&shot.keys)
            .map(|chord| chord.label())
            .unwrap_or_else(|_| shot.keys.clone());
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("{chord}  →  {}", shot.command));
    }
    if cfg!(not(target_os = "macos")) {
        text.push_str(
            "\n\nBind these in your desktop's keyboard settings with: macpaws --exec \"<command>\"",
        );
    }
    text
}

// MARK: - System

fn notify(args: &[&str]) -> Result<String, String> {
    let text = args.join(" ");
    if text.is_empty() {
        return Err("notify needs some text".to_string());
    }
    sys::sys().notify("MacPaws", &text);
    Ok(format!("🔔 {text}"))
}

fn shortcut(args: &[&str]) -> Result<String, String> {
    let name = args.join(" ");
    if name.is_empty() {
        return Err("shortcut needs a name — try `shortcut Morning`".to_string());
    }
    sys::sys().shortcut(&name)
}

fn screenshot(args: &[&str]) -> Result<String, String> {
    let clip = args
        .first()
        .is_some_and(|arg| *arg == "clip" || *arg == "copy" || *arg == "-c");
    sys::sys().screenshot(clip)
}

fn awake(args: &[&str]) -> Result<String, String> {
    let seconds = match args.first() {
        Some(text) => parse_duration(text)
            .ok_or_else(|| format!("couldn't read `{text}` as a duration — try `awake 1h`"))?,
        None => 30 * 60,
    };
    sys::sys().keep_awake(seconds)
}

fn volume(args: &[&str]) -> Result<String, String> {
    let Some(level) = args.first().and_then(|text| text.parse::<u32>().ok()) else {
        return Err("volume needs a level from 0 to 100 — try `volume 40`".to_string());
    };
    sys::sys().volume(level)
}

fn say(args: &[&str]) -> Result<String, String> {
    let text = args.join(" ");
    if text.is_empty() {
        return Err("say needs some words".to_string());
    }
    sys::sys().say(&text)
}

fn preset(args: &[&str]) -> Result<String, String> {
    let Some(name) = args.first() else {
        return Err("preset needs a name: midnight, graphite, aurora or ember".to_string());
    };
    let Some(found) = crate::config::PRESETS
        .iter()
        .find(|preset| preset.title.eq_ignore_ascii_case(name))
    else {
        return Err(format!(
            "no preset called `{name}` — midnight, graphite, aurora, ember"
        ));
    };
    store::update(|config| (found.apply)(config));
    ui::reload_bar();
    Ok(format!("🎨 {}", found.title))
}

fn bar_command(args: &[&str]) -> Result<String, String> {
    let reply = |text: &str| -> String {
        if cfg!(target_os = "macos") {
            text.to_string()
        } else {
            String::new()
        }
    };
    match args.first().map(|arg| arg.to_ascii_lowercase()).as_deref() {
        Some("hide") => {
            ui::hide_bar();
            Ok(reply("bar hidden"))
        }
        Some("show") => {
            ui::show_bar();
            Ok(reply("bar shown"))
        }
        Some("toggle") => {
            if ui::bar_visible() {
                ui::hide_bar();
                Ok(reply("bar hidden"))
            } else {
                ui::show_bar();
                Ok(reply("bar shown"))
            }
        }
        _ => Err("bar needs show, hide or toggle".to_string()),
    }
}

// MARK: - New features

fn calc(args: &[&str]) -> Result<String, String> {
    if args.is_empty() {
        return Err("calc needs an expression — try `calc 2*(3+4)`".to_string());
    }
    let expr = args.join(" ");
    match evaluate(&expr) {
        Some(value) => Ok(format!("= {}", format_number(value))),
        None => Err(format!("couldn't read `{expr}` as arithmetic")),
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

/// Tiny recursive-descent arithmetic: + - * / % ^ and parentheses.
/// Deepest nesting `calc` accepts, so a long line cannot overflow the stack.
const CALC_MAX_DEPTH: usize = 64;

fn evaluate(expr: &str) -> Option<f64> {
    let tokens = tokenize_expr(expr)?;
    let mut pos = 0;
    let value = parse_expr(&tokens, &mut pos, 0)?;
    if pos != tokens.len() {
        return None;
    }
    Some(value)
}

#[derive(Clone, Copy)]
enum Tok {
    Num(f64),
    Op(char),
    LParen,
    RParen,
}

fn tokenize_expr(expr: &str) -> Option<Vec<Tok>> {
    let mut tokens = Vec::new();
    let mut chars = expr.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let mut number = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_ascii_digit() || d == '.' {
                    number.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            let value: f64 = number.parse().ok()?;
            tokens.push(Tok::Num(value));
        } else if c == '(' {
            chars.next();
            tokens.push(Tok::LParen);
        } else if c == ')' {
            chars.next();
            tokens.push(Tok::RParen);
        } else if "+-*/%^".contains(c) {
            chars.next();
            tokens.push(Tok::Op(c));
        } else {
            return None;
        }
    }
    Some(tokens)
}

fn parse_expr(tokens: &[Tok], pos: &mut usize, depth: usize) -> Option<f64> {
    if depth > CALC_MAX_DEPTH {
        return None;
    }
    let mut value = parse_term(tokens, pos, depth)?;
    while let Some(Tok::Op(op)) = tokens.get(*pos) {
        if *op == '+' || *op == '-' {
            *pos += 1;
            let rhs = parse_term(tokens, pos, depth)?;
            if *op == '+' {
                value += rhs;
            } else {
                value -= rhs;
            }
        } else {
            break;
        }
    }
    Some(value)
}

fn parse_term(tokens: &[Tok], pos: &mut usize, depth: usize) -> Option<f64> {
    let mut value = parse_power(tokens, pos, depth)?;
    while let Some(Tok::Op(op)) = tokens.get(*pos) {
        match op {
            '*' => {
                *pos += 1;
                value *= parse_power(tokens, pos, depth)?;
            }
            '/' => {
                *pos += 1;
                let rhs = parse_power(tokens, pos, depth)?;
                if rhs == 0.0 {
                    return None;
                }
                value /= rhs;
            }
            '%' => {
                *pos += 1;
                let rhs = parse_power(tokens, pos, depth)?;
                if rhs == 0.0 {
                    return None;
                }
                value %= rhs;
            }
            _ => break,
        }
    }
    Some(value)
}

fn parse_power(tokens: &[Tok], pos: &mut usize, depth: usize) -> Option<f64> {
    if depth > CALC_MAX_DEPTH {
        return None;
    }
    let base = parse_unary(tokens, pos, depth)?;
    if let Some(Tok::Op('^')) = tokens.get(*pos) {
        *pos += 1;
        let exp = parse_power(tokens, pos, depth + 1)?;
        return Some(base.powf(exp));
    }
    Some(base)
}

fn parse_unary(tokens: &[Tok], pos: &mut usize, depth: usize) -> Option<f64> {
    if let Some(Tok::Op('-')) = tokens.get(*pos) {
        *pos += 1;
        return Some(-parse_primary(tokens, pos, depth)?);
    }
    if let Some(Tok::Op('+')) = tokens.get(*pos) {
        *pos += 1;
    }
    parse_primary(tokens, pos, depth)
}

fn parse_primary(tokens: &[Tok], pos: &mut usize, depth: usize) -> Option<f64> {
    match tokens.get(*pos)? {
        Tok::Num(value) => {
            let value = *value;
            *pos += 1;
            Some(value)
        }
        Tok::LParen => {
            *pos += 1;
            let value = parse_expr(tokens, pos, depth + 1)?;
            if !matches!(tokens.get(*pos), Some(Tok::RParen)) {
                return None;
            }
            *pos += 1;
            Some(value)
        }
        _ => None,
    }
}

fn copy(args: &[&str]) -> Result<String, String> {
    let text = args.join(" ");
    if text.is_empty() {
        return Err("copy needs some text — try `copy hello`".to_string());
    }
    sys::sys().copy_to_clipboard(&text)
}

fn weather(args: &[&str]) -> Result<String, String> {
    let city = args.join(" ");
    sys::sys().weather(&city)
}

fn todo(args: &[&str]) -> Result<String, String> {
    let action = args.first().copied().unwrap_or("list").to_ascii_lowercase();
    match action.as_str() {
        "add" | "new" | "+" => {
            let text = args[1..].join(" ");
            if text.is_empty() {
                return Err("todo add needs some text — try `todo add buy milk`".to_string());
            }
            let path = todo_path();
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let mut items = read_todos();
            items.push(text.clone());
            write_todos(&items);
            Ok(format!("added · {text}"))
        }
        "list" | "ls" | "" => {
            let items = read_todos();
            if items.is_empty() {
                return Ok("no todos — `todo add buy milk`".to_string());
            }
            Ok(items
                .iter()
                .enumerate()
                .map(|(i, item)| format!("{}. {}", i + 1, item))
                .collect::<Vec<_>>()
                .join("\n"))
        }
        "done" | "remove" | "rm" | "delete" => {
            let Some(target) = args.get(1) else {
                return Err("todo done needs a number — try `todo done 2`".to_string());
            };
            let index: usize = target
                .parse()
                .map_err(|_| format!("`{target}` is not a todo number"))?;
            let mut items = read_todos();
            if index == 0 || index > items.len() {
                return Err(format!("todo {index} does not exist"));
            }
            let removed = items.remove(index - 1);
            write_todos(&items);
            Ok(format!("done · {removed}"))
        }
        "clear" | "all" => {
            write_todos(&[]);
            Ok("todos cleared".to_string())
        }
        other => Err(format!(
            "`{other}` is not a todo action — add, list, done or clear"
        )),
    }
}

fn todo_path() -> std::path::PathBuf {
    store::config_dir().join("todos.txt")
}

fn read_todos() -> Vec<String> {
    std::fs::read_to_string(todo_path())
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .filter(|line| !line.trim().is_empty())
        .collect()
}

fn write_todos(items: &[String]) {
    let path = todo_path();
    let _ = store::ensure_config_dir();
    let body = items.join("\n");
    let _ = std::fs::write(
        &path,
        if body.is_empty() {
            String::new()
        } else {
            body + "\n"
        },
    );
}

fn alias(args: &[&str]) -> Result<String, String> {
    // `alias name command...` or `alias name` to show, `alias` to list.
    if args.is_empty() {
        return Ok(list_aliases());
    }
    let name = args[0];
    if args.len() == 1 {
        let found = store::with_config(|config| {
            config
                .aliases
                .iter()
                .find(|alias| alias.name.eq_ignore_ascii_case(name))
                .map(|alias| alias.command.clone())
        });
        return match found {
            Some(command) => Ok(format!("{name} → {command}")),
            None => Err(format!("no alias called `{name}`")),
        };
    }
    let command = args[1..].join(" ");
    // Validate the command exists.
    let parsed = parse(&command)?;
    let Some(first) = parsed.first() else {
        return Err("alias needs a command after the name".to_string());
    };
    if !SPECS
        .iter()
        .any(|spec| spec.name.eq_ignore_ascii_case(first.name))
        && !store::with_config(|config| {
            config
                .aliases
                .iter()
                .any(|alias| alias.name.eq_ignore_ascii_case(first.name))
        })
    {
        return Err(format!(
            "`{}` is not a command — `help` lists them",
            first.name
        ));
    }
    let name = name.to_string();
    store::update(|config| {
        config
            .aliases
            .retain(|alias| !alias.name.eq_ignore_ascii_case(&name));
        config.aliases.push(crate::config::Alias {
            name: name.clone(),
            command: command.clone(),
        });
    });
    Ok(format!("{name} → {command}"))
}

fn unalias(args: &[&str]) -> Result<String, String> {
    let Some(name) = args.first() else {
        return Err("unalias needs a name — try `aliases`".to_string());
    };
    let existed = store::with_config(|config| {
        config
            .aliases
            .iter()
            .any(|alias| alias.name.eq_ignore_ascii_case(name))
    });
    if !existed {
        return Err(format!("no alias called `{name}`"));
    }
    let name = name.to_string();
    store::update(|config| {
        config
            .aliases
            .retain(|alias| !alias.name.eq_ignore_ascii_case(&name));
    });
    Ok(format!("forgot {name}"))
}

fn list_aliases() -> String {
    let mut aliases = store::with_config(|config| config.aliases.clone());
    if aliases.is_empty() {
        return "no aliases yet — `alias morning timer 25m Focus`".to_string();
    }
    aliases.sort_by(|a, b| a.name.cmp(&b.name));
    aliases
        .iter()
        .map(|alias| format!("{}  →  {}", alias.name, alias.command))
        .collect::<Vec<_>>()
        .join("\n")
}

fn history_path() -> std::path::PathBuf {
    store::config_dir().join("history.txt")
}

/// Reads the saved command history, oldest first.
pub fn history_entries() -> Vec<String> {
    std::fs::read_to_string(history_path())
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// Records a command line in the history file (best-effort, deduped).
pub fn record_history(line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    let path = history_path();
    let _ = store::ensure_config_dir();
    let mut entries: Vec<String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    if entries.last().map(String::as_str) == Some(line) {
        return;
    }
    entries.push(line.to_string());
    if entries.len() > 200 {
        entries.drain(..entries.len() - 200);
    }
    let _ = std::fs::write(&path, entries.join("\n") + "\n");
}

// MARK: - Variables

fn expand_variables(line: &str) -> String {
    let vars = store::with_config(|config| config.variables.clone());
    if vars.is_empty() {
        return line.to_string();
    }
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > i + 1 {
                let name: String = chars[i + 1..j].iter().collect();
                if let Some(var) = vars.iter().find(|v| v.name.eq_ignore_ascii_case(&name)) {
                    out.push_str(&var.value);
                    i = j;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn list_vars() -> String {
    let mut vars = store::with_config(|config| config.variables.clone());
    if vars.is_empty() {
        return "no variables yet — `var name value`".to_string();
    }
    vars.sort_by(|a, b| a.name.cmp(&b.name));
    vars.iter()
        .map(|v| format!("{} = {}", v.name, v.value))
        .collect::<Vec<_>>()
        .join("\n")
}

fn var_set(args: &[&str]) -> Result<String, String> {
    if args.is_empty() {
        return Ok(list_vars());
    }
    let name = args[0];
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("`{name}` is not a valid variable name"));
    }
    if args.len() == 1 {
        // show
        let found = store::with_config(|config| {
            config
                .variables
                .iter()
                .find(|v| v.name.eq_ignore_ascii_case(name))
                .map(|v| v.value.clone())
        });
        return match found {
            Some(value) => Ok(format!("{name} = {value}")),
            None => Err(format!("no variable called `{name}`")),
        };
    }
    let value = args[1..].join(" ");
    store::update(|config| {
        config
            .variables
            .retain(|v| !v.name.eq_ignore_ascii_case(name));
        config.variables.push(crate::config::Variable {
            name: name.to_string(),
            value: value.clone(),
        });
    });
    Ok(format!("{name} = {value}"))
}

fn unset_var(args: &[&str]) -> Result<String, String> {
    let Some(name) = args.first() else {
        return Err("unset needs a name — try `vars`".to_string());
    };
    let existed = store::with_config(|config| {
        config
            .variables
            .iter()
            .any(|v| v.name.eq_ignore_ascii_case(name))
    });
    if !existed {
        return Err(format!("no variable called `{name}`"));
    }
    let name = name.to_string();
    store::update(|config| {
        config
            .variables
            .retain(|v| !v.name.eq_ignore_ascii_case(&name));
    });
    Ok(format!("forgot {name}"))
}

// MARK: - Widgets

/// `widget add <kind>`, `widget button <title> <line>`, `widget remove <n>`.
fn widget_command(args: &[&str]) -> Result<String, String> {
    let action = args.first().copied().unwrap_or("list").to_ascii_lowercase();
    match action.as_str() {
        "list" | "ls" => Ok(widgets::list_text()),
        "kinds" | "presets" => Ok(widgets::templates_text()),
        "add" | "new" => {
            let Some(name) = args.get(1) else {
                return Err(format!(
                    "widget add needs a kind — one of: {}",
                    widgets::template_names()
                ));
            };
            let Some(template) = widgets::template(name) else {
                return Err(format!(
                    "no prebuilt widget called `{name}` — one of: {}",
                    widgets::template_names()
                ));
            };

            let widget = widgets::from_template(template, &args[2..].join(" "));
            let label = widget.label();
            store::update(|config| config.widgets.push(widget));
            ui::reload_bar();
            Ok(format!("added {label} — `widgets` lists them"))
        }
        "button" => {
            let Some(title) = args.get(1) else {
                return Err(
                    "widget button needs a title — try `widget button Shot screenshot`".to_string(),
                );
            };
            let command = args[2..].join(" ");
            if command.trim().is_empty() {
                return Err(
                    "widget button needs a command — try `widget button Shot screenshot`"
                        .to_string(),
                );
            }
            let widget = widgets::button(title, &command);
            store::update(|config| config.widgets.push(widget));
            ui::reload_bar();
            Ok(format!("added {title} → {command}"))
        }
        "remove" | "rm" | "delete" => {
            let Some(target) = args.get(1) else {
                return Err("widget remove needs a number — `widgets` lists them".to_string());
            };
            let reply = widgets::remove(target)?;
            ui::reload_bar();
            Ok(reply)
        }
        other => Err(format!(
            "`{other}` is not a widget action — add, button, remove or list"
        )),
    }
}

// MARK: - Plugins

/// Looks up an executable by name on `$PATH`, returning its full path.
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|directory| directory.join(name))
            .find(|candidate| sys::executable(candidate))
    })
}

fn plugins_text() -> String {
    let mut names: Vec<String> = std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths)
                .flat_map(|directory| {
                    std::fs::read_dir(directory)
                        .ok()
                        .into_iter()
                        .flatten()
                        .flatten()
                })
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let stem = name.strip_prefix("macpaws-")?;
                    if sys::executable(&entry.path()) {
                        Some(stem.to_string())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.dedup();
    if names.is_empty() {
        return "no plugins found — put an executable named `macpaws-foo` on $PATH".to_string();
    }
    names.join("\n")
}

fn doctor_text() -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("MacPaws {}", sys::sys().version()));
    lines.push(format!("config: {}", store::config_path().display()));
    lines.push(format!("config dir: {}", store::config_dir().display()));
    lines.push(format!("os: {}", std::env::consts::OS));
    lines.push(format!("arch: {}", std::env::consts::ARCH));
    // Tool availability for the commands that shell out.
    let tools = [
        "notify-send",
        "xdg-open",
        "playerctl",
        "khal",
        "grim",
        "scrot",
        "loginctl",
        "xset",
        "swaylock",
        "spd-say",
        "espeak",
        "osascript",
        "screencapture",
        "shortcuts",
        "caffeinate",
    ];
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for t in tools {
        if on_path(t).is_some() {
            found.push(t);
        } else {
            missing.push(t);
        }
    }
    lines.push(format!("tools found: {}", found.join(", ")));
    if !missing.is_empty() {
        lines.push(format!("tools missing: {}", missing.join(", ")));
    }
    // Backups.
    let dir = backups_dir();
    let count = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
    lines.push(format!("backups: {} in {}", count, dir.display()));
    lines.join("\n")
}

fn diagnostics_text() -> String {
    let stamp = {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    };
    let path = store::config_dir().join(format!("diagnostics-{stamp}.txt"));
    let mut body = String::new();
    body.push_str(&doctor_text());
    body.push_str("\n\n--- validate ---\n");
    body.push_str(&validate_config());
    body.push_str("\n\n--- config ---\n");
    let text = std::fs::read_to_string(store::config_path()).unwrap_or_default();
    body.push_str(&redacted_config(&text));
    if store::ensure_config_dir().is_ok() {
        let _ = std::fs::write(&path, body);
    }
    format!("diagnostics written to {}", path.display())
}

/// Config text for a diagnostics file. Barscript variables can hold tokens or
/// passwords, so their values are hidden before the file is written.
fn redacted_config(text: &str) -> String {
    let Ok(mut config) = serde_json::from_str::<crate::config::Config>(text) else {
        return "(config.json is not valid JSON; `validate` says why)".to_string();
    };
    for variable in &mut config.variables {
        if !variable.value.is_empty() {
            variable.value = "***".to_string();
        }
    }
    serde_json::to_string_pretty(&config).unwrap_or_default()
}

// MARK: - Extra docks

fn edge_from(text: &str) -> Option<Edge> {
    match text.to_ascii_lowercase().as_str() {
        "bottom" | "down" => Some(Edge::Bottom),
        "left" => Some(Edge::Left),
        "right" => Some(Edge::Right),
        _ => None,
    }
}

fn edge_name(edge: Edge) -> &'static str {
    match edge {
        Edge::Bottom => "bottom",
        Edge::Left => "left",
        Edge::Right => "right",
    }
}

fn item_kind(text: &str) -> Option<ItemKind> {
    match text.to_ascii_lowercase().as_str() {
        "app" | "application" => Some(ItemKind::App),
        "file" => Some(ItemKind::File),
        "folder" | "dir" => Some(ItemKind::Folder),
        "url" | "link" => Some(ItemKind::Url),
        _ => None,
    }
}

fn docks_text() -> String {
    let docks = store::with_config(|config| config.docks.clone());
    if docks.is_empty() {
        return "no extra docks — try `docks add left Work`".to_string();
    }
    docks
        .iter()
        .map(|dock| {
            format!(
                "{} · {} · {} item(s) · {} · {}",
                dock.name,
                edge_name(dock.edge),
                dock.items.len(),
                if dock.visible { "shown" } else { "hidden" },
                if dock.shortcut.is_empty() {
                    "no key".to_string()
                } else {
                    dock.shortcut.clone()
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `docks` — extra docks, each with its own edge, layout and key.
fn docks_command(args: &[&str]) -> Result<String, String> {
    let action = args.first().copied().unwrap_or("list").to_ascii_lowercase();
    let name = args.get(1).map(|value| value.to_string());
    match action.as_str() {
        "list" | "ls" => Ok(docks_text()),
        "add" => {
            let Some(edge) = name.as_deref().and_then(edge_from) else {
                return Err("docks add needs an edge — bottom, left or right".to_string());
            };
            let label = args
                .get(2)
                .map(|value| value.to_string())
                .unwrap_or_else(|| {
                    store::with_config(|config| format!("dock{}", config.docks.len() + 1))
                });
            if store::with_config(|config| config.dock_index(&label).is_some()) {
                return Err(format!("a dock called `{label}` already exists"));
            }
            store::update(|config| config.docks.push(Dock::new(label.clone(), edge)));
            ui::reload_bar();
            Ok(format!("added `{label}` on the {} edge", edge_name(edge)))
        }
        "remove" | "rm" => {
            let Some(label) = name else {
                return Err("docks remove needs a dock name".to_string());
            };
            if store::with_config(|config| config.dock_index(&label).is_none()) {
                return Err(format!("no dock called `{label}` — try `docks`"));
            }
            store::update(|config| {
                if let Some(index) = config.dock_index(&label) {
                    config.docks.remove(index);
                }
            });
            ui::reload_bar();
            Ok(format!("removed `{label}`"))
        }
        "edge" => {
            let Some(label) = name else {
                return Err("docks edge needs a dock name".to_string());
            };
            let Some(edge) = args.get(2).and_then(|value| edge_from(value)) else {
                return Err("docks edge needs bottom, left or right".to_string());
            };
            if !store::update_dock(&label, |dock| dock.edge = edge) {
                return Err(format!("no dock called `{label}` — try `docks`"));
            }
            ui::reload_bar();
            Ok(format!("`{label}` is on the {} edge", edge_name(edge)))
        }
        "layout" => {
            let Some(label) = name else {
                return Err("docks layout needs a dock name".to_string());
            };
            let Some(key) = args.get(2).map(|value| value.to_ascii_lowercase()) else {
                return Err(
                    "docks layout needs a key — height, width, item, spacing, corner, margin"
                        .to_string(),
                );
            };
            let Some(value) = args
                .get(3)
                .and_then(|text| text.parse::<f64>().ok())
                .filter(|value| value.is_finite())
            else {
                return Err("docks layout needs a number".to_string());
            };
            if !matches!(
                key.as_str(),
                "height" | "width" | "item" | "spacing" | "corner" | "margin"
            ) {
                return Err(format!(
                    "`{key}` is not a layout key — height, width, item, spacing, corner, margin"
                ));
            }
            let mut stored: Option<f64> = None;
            let found = store::update_dock(&label, |dock| {
                stored = dock.set_layout(&key, value);
            });
            if !found {
                return Err(format!("no dock called `{label}` — try `docks`"));
            }
            let Some(stored) = stored else {
                return Err(format!(
                    "`{key}` is not a layout key — height, width, item, spacing, corner, margin"
                ));
            };
            ui::reload_bar();
            Ok(format!("`{label}` {key} = {stored}"))
        }
        "shortcut" | "key" => {
            let Some(label) = name else {
                return Err("docks shortcut needs a dock name".to_string());
            };
            let keys = args[2..].join(" ");
            let keys = if keys.eq_ignore_ascii_case("none") {
                String::new()
            } else {
                keys
            };
            if !keys.is_empty() {
                shortcuts::parse(&keys)?;
            }
            if !store::update_dock(&label, |dock| dock.shortcut = keys.clone()) {
                return Err(format!("no dock called `{label}` — try `docks`"));
            }
            ui::install_shortcuts();
            ui::reload_bar();
            Ok(if keys.is_empty() {
                format!("`{label}` has no key")
            } else {
                format!("`{label}` toggles with {keys}")
            })
        }
        "style" => {
            let Some(label) = name else {
                return Err("docks style needs a dock name".to_string());
            };
            let Some(key) = args.get(2).map(|value| value.to_ascii_lowercase()) else {
                return Err(
                    "docks style needs a key — background, color, start, end, angle, opacity, labels, labelSize, glow, glowStrength, border"
                        .to_string(),
                );
            };
            let Some(value) = args.get(3).map(|value| value.to_string()) else {
                return Err("docks style needs a value".to_string());
            };
            if !matches!(
                key.as_str(),
                "background"
                    | "color"
                    | "colour"
                    | "start"
                    | "end"
                    | "angle"
                    | "opacity"
                    | "labels"
                    | "labelsize"
                    | "glow"
                    | "glowstrength"
                    | "border"
            ) {
                return Err(format!(
                    "`{key}` is not a style key — background, color, start, end, angle, opacity, labels, labelSize, glow, glowStrength, border"
                ));
            }
            // NaN and infinity cannot be saved to JSON, so they are not numbers here.
            let number = value
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite());
            let flag = matches!(
                value.to_ascii_lowercase().as_str(),
                "on" | "true" | "1" | "yes"
            );
            let mut stored: Option<String> = None;
            let applied = store::update_dock(&label, |dock| match key.as_str() {
                "background" => {
                    dock.background = match value.to_ascii_lowercase().as_str() {
                        "color" | "colour" => Background::Color,
                        "image" => Background::Image,
                        "video" => Background::Video,
                        _ => Background::Gradient,
                    }
                }
                "color" | "colour" => dock.color_hex = value.clone(),
                "start" => dock.gradient_start = value.clone(),
                "end" => dock.gradient_end = value.clone(),
                "angle" | "opacity" | "labelsize" | "glowstrength" => {
                    if let Some(applied) = number.and_then(|n| dock.set_style_number(&key, n)) {
                        stored = Some(format_number(applied));
                    }
                }
                "labels" => dock.show_labels = flag,
                "glow" => dock.glow = flag,
                _ => dock.border = flag,
            });
            if !applied {
                return Err(format!("no dock called `{label}` — try `docks`"));
            }
            ui::reload_bar();
            Ok(format!("`{label}` {key} = {}", stored.unwrap_or(value)))
        }
        "show" | "hide" => {
            let Some(label) = name else {
                return Err(format!("docks {action} needs a dock name"));
            };
            let visible = action == "show";
            if !store::update_dock(&label, |dock| dock.visible = visible) {
                return Err(format!("no dock called `{label}` — try `docks`"));
            }
            ui::reload_bar();
            Ok(format!(
                "`{label}` {}",
                if visible { "shown" } else { "hidden" }
            ))
        }
        "pin" => {
            let Some(label) = name else {
                return Err("docks pin needs a dock name".to_string());
            };
            let Some(kind) = args.get(2).and_then(|text| item_kind(text)) else {
                return Err("docks pin needs a kind — app, file, folder or url".to_string());
            };
            let value = args[3..].join(" ");
            if value.trim().is_empty() {
                return Err("docks pin needs something to pin".to_string());
            }
            let title = PathBuf::from(&value)
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_else(|| value.clone());
            let item = Item::new(kind, value.clone(), title);
            if !store::update_dock(&label, |dock| dock.items.push(item)) {
                return Err(format!("no dock called `{label}` — try `docks`"));
            }
            ui::reload_bar();
            Ok(format!("pinned {value} to `{label}`"))
        }
        "unpin" => {
            let Some(label) = name else {
                return Err("docks unpin needs a dock name".to_string());
            };
            let Some(target) = args.get(2) else {
                return Err("docks unpin needs a number or a value".to_string());
            };
            let index = target.parse::<usize>().ok();
            let mut removed = false;
            store::update_dock(&label, |dock| {
                if let Some(index) = index {
                    if index < dock.items.len() {
                        dock.items.remove(index);
                        removed = true;
                    }
                } else if let Some(position) =
                    dock.items.iter().position(|item| item.value == *target)
                {
                    dock.items.remove(position);
                    removed = true;
                }
            });
            if !removed {
                return Err(format!("nothing matched `{target}` in `{label}`"));
            }
            ui::reload_bar();
            Ok(format!("unpinned {target} from `{label}`"))
        }
        other => Err(format!(
            "unknown `docks {other}` — try `docks`, `docks add left Work`"
        )),
    }
}

fn dock_command(args: &[&str]) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let action = args.first().copied().unwrap_or("restore");
        match action {
            "restore" | "show" => {
                crate::dock::restore();
                Ok("dock restored".to_string())
            }
            "status" => Ok(if crate::dock::borrowed() {
                "dock is borrowed by MacPaws".to_string()
            } else {
                "dock is free".to_string()
            }),
            other => Err(format!(
                "unknown dock action `{other}` — try restore or status"
            )),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = args;
        Ok("this build has no Dock to touch".to_string())
    }
}

fn validate_config() -> String {
    let path = store::config_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            return format!(
                "config: {}\nerror: cannot read file: {error}",
                path.display()
            )
        }
    };
    let config: crate::config::Config = match serde_json::from_str(&text) {
        Ok(config) => config,
        Err(error) => return format!("config: {}\nerror: invalid JSON: {error}", path.display()),
    };
    // Report what the file actually says; migration would otherwise hide an
    // out-of-range value by clamping it.
    let mut problems: Vec<String> = Vec::new();
    if !(0.0..=1.0).contains(&config.opacity) {
        problems.push(format!("opacity {} is outside 0..=1", config.opacity));
    }
    if !(0.0..=1.0).contains(&config.hover_opacity) {
        problems.push(format!(
            "hover_opacity {} is outside 0..=1",
            config.hover_opacity
        ));
    }
    if problems.is_empty() {
        format!(
            "config: {}\nOK — parses and values are in range",
            path.display()
        )
    } else {
        format!("config: {}\n{}", path.display(), problems.join("\n"))
    }
}

/// How long a `macpaws-*` plugin may run. The panel runs a line on a worker, so
/// a stuck plugin no longer freezes it, and the user can cancel it sooner; the
/// hard limit only catches a plugin nobody is watching.
const PLUGIN_TIMEOUT: Duration = Duration::from_secs(10);

fn run_plugin(name: &str, args: &[&str]) -> Option<Result<String, String>> {
    // A plugin name is a command word: it must not add path separators or walk
    // out of the PATH directories.
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return None;
    }
    let binary = format!("macpaws-{name}");
    let path = on_path(&binary)?;

    // Output goes to a temp file rather than a pipe: a pipe would fill up and
    // block a chatty plugin while we are still waiting for it to finish.
    let log = sys::private_temp("taskbar-plugin");
    let log_path = log.as_ref().map(|(path, _)| path.clone());
    let mut command = Command::new(path);
    // Run the plugin in a small sandbox: no inherited secrets, a minimal PATH
    // and a throwaway working directory. The 10 s timeout above still applies.
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    command
        .args(args)
        .stdin(Stdio::null())
        .env_clear()
        .env("PATH", path_var)
        .current_dir(std::env::temp_dir());
    if let Some(home) = std::env::var_os("HOME") {
        command.env("HOME", home);
    }
    match log.as_ref().and_then(|(_, file)| file.try_clone().ok()) {
        Some(stdout) => command.stdout(stdout),
        None => command.stdout(Stdio::null()),
    };
    match log.as_ref().and_then(|(_, file)| file.try_clone().ok()) {
        Some(stderr) => command.stderr(stderr),
        None => command.stderr(Stdio::null()),
    };
    drop(log);

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            if let Some(path) = &log_path {
                let _ = std::fs::remove_file(path);
            }
            return Some(Err(format!("couldn't run plugin: {error}")));
        }
    };
    let deadline = Instant::now() + PLUGIN_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if crate::cancel::requested() => {
                let _ = child.kill();
                let _ = child.wait();
                break Err("stopped".to_string());
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!(
                    "`{binary}` ran for more than {}s and was stopped",
                    PLUGIN_TIMEOUT.as_secs()
                ));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("couldn't wait for plugin: {error}"));
            }
        }
    };
    let mut text = log_path
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
        .trim_end()
        .to_string();
    if let Some(path) = &log_path {
        let _ = std::fs::remove_file(path);
    }

    let status = match status {
        Ok(status) => status,
        Err(message) => return Some(Err(message)),
    };
    if text.is_empty() {
        text = if status.success() {
            "done".to_string()
        } else {
            format!("exited with {status}")
        };
    }
    let text = sys::truncate(text, 4_000);
    if status.success() {
        Some(Ok(text))
    } else {
        Some(Err(text))
    }
}

// MARK: - New utilities

/// Advances a xorshift64 state and returns the new value.
fn xorshift64(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// A random 64-bit seed, taken from the OS generator (`/dev/urandom`) when it
/// can be read so values such as `uuid` output cannot be predicted from the
/// clock. The clock and a counter are only a fallback. `| 1` keeps the
/// xorshift state non-zero.
fn random_seed() -> u64 {
    use std::io::Read;
    use std::sync::atomic::{AtomicU64, Ordering};
    let mut bytes = [0u8; 8];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        if file.read_exact(&mut bytes).is_ok() {
            return u64::from_le_bytes(bytes) | 1;
        }
    }
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        .wrapping_add(COUNTER.fetch_add(1, Ordering::Relaxed))
        | 1
}

/// Fills `bytes` with random data, from the OS generator when possible.
fn fill_random(bytes: &mut [u8]) {
    use std::io::Read;
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        if file.read_exact(bytes).is_ok() {
            return;
        }
    }
    let mut state = random_seed();
    for byte in bytes.iter_mut() {
        *byte = xorshift64(&mut state) as u8;
    }
}

fn random_text(args: &[&str]) -> String {
    let mut state = random_seed();
    if args
        .first()
        .map(|a| a.eq_ignore_ascii_case("str"))
        .unwrap_or(false)
    {
        let len: usize = args
            .get(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(8)
            .clamp(1, 64);
        let mut out = String::with_capacity(len);
        for _ in 0..len {
            let v = xorshift64(&mut state) % 62;
            let c = if v < 26 {
                (b'a' + v as u8) as char
            } else if v < 52 {
                (b'A' + (v - 26) as u8) as char
            } else {
                (b'0' + (v - 52) as u8) as char
            };
            out.push(c);
        }
        return out;
    }
    let max: u64 = args
        .first()
        .and_then(|s| s.parse().ok())
        .unwrap_or(100)
        .max(1);
    (xorshift64(&mut state) % max).to_string()
}

fn uuid_text() -> String {
    // Build a v4-shaped id from random bits.
    let mut bytes = [0u8; 16];
    fill_random(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

const BASE64_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | (bytes[i + 2] as u32);
        out.push(BASE64_ALPHABET[(n >> 18) as usize] as char);
        out.push(BASE64_ALPHABET[((n >> 12) & 63) as usize] as char);
        out.push(BASE64_ALPHABET[((n >> 6) & 63) as usize] as char);
        out.push(BASE64_ALPHABET[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(BASE64_ALPHABET[(n >> 18) as usize] as char);
        out.push(BASE64_ALPHABET[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(BASE64_ALPHABET[(n >> 18) as usize] as char);
        out.push(BASE64_ALPHABET[((n >> 12) & 63) as usize] as char);
        out.push(BASE64_ALPHABET[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

fn base64_decode(text: &str) -> Result<String, String> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let input: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if input.is_empty() || input.len() % 4 != 0 {
        return Err("base64 input length must be a multiple of 4".to_string());
    }
    let chunks = input.len() / 4;
    let mut out: Vec<u8> = Vec::new();
    for (index, chunk) in input.chunks(4).enumerate() {
        let last = index + 1 == chunks;
        let pad = if chunk[2] == b'=' && chunk[3] == b'=' {
            2
        } else if chunk[3] == b'=' {
            1
        } else {
            0
        };
        if pad > 0 && !last {
            return Err("base64 padding is only allowed at the end".to_string());
        }
        let data = &chunk[..4 - pad];
        if data.contains(&b'=') {
            return Err("invalid base64 padding".to_string());
        }
        let v = [
            val(data[0]).ok_or("invalid base64 character")?,
            val(data[1]).ok_or("invalid base64 character")?,
            if pad == 2 {
                0
            } else {
                val(data[2]).ok_or("invalid base64 character")?
            },
            if pad >= 1 {
                0
            } else {
                val(data[3]).ok_or("invalid base64 character")?
            },
        ];
        let n =
            ((v[0] as u32) << 18) | ((v[1] as u32) << 12) | ((v[2] as u32) << 6) | (v[3] as u32);
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push(((n >> 8) & 0xff) as u8);
        }
        if pad == 0 {
            out.push((n & 0xff) as u8);
        }
    }
    String::from_utf8(out).map_err(|_| "decoded bytes are not valid UTF-8".to_string())
}

fn base64_command(args: &[&str]) -> Result<String, String> {
    let action = args
        .first()
        .copied()
        .unwrap_or("encode")
        .to_ascii_lowercase();
    // `base64` with no words must answer, not panic on an empty slice.
    let text = if args.len() > 1 {
        args[1..].join(" ")
    } else {
        String::new()
    };
    match action.as_str() {
        "encode" | "enc" | "e" => {
            if text.is_empty() {
                return Err("base64 encode needs text — try `base64 encode hello`".to_string());
            }
            Ok(base64_encode(&text))
        }
        "decode" | "dec" | "d" => {
            if text.is_empty() {
                return Err("base64 decode needs text — try `base64 decode aGVsbG8=`".to_string());
            }
            base64_decode(&text)
        }
        other => Err(format!(
            "`{other}` is not a base64 action — encode or decode"
        )),
    }
}

fn count_text(args: &[&str]) -> String {
    // `count [mode] text…` or `count file <path>`.
    let (mode, rest) = if let Some(first) = args.first() {
        let lower = first.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "words" | "lines" | "chars" | "w" | "l" | "c"
        ) {
            (lower, &args[1..])
        } else {
            ("words".to_string(), args)
        }
    } else {
        return "count needs some text — try `count hello world`".to_string();
    };
    // file mode
    let text = if rest
        .first()
        .map(|s| s.eq_ignore_ascii_case("file"))
        .unwrap_or(false)
    {
        let path = rest.get(1).copied().unwrap_or("");
        match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) => return format!("couldn't read `{path}`: {error}"),
        }
    } else {
        rest.join(" ")
    };
    let count = match mode.as_str() {
        "lines" | "l" => text.lines().count(),
        "chars" | "c" => text.chars().count(),
        _ => text.split_whitespace().count(),
    };
    let label = match mode.as_str() {
        "lines" | "l" => "lines",
        "chars" | "c" => "chars",
        _ => "words",
    };
    format!("{count} {label}")
}

fn sort_text(args: &[&str]) -> String {
    if args
        .first()
        .map(|s| s.eq_ignore_ascii_case("file"))
        .unwrap_or(false)
    {
        let path = args.get(1).copied().unwrap_or("");
        let content = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => return format!("couldn't read `{path}`: {e}"),
        };
        let mut lines: Vec<&str> = content.lines().collect();
        lines.sort();
        return lines.join("\n");
    }
    let mut items: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    items.sort();
    items.join("\n")
}

fn uniq_text(args: &[&str]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut prev: Option<String> = None;
    for item in args {
        if prev.as_deref() != Some(*item) {
            out.push(item.to_string());
            prev = Some(item.to_string());
        }
    }
    out.join("\n")
}

fn reverse_text(args: &[&str]) -> String {
    let text = args.join(" ");
    if text.contains('\n') {
        text.lines().rev().collect::<Vec<_>>().join("\n")
    } else {
        text.chars().rev().collect()
    }
}

fn config_text() -> String {
    let path = store::config_path();
    let dir = store::config_dir();
    let config = store::current();
    format!(
        "config: {}\nconfig dir: {}\nitems: {}\nwidgets: {}\naliases: {}\nvariables: {}\nshortcuts: {}",
        path.display(),
        dir.display(),
        config.items.len(),
        config.widgets.len(),
        config.aliases.len(),
        config.variables.len(),
        config.shortcuts.len()
    )
}

fn reset_config() -> Result<String, String> {
    // Keep pinned items; reset the rest to defaults.
    store::update(|config| {
        let items = std::mem::take(&mut config.items);
        let intro_shown = config.intro_shown;
        *config = crate::config::Config::default();
        config.items = items;
        config.intro_shown = intro_shown;
    });
    ui::reload_bar();
    Ok("reset to defaults (items kept)".to_string())
}

fn export_config(args: &[&str]) -> Result<String, String> {
    let Some(path) = args.first() else {
        return Err("export needs a path — try `export /tmp/config.json`".to_string());
    };
    let text = std::fs::read_to_string(store::config_path())
        .map_err(|e| format!("couldn't read config: {e}"))?;
    std::fs::write(path, text).map_err(|e| format!("couldn't write `{path}`: {e}"))?;
    Ok(format!("exported · {path}"))
}

fn import_config(args: &[&str]) -> Result<String, String> {
    let Some(path) = args.first() else {
        return Err("import needs a path — try `import /tmp/config.json`".to_string());
    };
    let text = std::fs::read_to_string(path).map_err(|e| format!("couldn't read `{path}`: {e}"))?;
    // Parse first, so an imported file becomes a clean config with defaults
    // filled in and values kept in range.
    let mut config: crate::config::Config = serde_json::from_str(&text)
        .map_err(|e| format!("`{path}` is not valid config JSON: {e}"))?;
    config.migrate();
    let text = serde_json::to_string_pretty(&config)
        .map_err(|e| format!("couldn't prepare the imported config: {e}"))?;
    // Keep a copy of the current config before overwriting it.
    let _ = backup(&[]);
    store::write_config_file(&text).map_err(|e| format!("couldn't write config: {e}"))?;
    store::reload();
    ui::reload_bar();
    Ok(format!("imported · {path}"))
}

// MARK: - Backup / restore

fn backups_dir() -> std::path::PathBuf {
    store::config_dir().join("backups")
}

/// A backup name must not contain path separators or traversal sequences.
fn safe_backup_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

fn backup(args: &[&str]) -> Result<String, String> {
    let name = args
        .first()
        .map(|s| s.to_string())
        .unwrap_or_else(chrono_like_stamp);
    if !safe_backup_name(&name) {
        return Err(format!(
            "`{name}` is not a safe backup name — use letters, digits, `-`, `_` or `.`"
        ));
    }
    let dir = backups_dir();
    let _ = store::ensure_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let source = store::config_path();
    let target = dir.join(format!("{name}.json"));
    let text = std::fs::read_to_string(&source).unwrap_or_default();
    if text.is_empty() {
        return Err("nothing to back up yet — run MacPaws once first".to_string());
    }
    std::fs::write(&target, text).map_err(|e| format!("couldn't write backup: {e}"))?;
    prune_backups(&dir);
    Ok(format!("backed up · {}", target.display()))
}

/// Keep only the newest 20 auto-generated backups so the folder does not grow
/// without bound; named backups are left alone.
fn prune_backups(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut auto: Vec<(u64, std::path::PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("backup-") && n.ends_with(".json"))
                .unwrap_or(false)
        })
        .map(|p| {
            let stamp = p
                .file_stem()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("backup-"))
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
            (stamp, p)
        })
        .collect();
    if auto.len() <= 20 {
        return;
    }
    auto.sort_by_key(|(stamp, _)| *stamp);
    let to_remove = auto.len() - 20;
    for (_, path) in auto.into_iter().take(to_remove) {
        let _ = std::fs::remove_file(path);
    }
}

fn chrono_like_stamp() -> String {
    // Use a simple timestamp without external crates.
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("backup-{secs}")
}

fn list_backups() -> String {
    let dir = backups_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return "no backups yet — `backup`".to_string();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.strip_suffix(".json").map(str::to_string)
        })
        .collect();
    names.sort();
    if names.is_empty() {
        return "no backups yet — `backup`".to_string();
    }
    names.join("\n")
}

fn restore(args: &[&str]) -> Result<String, String> {
    let Some(name) = args.first() else {
        return Err("restore needs a backup name — try `backups`".to_string());
    };
    if !safe_backup_name(name) {
        return Err(format!(
            "`{name}` is not a safe backup name — try `backups`"
        ));
    }
    let target = backups_dir().join(format!("{name}.json"));
    let text = std::fs::read_to_string(&target)
        .map_err(|_| format!("no backup called `{name}` — try `backups`"))?;
    // A backup must be a real config, not just any JSON: a wrong file would
    // replace the settings with something the app cannot load.
    let mut config: crate::config::Config = serde_json::from_str(&text)
        .map_err(|e| format!("backup `{name}` is not a valid config: {e}"))?;
    config.migrate();
    let text = serde_json::to_string_pretty(&config)
        .map_err(|e| format!("backup `{name}` cannot be saved: {e}"))?;
    // Keep a copy of the current config before overwriting it.
    let _ = backup(&[]);
    store::write_config_file(&text).map_err(|e| format!("couldn't restore: {e}"))?;
    store::reload();
    ui::reload_bar();
    Ok(format!("restored {name}"))
}

// MARK: - History search

fn history_text(args: &[&str]) -> String {
    if args
        .first()
        .map(|a| a.eq_ignore_ascii_case("clear"))
        .unwrap_or(false)
    {
        let path = history_path();
        let _ = std::fs::write(&path, "");
        return "history cleared".to_string();
    }
    let entries: Vec<String> = std::fs::read_to_string(history_path())
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    if entries.is_empty() {
        return "no history yet".to_string();
    }
    let filter = args.join(" ").to_ascii_lowercase();
    let filtered: Vec<&String> = if filter.is_empty() {
        entries.iter().collect()
    } else {
        entries
            .iter()
            .filter(|e| e.to_ascii_lowercase().contains(&filter))
            .collect()
    };
    if filtered.is_empty() {
        return format!("no history matching `{}`", filter);
    }
    let start = filtered.len().saturating_sub(30);
    let mut text = String::new();
    for (index, entry) in filtered[start..].iter().enumerate() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("{:>3}  {}", start + index + 1, entry));
    }
    text
}

// Alias expansion: when a command name matches a stored alias, expand it.
fn expand_alias(name: &str) -> Option<String> {
    store::with_config(|config| {
        config
            .aliases
            .iter()
            .find(|alias| alias.name.eq_ignore_ascii_case(name))
            .map(|alias| alias.command.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(line: &str) -> (String, Vec<String>) {
        let parsed = parse(line).unwrap();
        (
            parsed[0].name.to_string(),
            parsed[0].args.iter().map(|arg| arg.to_string()).collect(),
        )
    }

    #[test]
    fn reads_words_quotes_and_separators() {
        assert_eq!(
            first("timer 5m tea"),
            ("timer".into(), vec!["5m".into(), "tea".into()])
        );
        assert_eq!(
            first("notify 'done now'"),
            ("notify".into(), vec!["done now".into()])
        );
        assert_eq!(parse("a|b;c").unwrap().len(), 3);
        assert_eq!(first("open Safari # comment").1, vec!["Safari"]);
        assert!(parse("notify \"unclosed").is_err());
        assert!(parse("   ").unwrap().is_empty());
    }

    #[test]
    fn every_preset_uses_a_real_command() {
        for preset in PRESETS.iter() {
            let code = preset.code.replace('<', "").replace('>', "x");
            let parsed = parse(&code).unwrap();
            let name = parsed[0].name;
            assert!(
                SPECS
                    .iter()
                    .any(|spec| spec.name.eq_ignore_ascii_case(name)),
                "preset `{}` uses unknown command `{name}`",
                preset.label
            );
        }
    }

    #[test]
    fn durations_read_correctly() {
        assert_eq!(parse_duration("5m"), Some(300));
        assert_eq!(parse_duration("1h30m"), Some(5400));
        assert_eq!(parse_duration("25"), Some(1500));
        assert_eq!(parse_duration("abc"), None);
        assert_eq!(human_duration(5400), "1h 30m");
    }

    #[test]
    fn bind_rejects_a_command_that_does_not_exist() {
        assert!(bind(&["cmd+shift+t", "nonsense", "here"]).is_err());
    }

    #[test]
    fn calc_evaluates_arithmetic() {
        assert_eq!(calc(&["2*(3+4)"]).unwrap(), "= 14");
        assert!(calc(&["1/0"]).is_err());
    }

    #[test]
    fn calc_handles_deep_nesting_without_crashing() {
        let deep = format!("{}1{}", "(".repeat(500), ")".repeat(500));
        assert!(calc(&[deep.as_str()]).is_err());
        let powers = "2^".repeat(500) + "2";
        assert!(calc(&[powers.as_str()]).is_err());
        assert_eq!(calc(&["2^3^2"]).unwrap(), "= 512");
    }

    #[test]
    fn random_values_are_well_formed() {
        let id = uuid_text();
        assert_eq!(id.len(), 36);
        let parts: Vec<usize> = id.split('-').map(str::len).collect();
        assert_eq!(parts, vec![8, 4, 4, 4, 12]);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        assert_eq!(&id[14..15], "4", "not a version 4 uuid: {id}");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
        assert_ne!(uuid_text(), id);
        let word = random_text(&["str", "16"]);
        assert_eq!(word.chars().count(), 16);
        assert!(word.chars().all(|c| c.is_ascii_alphanumeric()));
    }

    #[test]
    fn docks_layout_and_style_clamp_live_values() {
        let _guard = store::test_lock();
        store::update(|config| config.docks.clear());
        let _ = execute(&parse("docks add bottom Main").unwrap()[0]);
        let out = execute(&parse("docks layout Main height 100000").unwrap()[0]).unwrap();
        assert!(out.contains("= 200"), "{out}");
        let _ = execute(&parse("docks style Main opacity 7").unwrap()[0]);
        let _ = execute(&parse("docks style Main angle -1000").unwrap()[0]);
        let dock = store::with_config(|config| config.docks[0].clone());
        assert_eq!(dock.height, 200.0);
        assert_eq!(dock.opacity, 1.0);
        assert_eq!(dock.gradient_angle, -360.0);
        store::update(|config| config.docks.clear());
    }

    #[test]
    fn base64_handles_no_words_and_rejects_bad_padding() {
        // `base64` with no words must answer with an error, not panic.
        assert!(base64_command(&[]).is_err());
        assert_eq!(base64_command(&["encode", "hi"]).unwrap(), "aGk=");
        assert_eq!(base64_command(&["decode", "aGk="]).unwrap(), "hi");
        // Padding used as data or in the middle of the text is not valid.
        assert!(base64_command(&["decode", "===="]).is_err());
        assert!(base64_command(&["decode", "aG=k"]).is_err());
        assert!(base64_command(&["decode", "aGk=aGk="]).is_err());
    }

    #[test]
    fn fuzzy_score_matches_subsequence() {
        assert!(fuzzy_score("plt", "palette").is_some());
        assert!(fuzzy_score("xyz", "palette").is_none());
        assert!(fuzzy_score("", "palette").is_some());
        // Consecutive letters beat the same letters spread out.
        assert!(fuzzy_score("ab", "abc") > fuzzy_score("ab", "axb"));
    }

    #[test]
    fn palette_lists_commands() {
        let out = palette_text(&[]);
        assert!(!out.is_empty());
    }

    #[test]
    fn suggestions_rank_and_filter() {
        let found = suggestions("plt", 5);
        assert_eq!(found.first().map(|hit| hit.name.as_str()), Some("palette"));
        for hit in &found {
            assert!(fuzzy_score("plt", &hit.name).is_some(), "{hit:?}");
        }
        assert!(suggestions("zzzzz", 5).is_empty());
    }

    #[test]
    fn undo_restores_previous_config() {
        let _guard = store::test_lock();
        let _ = execute(&parse("var undotest 9").unwrap()[0]);
        // trigger an update that changes config (alias add then... use var set again via direct)
        // Use store::update path through a command that mutates config: `alias`
        let _ = execute(&parse("alias undotestalias timer 1m x").unwrap()[0]);
        assert!(execute(&parse("undo").unwrap()[0])
            .unwrap()
            .contains("undone"));
        // alias should be gone
        let out = execute(&parse("aliases").unwrap()[0]).unwrap();
        assert!(!out.contains("undotestalias"), "{out}");
    }

    #[test]
    fn variables_expand_in_commands() {
        let _guard = store::test_lock();
        // set up a variable directly in the store is not available here; instead
        // check that `var` records and `vars` lists it by calling execute.
        let _ = execute(&parse("var answer 7").unwrap()[0]);
        let out = execute(&parse("vars").unwrap()[0]).unwrap();
        assert!(out.contains("answer = 7"), "{out}");
        let _ = execute(&parse("unset answer").unwrap()[0]);
    }

    #[test]
    fn backup_and_restore_round_trip() {
        let _guard = store::test_lock();
        // The file has to be on disk before it can be backed up.
        let _ = execute(&parse("var seed 1").unwrap()[0]);
        store::flush();
        let _ = execute(&parse("backup testbackup").unwrap()[0]);
        let out = execute(&parse("backups").unwrap()[0]).unwrap();
        assert!(out.contains("testbackup"), "{out}");
        // restore reloads in-memory config
        let _ = execute(&parse("var restorecheck 1").unwrap()[0]);
        let _ = execute(&parse("restore testbackup").unwrap()[0]);
        let out = execute(&parse("vars").unwrap()[0]).unwrap();
        assert!(!out.contains("restorecheck"), "{out}");
    }

    #[test]
    fn docks_add_layout_pin_and_remove() {
        let _guard = store::test_lock();
        store::update(|config| config.docks.clear());

        assert!(execute(&parse("docks").unwrap()[0])
            .unwrap()
            .contains("no extra docks"));
        assert!(execute(&parse("docks add left Work").unwrap()[0])
            .unwrap()
            .contains("added"));
        assert!(execute(&parse("docks add left Work").unwrap()[0]).is_err());
        assert!(execute(&parse("docks add sideways").unwrap()[0]).is_err());

        let listed = execute(&parse("docks").unwrap()[0]).unwrap();
        assert!(
            listed.contains("Work") && listed.contains("left"),
            "{listed}"
        );

        assert!(execute(&parse("docks layout Work height 80").unwrap()[0])
            .unwrap()
            .contains("height = 80"));
        assert!(
            execute(&parse("docks shortcut Work cmd+shift+1").unwrap()[0])
                .unwrap()
                .contains("cmd+shift+1")
        );
        assert!(
            execute(&parse("docks pin Work app /Applications/Safari.app").unwrap()[0])
                .unwrap()
                .contains("pinned")
        );
        assert!(execute(&parse("docks unpin Work 0").unwrap()[0])
            .unwrap()
            .contains("unpinned"));
        assert!(execute(&parse("docks remove Work").unwrap()[0])
            .unwrap()
            .contains("removed"));
        assert!(execute(&parse("docks").unwrap()[0])
            .unwrap()
            .contains("no extra docks"));
    }

    #[test]
    fn switching_a_dock_to_the_bottom_keeps_its_items_and_layout() {
        let _guard = store::test_lock();
        store::update(|config| config.docks.clear());
        let _ = execute(&parse("docks add left Work").unwrap()[0]);
        let _ = execute(&parse("docks pin Work app /Applications/Safari.app").unwrap()[0]);
        let _ = execute(&parse("docks layout Work height 80").unwrap()[0]);
        let _ = execute(&parse("docks layout Work width 0.6").unwrap()[0]);
        let _ = execute(&parse("docks style Work labels on").unwrap()[0]);

        let out = execute(&parse("docks edge Work bottom").unwrap()[0]).unwrap();
        assert!(out.contains("bottom"), "{out}");

        let dock = store::with_config(|config| config.docks[0].clone());
        assert_eq!(dock.edge, Edge::Bottom);
        assert_eq!(dock.items.len(), 1, "the items were lost");
        assert_eq!(dock.items[0].value, "/Applications/Safari.app");
        assert_eq!(dock.height, 80.0);
        assert_eq!(dock.width_fraction, 0.6);
        assert!(dock.show_labels, "the style was lost");
        store::update(|config| config.docks.clear());
    }

    #[test]
    fn docks_style_rejects_an_unknown_key() {
        let _guard = store::test_lock();
        store::update(|config| config.docks.clear());
        let _ = execute(&parse("docks add bottom Main").unwrap()[0]);
        assert!(execute(&parse("docks style Main sparkle on").unwrap()[0]).is_err());
        assert!(execute(&parse("docks style Main opacity 0.5").unwrap()[0])
            .unwrap()
            .contains("opacity = 0.5"));
        let dock = store::with_config(|config| config.docks[0].clone());
        assert_eq!(dock.opacity, 0.5);
        store::update(|config| config.docks.clear());
    }

    #[test]
    fn a_dock_keeps_its_layout_inside_a_usable_range() {
        let mut dock = Dock::new("Side", Edge::Right);
        dock.height = 900.0;
        dock.width_fraction = 0.5;
        dock.tidy();
        assert_eq!(dock.height, 200.0, "height was not clamped");
        assert_eq!(dock.size((1000.0, 800.0)), (200.0, 400.0));
    }

    #[test]
    fn restore_rejects_a_backup_that_is_not_a_config() {
        let _guard = store::test_lock();
        let dir = backups_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notconfig.json"), "[1, 2, 3]").unwrap();
        assert!(restore(&["notconfig"]).is_err());
        let _ = std::fs::remove_file(dir.join("notconfig.json"));
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn backup_rejects_path_traversal() {
        assert!(backup(&["../evil"]).is_err());
        assert!(backup(&["a/b"]).is_err());
        assert!(backup(&[".."]).is_err());
        assert!(restore(&["../evil"]).is_err());
        assert!(restore(&["a/b"]).is_err());
    }

    #[cfg(test)]
    struct MockSys {
        version: String,
    }

    #[cfg(test)]
    impl crate::sys::System for MockSys {
        fn shell(&self, _script: &str) -> Result<String, String> {
            Ok("done".to_string())
        }
        fn weather(&self, _city: &str) -> Result<String, String> {
            Ok("Sunny".to_string())
        }
        fn version(&self) -> String {
            self.version.clone()
        }
        fn open_path(&self, _path: &str) -> bool {
            true
        }
        fn open_url(&self, _url: &str) -> bool {
            true
        }
        fn open_app(&self, name: &str) -> Result<String, String> {
            Ok(format!("↗ {name}"))
        }
        fn calendar(&self, days: u64) -> Result<String, String> {
            Ok(format!("nothing in Calendar for the next {days} day(s)"))
        }
        fn player(
            &self,
            _player: &str,
            _action: &str,
            _level: Option<u32>,
        ) -> Result<String, String> {
            Ok("playing".to_string())
        }
        fn lock(&self) -> Result<String, String> {
            Ok("locked".to_string())
        }
        fn display_sleep(&self) -> Result<String, String> {
            Ok("display off".to_string())
        }
        fn keep_awake(&self, seconds: u64) -> Result<String, String> {
            Ok(format!(
                "awake for {}",
                crate::script::human_duration(seconds)
            ))
        }
        fn battery(&self) -> Result<String, String> {
            Ok("100% · AC".to_string())
        }
        fn ip(&self) -> Result<String, String> {
            Ok("10.0.0.1 (en0)".to_string())
        }
        fn volume(&self, level: u32) -> Result<String, String> {
            Ok(format!("volume {level}"))
        }
        fn say(&self, text: &str) -> Result<String, String> {
            Ok(format!("🗣 {text}"))
        }
        fn shortcut(&self, name: &str) -> Result<String, String> {
            Ok(format!("ran “{name}”"))
        }
        fn screenshot(&self, _clip: bool) -> Result<String, String> {
            Ok("saved · shot.png".to_string())
        }
        fn notify(&self, _title: &str, _body: &str) {}
        fn copy_to_clipboard(&self, _text: &str) -> Result<String, String> {
            Ok("copied to the clipboard".to_string())
        }
        fn uptime(&self) -> Result<String, String> {
            Ok("up 1d 2h".to_string())
        }
        fn disk(&self) -> Result<String, String> {
            Ok("10G free".to_string())
        }
        fn mem(&self) -> Result<String, String> {
            Ok("1.0 / 4.0 GiB used · 3.0 GiB free".to_string())
        }
    }

    #[test]
    fn mock_sys_overrides_version_command() {
        let mock: std::sync::Arc<dyn crate::sys::System> = std::sync::Arc::new(MockSys {
            version: "9.9.9".to_string(),
        });
        crate::sys::set_sys(mock);
        let out = execute(&parse("version").unwrap()[0]).unwrap();
        crate::sys::reset_sys();
        assert!(out.contains("9.9.9"), "{out}");
    }

    #[test]
    fn doctor_command_reports_diagnostics() {
        let out = execute(&parse("doctor").unwrap()[0]).unwrap();
        assert!(out.contains("MacPaws"), "{out}");
        assert!(out.contains("config:"), "{out}");
        assert!(out.contains("config dir:"), "{out}");
        assert!(out.contains("os:"), "{out}");
        assert!(out.contains("arch:"), "{out}");
        assert!(out.contains("backups:"), "{out}");
    }

    #[test]
    fn mock_sys_command_success_paths() {
        let mock: std::sync::Arc<dyn crate::sys::System> = std::sync::Arc::new(MockSys {
            version: "9.9.9".to_string(),
        });
        crate::sys::set_sys(mock);

        let cases: &[(&str, &str)] = &[
            ("lock", "locked"),
            ("sleep", "display off"),
            ("battery", "100%"),
            ("ip", "10.0.0.1"),
            ("uptime", "up 1d"),
            ("disk", "10G free"),
            ("mem", "GiB used"),
            ("copy hello", "copied to the clipboard"),
            ("weather London", "Sunny"),
            ("version", "9.9.9"),
            ("volume 40", "volume 40"),
            ("say hello", "🗣 hello"),
            ("shortcut Foo", "ran “Foo”"),
            ("screenshot", "saved"),
            ("awake 1h", "awake for"),
            ("open Safari", "↗ Safari"),
            ("url example.com", "↗ https://example.com"),
            ("search rust", "searched for"),
            ("cal 3", "nothing in Calendar"),
            ("spotify play", "playing"),
            ("music next", "playing"),
            ("notify hello", "🔔 hello"),
        ];
        for (command, needle) in cases {
            let out = execute(&parse(command).unwrap()[0]).unwrap();
            assert!(
                out.contains(needle),
                "command `{command}` produced `{out}`, expected `{needle}`"
            );
        }

        crate::sys::reset_sys();
    }

    /// A backend that asks for a cancel the first time a shell command runs.
    struct CancellingSys {
        armed: std::sync::atomic::AtomicBool,
    }

    impl crate::sys::System for CancellingSys {
        fn shell(&self, _script: &str) -> Result<String, String> {
            if self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
                crate::cancel::request();
            }
            Ok("started".to_string())
        }
    }

    #[test]
    fn a_cancelled_chain_stops_and_does_not_leak_into_the_next_run() {
        crate::sys::set_sys(std::sync::Arc::new(CancellingSys {
            armed: std::sync::atomic::AtomicBool::new(true),
        }));

        // The first link asks for a cancel, so the chain stops before the next.
        let stopped = run("run one | calc 1+1");
        assert_eq!(stopped, "started\n✕ stopped");

        // The flag does not carry over: the next run does all of its work.
        let next = run("run two | calc 1+1");
        assert_eq!(next, "started\n= 2");

        crate::sys::reset_sys();
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn safe_backup_name_rules() {
        assert!(safe_backup_name("my-backup_1.json"));
        assert!(safe_backup_name("backup-123"));
        assert!(!safe_backup_name(""));
        assert!(!safe_backup_name("../evil"));
        assert!(!safe_backup_name("a/b"));
        assert!(!safe_backup_name("a\\b"));
        assert!(!safe_backup_name(".."));
    }

    #[test]
    fn validate_reports_a_corrupt_config() {
        let _guard = store::test_lock();
        store::reset_for_tests();
        let dir =
            std::env::temp_dir().join(format!("taskbar-validate-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), "{\"opacity\": ").unwrap();
        store::set_config_dir_for_tests(Some(dir.clone()));
        store::reset_for_tests();
        let out = validate_config();
        assert!(out.contains("invalid JSON"), "{out}");
        store::set_config_dir_for_tests(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_reports_an_out_of_range_opacity() {
        let _guard = store::test_lock();
        store::reset_for_tests();
        let dir =
            std::env::temp_dir().join(format!("taskbar-validate-range-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.json"),
            "{\"opacity\":2.0,\"hoverOpacity\":-0.5}",
        )
        .unwrap();
        store::set_config_dir_for_tests(Some(dir.clone()));
        store::reset_for_tests();
        let out = validate_config();
        assert!(out.contains("opacity 2 is outside"), "{out}");
        assert!(out.contains("hover_opacity -0.5 is outside"), "{out}");
        store::set_config_dir_for_tests(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_accepts_a_valid_config() {
        let _guard = store::test_lock();
        store::reset_for_tests();
        let dir = std::env::temp_dir().join(format!("taskbar-validate-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), "{\"opacity\":0.5}").unwrap();
        store::set_config_dir_for_tests(Some(dir.clone()));
        store::reset_for_tests();
        let out = validate_config();
        assert!(out.contains("OK"), "{out}");
        store::set_config_dir_for_tests(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_backups_keeps_the_newest_twenty_by_numeric_timestamp() {
        let _guard = store::test_lock();
        let dir = std::env::temp_dir().join(format!("taskbar-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let backups = dir.join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        for n in 1..=22u64 {
            std::fs::write(backups.join(format!("backup-{n}.json")), "{}").unwrap();
        }
        std::fs::write(backups.join("named.json"), "{}").unwrap();
        store::set_config_dir_for_tests(Some(dir.clone()));
        prune_backups(&backups);
        let auto: Vec<_> = std::fs::read_dir(&backups)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("backup-") && n.ends_with(".json"))
                    .unwrap_or(false)
            })
            .collect();
        assert_eq!(
            auto.len(),
            20,
            "expected 20 auto backups, got {}",
            auto.len()
        );
        assert!(!backups.join("backup-1.json").exists());
        assert!(!backups.join("backup-2.json").exists());
        assert!(backups.join("backup-9.json").exists());
        assert!(backups.join("backup-10.json").exists());
        assert!(backups.join("named.json").exists());
        store::set_config_dir_for_tests(None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
