//! The Linux front end: the same panel, in the terminal.
//!
//! No GTK, no Qt, no display server: this is the command panel as a console.
//! It runs the same Barscript, the same timers and the same settings file as
//! the macOS app, with the panel's colours taken from that file.
//!
//! ```text
//! macpaws                     open the panel (interactive)
//! macpaws timer 5m tea        run one line and exit
//! macpaws --exec "…"          the same, for desktop keyboard shortcuts
//! macpaws --daemon "…"        stay alive so timers can fire
//! macpaws --config            print the settings file path
//! macpaws --help              this text
//! ```

use std::io::{BufRead, IsTerminal, Write};

use crate::color;
use crate::script;
use crate::store;
use crate::timers;

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => panel(),
        Some("--help") | Some("-h") => usage(),
        Some("--exec") | Some("-e") => exec(&args[1..]),
        Some("--daemon") => daemon(&args[1..]),
        Some("--config") => println!("{}", store::config_path().display()),
        Some("--restore-dock") => {
            println!("this build has no Dock to touch");
        }
        Some("--diagnostics") => print_line(&script::run("diagnostics")),
        Some("--binds") | Some("--shortcuts") => print_line(&script::run("binds")),
        Some(flag) if flag.starts_with('-') => {
            eprintln!("unknown option {flag}\n");
            usage();
        }
        Some(_) => exec(&args),
    }
}

fn usage() {
    let theme = Theme::load();
    println!("{}", theme.bold("MacPaws · command panel"));
    println!(
        "\n  macpaws                     open the panel (interactive)\
         \n  macpaws timer 5m tea        run one line and exit\
         \n  macpaws --exec \"…\"          the same, for desktop keyboard shortcuts\
         \n  macpaws --daemon \"…\"        stay alive so timers can fire\
         \n  macpaws --config            print the settings file path\
         \n  macpaws --binds             the keys you have given\
         \n  macpaws --help              this text"
    );
    println!("\nSettings: {}", store::config_path().display());
    println!("Language: type `help` in the panel.");
}

/// Runs the given words as one Barscript line.
fn exec(words: &[String]) {
    if words.is_empty() {
        usage();
        return;
    }
    let line = words.join(" ");
    let theme = Theme::load();
    script::record_history(&line);
    let output = script::run(&line);
    if !output.is_empty() {
        print_line(&output);
    }
    let failed = output.starts_with('✕');
    wait_for_timers(&theme);
    // The saver is debounced; a one-shot run must not exit before it writes.
    store::flush();
    if failed {
        std::process::exit(1);
    }
}

/// Timers live in this process, so a `--exec` that starts one waits for it.
fn wait_for_timers(theme: &Theme) {
    let started = timers::list().len();
    if started == 0 {
        return;
    }
    if std::io::stdout().is_terminal() {
        println!(
            "{}",
            theme.dim(&format!(
                "⏳ waiting for {started} timer(s) — Ctrl-C to stop"
            ))
        );
    }
    while !timers::list().is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

fn daemon(words: &[String]) {
    let theme = Theme::load();
    if !words.is_empty() {
        script::record_history(&words.join(" "));
        let output = script::run(&words.join(" "));
        if !output.is_empty() {
            print_line(&output);
        }
    }
    println!("{}", theme.dim("macpaws is awake — Ctrl-C to stop"));
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// The interactive panel.
fn panel() {
    let theme = Theme::load();
    banner(&theme);
    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        print!("{} ", theme.accent(&theme.prompt));
        let _ = std::io::stdout().flush();
        line.clear();
        match stdin.lock().read_line(&mut line) {
            Ok(0) | Err(_) => {
                println!();
                break;
            }
            Ok(_) => {}
        }
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        script::record_history(text);
        if matches!(text, "quit" | "exit" | ":q") {
            break;
        }
        let output = script::run(text);
        if !output.is_empty() {
            print_line(&output);
        }
    }
    store::flush();
}

fn banner(theme: &Theme) {
    let (title, panel) = store::with_config(|config| {
        (
            if config.panel_title.trim().is_empty() {
                "MacPaws".to_string()
            } else {
                config.panel_title.clone()
            },
            config.panel_summary(),
        )
    });
    println!("{}", theme.bold(&title));
    if !panel.is_empty() {
        println!("{}", theme.dim(&panel));
    }
    println!(
        "{}",
        theme.dim(&format!(
            "help for the language · {} for settings · exit to quit",
            store::config_path().display()
        ))
    );
    let running = timers::list().len();
    if running > 0 {
        println!(
            "{}",
            theme.dim(&format!("{running} timer(s) already running"))
        );
    }
}

pub fn clear() {
    if std::io::stdout().is_terminal() {
        print!("\u{1b}[2J\u{1b}[H");
        let _ = std::io::stdout().flush();
    }
}

fn print_line(text: &str) {
    let theme = Theme::load();
    for line in text.lines() {
        if line.starts_with('✕') {
            println!("{}", theme.error(line));
        } else {
            println!("{}", theme.text(line));
        }
    }
}

/// A plain sRGB triple, for the terminal panel's ANSI colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Rgb {
    r: u8,
    g: u8,
    b: u8,
}

impl Rgb {
    const fn new(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }

    /// Mixes towards `other`; `0.0` is self, `1.0` is the other colour.
    fn mix(self, other: Rgb, amount: f64) -> Rgb {
        let amount = amount.clamp(0.0, 1.0);
        let blend = |a: u8, b: u8| {
            (a as f64 + (b as f64 - a as f64) * amount)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Rgb::new(
            blend(self.r, other.r),
            blend(self.g, other.g),
            blend(self.b, other.b),
        )
    }

    fn foreground(self) -> String {
        format!("\u{1b}[38;2;{};{};{}m", self.r, self.g, self.b)
    }
}

/// A configured hex colour, or `fallback` when it is not one.
fn rgb(hex: &str, fallback: Rgb) -> Rgb {
    color::rgba(hex).map_or(fallback, |c| Rgb::new(c.r, c.g, c.b))
}

/// The panel's colours, from the same settings file the macOS panel uses.
struct Theme {
    colour: bool,
    accent: Rgb,
    text: Rgb,
    dim: Rgb,
    error: Rgb,
    prompt: String,
}

impl Theme {
    fn load() -> Theme {
        let colour = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        let (accent, foreground, prompt) = store::with_config(|config| {
            (
                rgb(&config.accent_hex, Rgb::new(255, 255, 255)),
                rgb(&config.panel_color, Rgb::new(16, 16, 20)),
                if config.panel_prompt.trim().is_empty() {
                    "›".to_string()
                } else {
                    config.panel_prompt.clone()
                },
            )
        });
        Theme {
            colour,
            accent,
            text: foreground.mix(Rgb::new(255, 255, 255), 0.9),
            dim: foreground.mix(Rgb::new(255, 255, 255), 0.45),
            error: Rgb::new(255, 120, 120),
            prompt,
        }
    }

    fn paint(&self, colour: Rgb, text: &str) -> String {
        if self.colour {
            format!("{}{}\u{1b}[0m", colour.foreground(), text)
        } else {
            text.to_string()
        }
    }

    fn accent(&self, text: &str) -> String {
        self.paint(self.accent, text)
    }

    fn text(&self, text: &str) -> String {
        self.paint(self.text, text)
    }

    fn dim(&self, text: &str) -> String {
        self.paint(self.dim, text)
    }

    fn error(&self, text: &str) -> String {
        self.paint(self.error, text)
    }

    fn bold(&self, text: &str) -> String {
        if self.colour {
            format!("{}{}\u{1b}[0m", self.accent.foreground(), text)
        } else {
            text.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_and_escapes() {
        assert_eq!(
            Rgb::new(0, 0, 0).mix(Rgb::new(255, 255, 255), 0.5),
            Rgb::new(128, 128, 128)
        );
        assert_eq!(Rgb::new(1, 2, 3).foreground(), "\u{1b}[38;2;1;2;3m");
    }
}
