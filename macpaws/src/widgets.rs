//! Custom widgets and buttons.
//!
//! A widget is a small button at the end of the bar. Its kind says what it
//! shows: a clock, the battery, the weather, or the output of a shell command.
//! Its `command` is a Barscript line, so clicking it can do anything the
//! language can do.
//!
//! The live reads happen on a worker thread (`tick`) and land in a small cache,
//! so drawing the bar never waits for `date`, `pmset` or the weather.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use crate::config::{Widget, WidgetKind};
use crate::{store, sys};

/// One starting point `widget add` knows about.
pub struct Template {
    pub name: &'static str,
    pub title: &'static str,
    pub kind: WidgetKind,
    /// A city for the weather, or a shell command.
    pub source: &'static str,
    /// The Barscript line a click runs; empty for a read-only widget.
    pub command: &'static str,
    pub detail: &'static str,
}

/// The prebuilt widgets and buttons. `widget add <name>` copies one.
pub const TEMPLATES: [Template; 15] = [
    Template {
        name: "clock",
        title: "Clock",
        kind: WidgetKind::Clock,
        source: "",
        command: "",
        detail: "the current time",
    },
    Template {
        name: "date",
        title: "Date",
        kind: WidgetKind::Date,
        source: "",
        command: "",
        detail: "the day and date",
    },
    Template {
        name: "battery",
        title: "Battery",
        kind: WidgetKind::Battery,
        source: "",
        command: "",
        detail: "charge level and power source",
    },
    Template {
        name: "ip",
        title: "IP",
        kind: WidgetKind::Ip,
        source: "",
        command: "",
        detail: "the network address",
    },
    Template {
        name: "disk",
        title: "Disk",
        kind: WidgetKind::Disk,
        source: "",
        command: "",
        detail: "free space on the main drive",
    },
    Template {
        name: "memory",
        title: "Memory",
        kind: WidgetKind::Memory,
        source: "",
        command: "",
        detail: "memory in use",
    },
    Template {
        name: "uptime",
        title: "Uptime",
        kind: WidgetKind::Uptime,
        source: "",
        command: "",
        detail: "how long this machine has been up",
    },
    Template {
        name: "weather",
        title: "Weather",
        kind: WidgetKind::Weather,
        source: "",
        command: "",
        detail: "weather for a city (or your own place)",
    },
    Template {
        name: "shell",
        title: "Shell",
        kind: WidgetKind::Shell,
        source: "date +%H:%M",
        command: "",
        detail: "the output of any shell command",
    },
    Template {
        name: "font",
        title: "Font",
        kind: WidgetKind::Font,
        source: "latest",
        command: "",
        detail: "the newest font traced from a wallpaper (or a subset key)",
    },
    Template {
        name: "lock",
        title: "Lock",
        kind: WidgetKind::Button,
        source: "",
        command: "lock",
        detail: "a button that locks the screen",
    },
    Template {
        name: "screenshot",
        title: "Shot",
        kind: WidgetKind::Button,
        source: "",
        command: "screenshot",
        detail: "a button that takes a screenshot",
    },
    Template {
        name: "music",
        title: "Next",
        kind: WidgetKind::Button,
        source: "",
        command: "music next",
        detail: "a button that skips to the next track",
    },
    Template {
        name: "focus",
        title: "Focus 25",
        kind: WidgetKind::Button,
        source: "",
        command: "timer 25m Focus",
        detail: "a button that starts a 25 minute timer",
    },
    Template {
        name: "notes",
        title: "Notes",
        kind: WidgetKind::Button,
        source: "",
        command: "notes",
        detail: "a button that opens your notes",
    },
];

pub fn template(name: &str) -> Option<&'static Template> {
    let name = name.trim().to_ascii_lowercase();
    TEMPLATES.iter().find(|template| template.name == name)
}

/// The whole prebuilt set, one per line, as `widget kinds` shows it.
pub fn templates_text() -> String {
    TEMPLATES
        .iter()
        .map(|template| {
            format!(
                "{:<12} {:<8} {}",
                template.name,
                template.kind.name(),
                template.detail
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The template names, for an error message or a list.
pub fn template_names() -> String {
    TEMPLATES
        .iter()
        .map(|template| template.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Builds a widget from a template. `extra` is the city, the shell command or
/// the mod name; a button takes it as the line it runs.
pub fn from_template(template: &Template, extra: &str) -> Widget {
    let extra = extra.trim();
    let mut widget = Widget {
        title: template.title.to_string(),
        kind: template.kind,
        source: template.source.to_string(),
        command: template.command.to_string(),
        ..Widget::default()
    };
    match template.kind {
        WidgetKind::Button => {
            if !extra.is_empty() {
                widget.command = extra.to_string();
            }
        }
        WidgetKind::Shell | WidgetKind::Weather | WidgetKind::Font if !extra.is_empty() => {
            widget.source = extra.to_string();
            // The city is a better title than "Weather".
            if matches!(template.kind, WidgetKind::Weather) {
                widget.title = extra.to_string();
            }
        }
        _ => {}
    }
    widget
}

/// A button the user wrote outright: a title and the line it runs.
pub fn button(title: &str, command: &str) -> Widget {
    Widget {
        title: title.trim().to_string(),
        kind: WidgetKind::Button,
        command: command.trim().to_string(),
        ..Widget::default()
    }
}

/// The text a widget shows right now. Live kinds ask the machine; this can be
/// slow, so callers on the main thread use `shown` and let `tick` fill it in.
pub fn text(widget: &Widget) -> String {
    let kind = widget.kind;
    let raw = match kind {
        WidgetKind::Button | WidgetKind::Unknown => widget.label(),
        WidgetKind::Clock => clock("date +%H:%M"),
        WidgetKind::Date => clock("date '+%a %d %b'"),
        WidgetKind::Battery => sys::sys().battery().unwrap_or_else(failed),
        WidgetKind::Ip => sys::sys().ip().unwrap_or_else(failed),
        WidgetKind::Disk => sys::sys().disk().unwrap_or_else(failed),
        WidgetKind::Memory => sys::sys().mem().unwrap_or_else(failed),
        WidgetKind::Uptime => sys::sys().uptime().unwrap_or_else(failed),
        WidgetKind::Weather => sys::sys().weather(&widget.source).unwrap_or_else(failed),
        WidgetKind::Font => fontkit::subsets::widget_text(&widget.source),
        WidgetKind::Shell => {
            if widget.source.trim().is_empty() {
                widget.label()
            } else {
                sys::sys().shell(&widget.source).unwrap_or_else(failed)
            }
        }
    };
    trim_text(raw, 40)
}

fn clock(command: &str) -> String {
    sys::sys().shell(command).unwrap_or_else(failed)
}

fn failed(error: String) -> String {
    // Only the first line fits on a bar; the rest is in the command panel.
    error.lines().next().unwrap_or("?").to_string()
}

fn trim_text(text: String, limit: usize) -> String {
    let text = text.trim().to_string();
    if text.chars().count() <= limit {
        return text;
    }
    let mut short: String = text.chars().take(limit.saturating_sub(1)).collect();
    short.push('…');
    short
}

// MARK: - Cache

static CACHE: Mutex<Option<HashMap<String, (Instant, String)>>> = Mutex::new(None);
static REFRESHING: AtomicBool = AtomicBool::new(false);

/// What a widget should draw now: its cached value, or its title until the
/// first read lands.
pub fn shown(widget: &Widget) -> String {
    if !widget.kind.is_live() {
        return widget.label();
    }
    if let Some(cache) = CACHE.lock().unwrap().as_ref() {
        if let Some((_, text)) = cache.get(&widget.id) {
            return text.clone();
        }
    }
    widget.label()
}

fn due(widget: &Widget) -> bool {
    let cache = CACHE.lock().unwrap();
    match cache.as_ref().and_then(|cache| cache.get(&widget.id)) {
        Some((read_at, _)) => read_at.elapsed().as_secs() >= widget.kind.refresh_seconds(),
        None => true,
    }
}

/// Reads the values that have gone stale, on a worker thread. The bar calls
/// this from its own timer; a second call while a read is in flight does
/// nothing.
pub fn tick() {
    if REFRESHING.swap(true, Ordering::SeqCst) {
        return;
    }
    let stale: Vec<Widget> = store::with_config(|config| {
        config
            .widgets
            .iter()
            .filter(|widget| widget.kind.is_live() && due(widget))
            .cloned()
            .collect()
    });
    if stale.is_empty() {
        REFRESHING.store(false, Ordering::SeqCst);
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("taskbar-widgets".into())
        .spawn(move || {
            for widget in stale {
                let value = text(&widget);
                let mut slot = CACHE.lock().unwrap();
                slot.get_or_insert_with(HashMap::new)
                    .insert(widget.id.clone(), (Instant::now(), value));
            }
            REFRESHING.store(false, Ordering::SeqCst);
        });
    if spawned.is_err() {
        REFRESHING.store(false, Ordering::SeqCst);
    }
}

// MARK: - List

/// The widgets, one per line, as the `widgets` command shows them.
pub fn list_text() -> String {
    let widgets = store::with_config(|config| config.widgets.clone());
    if widgets.is_empty() {
        return format!(
            "no widgets yet — `widget add clock`, or start from one of: {}",
            template_names()
        );
    }
    widgets
        .iter()
        .enumerate()
        .map(|(index, widget)| {
            // The list is read on the command thread, so it can measure now
            // instead of waiting for the bar's next refresh.
            let value = text(widget);
            let action = if widget.command.trim().is_empty() {
                String::new()
            } else {
                format!("  → {}", widget.command)
            };
            format!(
                "{}. {:<12} {:<8} {}{}",
                index + 1,
                widget.label(),
                widget.kind.name(),
                value,
                action
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Removes a widget by its number in `widgets` or by its id.
pub fn remove(target: &str) -> Result<String, String> {
    let target = target.trim();
    let widgets = store::with_config(|config| config.widgets.clone());
    let found = target
        .parse::<usize>()
        .ok()
        .and_then(|number| number.checked_sub(1))
        .filter(|index| *index < widgets.len())
        .or_else(|| widgets.iter().position(|widget| widget.id == target));
    let Some(index) = found else {
        return Err(format!(
            "no widget called `{target}` — `widgets` lists them"
        ));
    };
    let name = widgets[index].label();
    store::update(|config| {
        if index < config.widgets.len() {
            config.widgets.remove(index);
        }
    });
    Ok(format!("removed {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_can_be_built_and_has_a_title() {
        for template in TEMPLATES.iter() {
            let widget = from_template(template, "extra");
            assert!(!widget.label().trim().is_empty(), "{}", template.name);
            assert_eq!(widget.kind, template.kind);
            if template.kind == WidgetKind::Button {
                assert_eq!(widget.command, "extra");
            }
        }
    }

    #[test]
    fn a_button_shows_its_title_and_its_command() {
        let widget = button("Shot", "screenshot");
        assert_eq!(shown(&widget), "Shot");
        assert_eq!(text(&widget), "Shot");
        assert_eq!(widget.command, "screenshot");
    }

    #[test]
    fn template_names_round_trip() {
        assert!(template("clock").is_some());
        assert!(template("CLOCK").is_some());
        assert!(template("nothing-like-this").is_none());
    }

    #[test]
    fn a_font_widget_shows_a_family_or_no_font() {
        let widget = from_template(template("font").expect("font template"), "");
        assert_eq!(widget.kind, WidgetKind::Font);
        assert_eq!(widget.title, "Font");
        assert_eq!(widget.source, "latest");
        let value = text(&widget);
        assert!(!value.is_empty());
        assert!(value.chars().count() <= 40);
        let keyed = from_template(
            template("font").expect("font template"),
            "0123456789abcdefabcd",
        );
        assert_eq!(keyed.source, "0123456789abcdefabcd");
    }

    #[test]
    fn long_text_is_shortened_with_an_ellipsis() {
        let long = "x".repeat(80);
        let short = trim_text(long, 10);
        assert_eq!(short.chars().count(), 10);
        assert!(short.ends_with('…'));
    }
}
