//! Data for the wallpaper library.  No AppKit here, so it runs anywhere.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use serde_json::{json, Value};
use uuid::Uuid;

pub const VIDEO_EXT: &[&str] = &["mp4", "mov", "m4v", "mpg", "mpeg", "avi"];
pub const WEB_EXT: &[&str] = &["webm", "html", "htm"];
pub const IMAGE_EXT: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "heic", "webp", "bmp", "tif", "tiff",
];

/// A new random id, in the same upper-case form the old library file used.
pub fn new_id() -> String {
    Uuid::new_v4().to_string().to_uppercase()
}

/// True when the file name has one of the extensions in `exts`.
pub fn has_ext(path: &str, exts: &[&str]) -> bool {
    Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| exts.iter().any(|ext| value.eq_ignore_ascii_case(ext)))
        .unwrap_or(false)
}

fn ipv4_public(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    if a == 0 || a == 10 || a == 127 || a >= 224 {
        return false;
    }
    if a == 100 && (b & 0xC0) == 64 {
        return false; // 100.64.0.0/10, shared address space
    }
    if a == 169 && b == 254 {
        return false; // 169.254.0.0/16, link-local
    }
    if a == 172 && (b & 0xF0) == 16 {
        return false; // 172.16.0.0/12
    }
    if a == 192 && b == 168 {
        return false; // 192.168.0.0/16
    }
    if a == 192 && b == 0 && (c == 0 || c == 2) {
        return false; // 192.0.0.0/24 and 192.0.2.0/24
    }
    if a == 198 && (b == 18 || b == 19) {
        return false; // 198.18.0.0/15, benchmark
    }
    if a == 198 && b == 51 && c == 100 {
        return false; // 198.51.100.0/24, documentation
    }
    if a == 203 && b == 0 && c == 113 {
        return false; // 203.0.113.0/24, documentation
    }
    true
}

fn ipv6_public(address: Ipv6Addr) -> bool {
    if let Some(mapped) = address.to_ipv4_mapped() {
        return ipv4_public(mapped);
    }
    let first = address.segments()[0];
    // ::/128 and ::1/128
    if address == Ipv6Addr::UNSPECIFIED || address == Ipv6Addr::LOCALHOST {
        return false;
    }
    if (first & 0xFE00) == 0xFC00 {
        return false; // fc00::/7, unique local
    }
    if (first & 0xFFC0) == 0xFE80 {
        return false; // fe80::/10, link-local
    }
    if (first & 0xFF00) == 0xFF00 {
        return false; // ff00::/8, multicast
    }
    if address.segments()[0] == 0x2001 && address.segments()[1] == 0x0DB8 {
        return false; // 2001:db8::/32, documentation
    }
    if first == 0x0100
        && address.segments()[1] == 0
        && address.segments()[2] == 0
        && address.segments()[3] == 0
    {
        return false; // 100::/64, discard
    }
    true
}

/// False for a local or private name, which a wallpaper must not load.
///
/// Brackets around an IPv6 address are removed first.  The same rule runs in
/// the app and in the screen saver.
pub fn public_host(hostname: &str) -> bool {
    let name = hostname.trim_start_matches('[').trim_end_matches(']');
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return false;
    }
    if matches!(name.as_str(), "localhost" | "0.0.0.0" | "::1" | "::") {
        return false;
    }
    if [".localhost", ".local", ".internal", ".home.arpa"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
    {
        return false;
    }
    // A name of digits and dots is a short form of an address: "127.1" and
    // "2130706433" both reach this Mac.  A real name has a letter in it.
    if name
        .chars()
        .all(|character| character.is_ascii_digit() || character == '.')
    {
        return false;
    }
    // Hex forms such as 0x7f000001 also reach this Mac.
    let hexish = name.chars().all(|character| {
        character.is_ascii_hexdigit() || character == '.' || character == 'x' || character == 'X'
    });
    let has_digit = name.chars().any(|character| character.is_ascii_digit());
    let has_x = name
        .chars()
        .any(|character| character == 'x' || character == 'X');
    if hexish && has_digit && has_x {
        return false;
    }
    match name.parse::<IpAddr>() {
        Err(_) => true, // a normal name; the network resolves it
        Ok(IpAddr::V4(address)) => ipv4_public(address),
        Ok(IpAddr::V6(address)) => ipv6_public(address),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WallpaperItem {
    pub id: String,
    pub name: String,
    pub kind: String,   // preset | video | web | image
    pub source: String, // file path, http(s) URL or preset id
    pub is_built_in: bool,
}

impl WallpaperItem {
    pub fn new(
        name: impl Into<String>,
        kind: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        Self {
            id: new_id(),
            name: name.into(),
            kind: kind.into(),
            source: source.into(),
            is_built_in: false,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "kind": self.kind,
            "source": self.source,
            "isBuiltIn": self.is_built_in,
        })
    }

    /// Read one row.  A wrong value must not become the text "None" on a card.
    pub fn from_json(row: &Value) -> Self {
        let name = row.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let kind = row.get("kind").and_then(Value::as_str).unwrap_or("");
        let source = row.get("source").and_then(Value::as_str).unwrap_or("");
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        Self {
            id: match id {
                Some(value) => value.to_uppercase(),
                None => new_id(),
            },
            name: if name.is_empty() {
                "Wallpaper".to_string()
            } else {
                name.to_string()
            },
            kind: if kind.is_empty() {
                "image".to_string()
            } else {
                kind.to_string()
            },
            source: source.to_string(),
            is_built_in: row
                .get("isBuiltIn")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    pub fn is_remote(&self) -> bool {
        let source = self.source.to_ascii_lowercase();
        source.starts_with("http://") || source.starts_with("https://")
    }

    pub fn symbol(&self) -> &'static str {
        match self.kind.as_str() {
            "preset" => "sparkles",
            "video" => "film",
            "web" => "globe",
            _ => "photo",
        }
    }
}

pub fn kind_for(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return "web";
    }
    if has_ext(path, VIDEO_EXT) {
        "video"
    } else if has_ext(path, WEB_EXT) {
        "web"
    } else if has_ext(path, IMAGE_EXT) {
        "image"
    } else {
        "web"
    }
}

pub const FIT_MODES: &[&str] = &["fill", "fit", "stretch"];
pub const FIT_LABELS: &[(&str, &str)] = &[("fill", "Fill"), ("fit", "Fit"), ("stretch", "Stretch")];

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub colors: &'static [u32],
    pub symbol: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "aurora",
        name: "Aurora",
        summary: "Slow northern lights over a dark sky.",
        colors: &[0x020B10, 0x0B4A3F, 0x38E0A8, 0x7B6BFF],
        symbol: "sparkles",
    },
    Preset {
        id: "starfield",
        name: "Starfield",
        summary: "Drifting stars in deep space.",
        colors: &[0x02030A, 0x111A36, 0x8FB6FF],
        symbol: "moon.stars",
    },
    Preset {
        id: "nebula",
        name: "Nebula",
        summary: "Colour clouds turning very slowly.",
        colors: &[0x06020E, 0x4B1B7A, 0xD14AFF, 0x2B7BFF],
        symbol: "cloud.moon",
    },
    Preset {
        id: "rain",
        name: "Rain",
        summary: "Fine rain on a dark window.",
        colors: &[0x05080C, 0x1C2A33, 0x9FC4D6],
        symbol: "cloud.rain",
    },
    Preset {
        id: "snow",
        name: "Snow",
        summary: "Light snow with a soft wind.",
        colors: &[0x0A1018, 0x2A3B4D, 0xE8F2FF],
        symbol: "snowflake",
    },
    Preset {
        id: "bokeh",
        name: "Bokeh",
        summary: "Warm out-of-focus light circles.",
        colors: &[0x0C0704, 0x4A2A12, 0xFFC46B, 0xFF7A5C],
        symbol: "circle.dotted",
    },
    Preset {
        id: "lava",
        name: "Lava",
        summary: "Slow glowing embers from below.",
        colors: &[0x0A0302, 0x4B1108, 0xFF6A1F, 0xFFCF6B],
        symbol: "flame",
    },
];

pub fn preset(preset_id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|row| row.id == preset_id)
}

pub fn preset_items() -> Vec<WallpaperItem> {
    PRESETS
        .iter()
        .map(|row| WallpaperItem {
            id: new_id(),
            name: row.name.to_string(),
            kind: "preset".to_string(),
            source: row.id.to_string(),
            is_built_in: true,
        })
        .collect()
}

/// An error with a message that can be shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserError(pub String);

impl fmt::Display for UserError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for UserError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_for_paths_and_urls() {
        assert_eq!(kind_for("a.MP4"), "video");
        assert_eq!(kind_for("a.html"), "web");
        assert_eq!(kind_for("a.webp"), "image");
        assert_eq!(kind_for("https://example.com"), "web");
        assert_eq!(kind_for("a.unknown"), "web");
    }

    #[test]
    fn presets_are_built_in() {
        let rows = preset_items();
        assert_eq!(rows.len(), 7);
        assert!(rows
            .iter()
            .all(|row| row.kind == "preset" && row.is_built_in));
    }

    #[test]
    fn wrong_values_do_not_become_none() {
        let item = WallpaperItem::from_json(&json!({"name": null, "kind": 5, "source": null}));
        assert_eq!(item.name, "Wallpaper");
        assert_eq!(item.kind, "image");
        assert_eq!(item.source, "");
    }

    #[test]
    fn local_and_private_hosts_are_refused() {
        for host in [
            "localhost",
            "0.0.0.0",
            "::1",
            "::",
            "router.local",
            "x.internal",
            "127.0.0.1",
            "127.1",
            "2130706433",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.5.5",
            "169.254.1.1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "fe80::1",
            "fc00::1",
            "ff02::1",
            "[::1]",
            "x.localhost",
            "",
        ] {
            assert!(!public_host(host), "{host} must be refused");
        }
        for host in ["example.com", "sub.example.com", "2606:4700:4700::1111"] {
            assert!(public_host(host), "{host} must be allowed");
        }
    }
}
