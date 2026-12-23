//! Keyboard shortcuts as text: `cmd+shift+t`, `ctrl+alt+space`, `f5`.
//!
//! One type serves both front ends. macOS turns a `Chord` into an AppKit key
//! equivalent and modifier mask; the terminal front end uses `label` for
//! display and `plain` as the canonical key stored in the settings file.

/// The key of a chord, with the few names that are not a single character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Space,
    Return,
    Tab,
    Escape,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Function(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub key: Key,
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
}

impl Chord {
    pub fn has_modifier(self) -> bool {
        self.command || self.shift || self.option || self.control
    }

    pub fn is_function_key(self) -> bool {
        matches!(self.key, Key::Function(_))
    }

    /// The AppKit key equivalent for this key (macOS).
    pub fn equivalent(self) -> String {
        match self.key {
            Key::Char(character) => character.to_string(),
            Key::Space => " ".to_string(),
            Key::Return => "\r".to_string(),
            Key::Tab => "\t".to_string(),
            Key::Escape => "\u{1b}".to_string(),
            Key::Delete => "\u{8}".to_string(),
            Key::Left => "\u{F702}".to_string(),
            Key::Right => "\u{F703}".to_string(),
            Key::Up => "\u{F700}".to_string(),
            Key::Down => "\u{F701}".to_string(),
            Key::Function(number) => char::from_u32(0xF704 + number as u32 - 1)
                .map(|character| character.to_string())
                .unwrap_or_default(),
        }
    }

    /// What a menu shows: ⌘⇧T.
    pub fn label(self) -> String {
        let mut text = String::new();
        if self.control {
            text.push('⌃');
        }
        if self.option {
            text.push('⌥');
        }
        if self.shift {
            text.push('⇧');
        }
        if self.command {
            text.push('⌘');
        }
        text.push_str(&match self.key {
            Key::Char(character) => character.to_uppercase().to_string(),
            Key::Space => "Space".to_string(),
            Key::Return => "Return".to_string(),
            Key::Tab => "Tab".to_string(),
            Key::Escape => "Esc".to_string(),
            Key::Delete => "Delete".to_string(),
            Key::Left => "←".to_string(),
            Key::Right => "→".to_string(),
            Key::Up => "↑".to_string(),
            Key::Down => "↓".to_string(),
            Key::Function(number) => format!("F{number}"),
        });
        text
    }

    /// The canonical spelling stored in the settings file: `cmd+shift+t`.
    pub fn plain(self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.command {
            parts.push("cmd".to_string());
        }
        if self.shift {
            parts.push("shift".to_string());
        }
        if self.option {
            parts.push("opt".to_string());
        }
        if self.control {
            parts.push("ctrl".to_string());
        }
        parts.push(match self.key {
            Key::Char(character) => character.to_ascii_lowercase().to_string(),
            Key::Space => "space".to_string(),
            Key::Return => "return".to_string(),
            Key::Tab => "tab".to_string(),
            Key::Escape => "esc".to_string(),
            Key::Delete => "delete".to_string(),
            Key::Left => "left".to_string(),
            Key::Right => "right".to_string(),
            Key::Up => "up".to_string(),
            Key::Down => "down".to_string(),
            Key::Function(number) => format!("f{number}"),
        });
        parts.join("+")
    }
}

/// Reads `cmd+shift+t`, `⌘⇧T`, and the aliases people actually type.
pub fn parse(text: &str) -> Result<Chord, String> {
    let mut chord = Chord {
        key: Key::Char(' '),
        command: false,
        shift: false,
        option: false,
        control: false,
    };
    let expanded = expand_symbols(text);
    let source = expanded.as_deref().unwrap_or(text);
    let mut key = None;
    for part in source
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "command" | "meta" | "super" | "win" | "⌘" => chord.command = true,
            "shift" | "⇧" => chord.shift = true,
            "opt" | "option" | "alt" | "⌥" => chord.option = true,
            "ctrl" | "control" | "⌃" => chord.control = true,
            _ => {
                if key.is_some() {
                    return Err(format!("`{text}` names more than one key"));
                }
                key = Some(parse_key(part)?);
            }
        }
    }
    match key {
        Some(key) => {
            chord.key = key;
            Ok(chord)
        }
        None => Err(format!("`{text}` needs a key, e.g. cmd+shift+t")),
    }
}

/// Turns the menu spelling `⌘⇧T` into `cmd+shift+t`; `None` when the text
/// already uses named modifiers.
fn expand_symbols(text: &str) -> Option<String> {
    if text.contains('+') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let name = match first {
            '⌃' => "ctrl",
            '⌥' => "opt",
            '⇧' => "shift",
            '⌘' => "cmd",
            _ => break,
        };
        parts.push(name);
        rest = &rest[first.len_utf8()..];
    }
    if parts.is_empty() || rest.is_empty() {
        return None;
    }
    parts.push(rest);
    Some(parts.join("+"))
}

fn parse_key(text: &str) -> Result<Key, String> {
    let lower = text.to_ascii_lowercase();
    let key = match lower.as_str() {
        "space" => Key::Space,
        "return" | "enter" => Key::Return,
        "tab" => Key::Tab,
        "escape" | "esc" => Key::Escape,
        "delete" | "backspace" => Key::Delete,
        "left" | "arrowleft" => Key::Left,
        "right" | "arrowright" => Key::Right,
        "up" | "arrowup" => Key::Up,
        "down" | "arrowdown" => Key::Down,
        _ => {
            if let Some(number) = lower
                .strip_prefix('f')
                .and_then(|rest| rest.parse::<u8>().ok())
            {
                if (1..=12).contains(&number) {
                    return Ok(Key::Function(number));
                }
            }
            let mut characters = text.chars();
            match (characters.next(), characters.next()) {
                (Some(character), None) => Key::Char(character.to_ascii_lowercase()),
                _ => return Err(format!("`{text}` is not a key I know")),
            }
        }
    };
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_usual_spellings() {
        let chord = parse("cmd+shift+t").unwrap();
        assert!(chord.command && chord.shift);
        assert_eq!(chord.key, Key::Char('t'));
        assert_eq!(chord.plain(), "cmd+shift+t");
        assert_eq!(chord.label(), "⇧⌘T");

        let chord = parse("Control+Alt+Space").unwrap();
        assert!(chord.control && chord.option);
        assert_eq!(chord.key, Key::Space);
        assert_eq!(chord.plain(), "opt+ctrl+space");

        assert_eq!(parse("f5").unwrap().key, Key::Function(5));
        assert_eq!(parse("alt+up").unwrap().key, Key::Up);
        assert_eq!(parse("⌘⇧T").unwrap().key, Key::Char('t'));
    }

    #[test]
    fn round_trips_through_plain() {
        for text in ["cmd+shift+t", "ctrl+opt+space", "cmd+return", "shift+f12"] {
            let chord = parse(text).unwrap();
            assert_eq!(parse(&chord.plain()).unwrap(), chord, "{text}");
        }
    }

    #[test]
    fn rejects_bad_chords() {
        assert!(parse("").is_err());
        assert!(parse("cmd+").is_err());
        assert!(parse("cmd+a+b").is_err());
        assert!(parse("cmd+notakey").is_err());
        assert!(!parse("t").unwrap().has_modifier());
    }

    #[test]
    fn appkit_equivalents() {
        assert_eq!(parse("cmd+k").unwrap().equivalent(), "k");
        assert_eq!(parse("cmd+return").unwrap().equivalent(), "\r");
        assert_eq!(parse("cmd+f1").unwrap().equivalent(), "\u{F704}");
    }
}
