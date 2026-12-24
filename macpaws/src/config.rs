//! Everything the bar can be told to do, and its saved defaults.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub const ALL: [Edge; 3] = [Edge::Bottom, Edge::Left, Edge::Right];

    pub fn index(self) -> usize {
        match self {
            Edge::Bottom => 0,
            Edge::Left => 1,
            Edge::Right => 2,
        }
    }

    pub fn from_index(index: usize) -> Edge {
        Edge::ALL.get(index).copied().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Background {
    Color,
    #[default]
    Gradient,
    Image,
    Video,
}

impl Background {
    pub const ALL: [Background; 4] = [
        Background::Color,
        Background::Gradient,
        Background::Image,
        Background::Video,
    ];

    pub fn index(self) -> usize {
        match self {
            Background::Color => 0,
            Background::Gradient => 1,
            Background::Image => 2,
            Background::Video => 3,
        }
    }

    pub fn from_index(index: usize) -> Background {
        Background::ALL.get(index).copied().unwrap_or_default()
    }
}

/// What happens to the Dock macOS would otherwise show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockMode {
    /// Auto-hide the system Dock while MacPaws runs, and put it back on quit.
    #[default]
    Hide,
    /// Auto-hide it from now on, even after MacPaws quits.
    AutoHide,
    /// Never touch it.
    Keep,
}

impl DockMode {
    pub const ALL: [DockMode; 3] = [DockMode::Hide, DockMode::AutoHide, DockMode::Keep];

    pub fn index(self) -> usize {
        match self {
            DockMode::Hide => 0,
            DockMode::AutoHide => 1,
            DockMode::Keep => 2,
        }
    }

    pub fn from_index(index: usize) -> DockMode {
        DockMode::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            DockMode::Hide => "Hide while MacPaws runs",
            DockMode::AutoHide => "Auto-hide it",
            DockMode::Keep => "Leave it alone",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    #[default]
    App,
    File,
    Folder,
    Url,
}

impl ItemKind {
    pub fn label(self) -> &'static str {
        match self {
            ItemKind::App => "App",
            ItemKind::File => "File",
            ItemKind::Folder => "Folder",
            ItemKind::Url => "Shortcut",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ItemAction {
    #[default]
    Open,
    Reveal,
}

impl ItemAction {
    pub const ALL: [ItemAction; 2] = [ItemAction::Open, ItemAction::Reveal];

    pub fn label(self) -> &'static str {
        match self {
            ItemAction::Open => "Open",
            ItemAction::Reveal => "Reveal in Finder",
        }
    }

    pub fn index(self) -> usize {
        match self {
            ItemAction::Open => 0,
            ItemAction::Reveal => 1,
        }
    }

    pub fn from_index(index: usize) -> ItemAction {
        ItemAction::ALL.get(index).copied().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: ItemKind,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_path: Option<String>,
    #[serde(default)]
    pub action: ItemAction,
}

impl Item {
    pub fn new(kind: ItemKind, value: impl Into<String>, title: impl Into<String>) -> Item {
        Item {
            id: next_id(),
            kind,
            value: value.into(),
            title: title.into(),
            icon_path: None,
            action: ItemAction::Open,
        }
    }

    /// The thing this item points at, as a string we can hand to AppKit.
    pub fn path(&self) -> Option<&str> {
        if self.value.is_empty() {
            None
        } else {
            Some(self.value.as_str())
        }
    }

    pub fn display_title(&self) -> String {
        if self.title.is_empty() {
            self.value.clone()
        } else {
            self.title.clone()
        }
    }
}

/// Where the command panel sits on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PanelPosition {
    Top,
    #[default]
    Center,
    Bottom,
}

impl PanelPosition {
    pub const ALL: [PanelPosition; 3] = [
        PanelPosition::Top,
        PanelPosition::Center,
        PanelPosition::Bottom,
    ];

    pub fn index(self) -> usize {
        match self {
            PanelPosition::Top => 0,
            PanelPosition::Center => 1,
            PanelPosition::Bottom => 2,
        }
    }

    pub fn from_index(index: usize) -> PanelPosition {
        PanelPosition::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            PanelPosition::Top => "Top",
            PanelPosition::Center => "Center",
            PanelPosition::Bottom => "Bottom",
        }
    }
}

/// What the panel is drawn on: the bar's own background, or one flat colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PanelTheme {
    #[default]
    Bar,
    Solid,
}

impl PanelTheme {
    pub const ALL: [PanelTheme; 2] = [PanelTheme::Bar, PanelTheme::Solid];

    pub fn index(self) -> usize {
        match self {
            PanelTheme::Bar => 0,
            PanelTheme::Solid => 1,
        }
    }

    pub fn from_index(index: usize) -> PanelTheme {
        PanelTheme::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            PanelTheme::Bar => "Bar background",
            PanelTheme::Solid => "One colour",
        }
    }
}

/// A key the user gave a command: `cmd+shift+t` → `timer 25m Focus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Shortcut {
    #[serde(default)]
    pub keys: String,
    #[serde(default)]
    pub command: String,
    /// Optional menu title; empty means "show the command".
    #[serde(default)]
    pub title: String,
}

/// A short name the user gave a whole command: `morning` → `timer 25m Focus | notify done`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Alias {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub command: String,
}

/// What a widget shows. The value kinds read a live value on a timer; a
/// `Button` shows its title and runs its command when clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WidgetKind {
    /// A button that runs a Barscript line when it is clicked.
    #[default]
    Button,
    Clock,
    Date,
    Battery,
    Ip,
    Disk,
    Memory,
    Uptime,
    Weather,
    /// The output of a shell command.
    Shell,
    /// The newest font traced from a wallpaper by LiveMac.
    Font,
    /// An unrecognised kind from an older config file; kept so old configs
    /// still load and render as a plain button.
    #[serde(other)]
    Unknown,
}

impl WidgetKind {
    /// How the kind is spelled in a command.
    pub fn name(self) -> &'static str {
        match self {
            WidgetKind::Button => "button",
            WidgetKind::Clock => "clock",
            WidgetKind::Date => "date",
            WidgetKind::Battery => "battery",
            WidgetKind::Ip => "ip",
            WidgetKind::Disk => "disk",
            WidgetKind::Memory => "memory",
            WidgetKind::Uptime => "uptime",
            WidgetKind::Weather => "weather",
            WidgetKind::Shell => "shell",
            WidgetKind::Font => "font",
            WidgetKind::Unknown => "unknown",
        }
    }

    /// Seconds between two reads of the live value. A button never refreshes.
    pub fn refresh_seconds(self) -> u64 {
        match self {
            WidgetKind::Button | WidgetKind::Unknown => 0,
            WidgetKind::Clock => 5,
            WidgetKind::Weather => 300,
            WidgetKind::Font => 60,
            _ => 30,
        }
    }

    /// True when the text comes from the machine, not from the config.
    pub fn is_live(self) -> bool {
        !matches!(self, WidgetKind::Button | WidgetKind::Unknown)
    }
}

/// One custom widget or button on the bar. Every part is the user's: the kind,
/// the title, what it reads, what a click runs, and its tint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Widget {
    pub id: String,
    pub title: String,
    pub kind: WidgetKind,
    /// The kind's input: a shell command or a city.
    pub source: String,
    /// The Barscript line a click runs; empty means the widget is read-only.
    pub command: String,
    pub color: String,
}

impl Default for Widget {
    fn default() -> Self {
        Widget {
            id: next_id(),
            title: String::new(),
            kind: WidgetKind::Button,
            source: String::new(),
            command: String::new(),
            color: "#FFFFFF".into(),
        }
    }
}

impl Widget {
    /// The name shown when the widget has no live text yet.
    pub fn label(&self) -> String {
        if self.title.trim().is_empty() {
            self.kind.name().to_string()
        } else {
            self.title.clone()
        }
    }
}

/// An extra dock: where it sits, what it holds, and how it looks. The main bar
/// is dock zero and keeps the top-level settings; these are the others, so a
/// screen edge can carry a second, differently laid out dock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Dock {
    pub name: String,
    pub edge: Edge,
    pub items: Vec<Item>,
    /// Keys that show and hide this dock, e.g. `cmd+shift+1`.
    pub shortcut: String,
    pub visible: bool,
    pub height: f64,
    pub width_fraction: f64,
    pub item_size: f64,
    pub item_spacing: f64,
    pub corner_radius: f64,
    pub margin: f64,

    // The same appearance settings the main bar has, so a dock can look like
    // the bar or like something else entirely.
    pub background: Background,
    pub color_hex: String,
    pub gradient_start: String,
    pub gradient_end: String,
    pub gradient_angle: f64,
    pub opacity: f64,
    pub show_labels: bool,
    pub label_size: f64,
    pub glow: bool,
    pub glow_strength: f64,
    pub border: bool,
}

impl Default for Dock {
    fn default() -> Self {
        Dock {
            name: String::new(),
            edge: Edge::Bottom,
            items: Vec::new(),
            shortcut: String::new(),
            visible: true,
            height: 64.0,
            width_fraction: 0.4,
            item_size: 40.0,
            item_spacing: 10.0,
            corner_radius: 20.0,
            margin: 18.0,
            background: Background::Gradient,
            color_hex: "#15151C".into(),
            gradient_start: "#33205C".into(),
            gradient_end: "#0B1220".into(),
            gradient_angle: 120.0,
            opacity: 0.95,
            show_labels: false,
            label_size: 9.0,
            glow: true,
            glow_strength: 1.0,
            border: true,
        }
    }
}

impl Dock {
    pub fn new(name: impl Into<String>, edge: Edge) -> Dock {
        Dock {
            name: name.into(),
            edge,
            ..Dock::default()
        }
    }

    /// Keeps hand-edited values usable: a name, a size and a place on screen.
    pub fn tidy(&mut self) {
        self.name = self.name.trim().to_string();
        self.shortcut = self.shortcut.trim().to_string();
        self.height = sane(self.height, 40.0, 200.0, 64.0);
        self.width_fraction = sane(self.width_fraction, 0.1, 1.0, 0.4);
        self.item_size = sane(self.item_size, 16.0, 96.0, 40.0);
        self.item_spacing = sane(self.item_spacing, 0.0, 40.0, 10.0);
        self.corner_radius = sane(self.corner_radius, 0.0, 40.0, 20.0);
        self.margin = sane(self.margin, 0.0, 120.0, 18.0);
        self.opacity = sane(self.opacity, 0.0, 1.0, 0.95);
        self.gradient_angle = sane(self.gradient_angle, -360.0, 360.0, 120.0);
        self.label_size = sane(self.label_size, 6.0, 20.0, 9.0);
        self.glow_strength = sane(self.glow_strength, 0.0, 3.0, 1.0);
    }

    /// Sets one layout value from a finite number, clamped to the same range
    /// `tidy` uses. Returns the stored value, or `None` for an unknown key.
    pub fn set_layout(&mut self, key: &str, value: f64) -> Option<f64> {
        let (field, low, high) = match key {
            "height" => (&mut self.height, 40.0, 200.0),
            "width" => (&mut self.width_fraction, 0.1, 1.0),
            "item" => (&mut self.item_size, 16.0, 96.0),
            "spacing" => (&mut self.item_spacing, 0.0, 40.0),
            "corner" => (&mut self.corner_radius, 0.0, 40.0),
            "margin" => (&mut self.margin, 0.0, 120.0),
            _ => return None,
        };
        *field = sane(value, low, high, *field);
        Some(*field)
    }

    /// Sets one numeric style value, clamped like `tidy`. Returns the stored
    /// value, or `None` for a key that is not a number.
    pub fn set_style_number(&mut self, key: &str, value: f64) -> Option<f64> {
        let (field, low, high) = match key {
            "angle" => (&mut self.gradient_angle, -360.0, 360.0),
            "opacity" => (&mut self.opacity, 0.0, 1.0),
            "labelsize" => (&mut self.label_size, 6.0, 20.0),
            "glowstrength" => (&mut self.glow_strength, 0.0, 3.0),
            _ => return None,
        };
        *field = sane(value, low, high, *field);
        Some(*field)
    }

    /// The dock's size on screen, from the screen's usable width and height.
    pub fn size(&self, screen: (f64, f64)) -> (f64, f64) {
        match self.edge {
            Edge::Bottom => (screen.0 * self.width_fraction, self.height),
            Edge::Left | Edge::Right => (self.height, screen.1 * self.width_fraction),
        }
    }
}

fn sane(value: f64, low: f64, high: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

/// A Barscript variable (name=value), kept in the config so chains can share state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Variable {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: String,
}

impl Shortcut {
    pub fn menu_title(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.clone();
        }
        if self.command.chars().count() <= 44 {
            return self.command.clone();
        }
        let mut text: String = self.command.chars().take(43).collect();
        text.push('…');
        text
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// Schema version of this config file; used for migrations.
    #[serde(default)]
    pub schema_version: u32,
    pub items: Vec<Item>,
    pub background: Background,
    pub color_hex: String,
    pub gradient_start: String,
    pub gradient_end: String,
    pub gradient_angle: f64,
    pub opacity: f64,
    pub media_path: String,
    pub bar_height: f64,
    pub width_fraction: f64,
    pub corner_radius: f64,
    pub item_size: f64,
    pub item_spacing: f64,
    pub margin: f64,
    pub edge: Edge,
    pub show_running: bool,
    pub show_labels: bool,
    pub label_size: f64,
    pub animations: bool,
    pub auto_hide: bool,
    pub hide_delay: f64,
    pub follow_pointer: bool,
    pub glow: bool,
    pub glow_strength: f64,
    pub border: bool,
    pub separator: bool,
    /// The command button at the end of the bar.
    pub command_button: bool,

    // The command panel — every part of it is a setting.
    pub panel_title: String,
    pub panel_prompt: String,
    pub panel_width: f64,
    pub panel_height: f64,
    pub panel_font: f64,
    pub panel_corner: f64,
    pub panel_opacity: f64,
    pub panel_position: PanelPosition,
    pub panel_theme: PanelTheme,
    pub panel_color: String,
    pub panel_chips: bool,
    pub shortcuts: Vec<Shortcut>,
    /// Short names the user gave whole commands.
    #[serde(default)]
    pub aliases: Vec<Alias>,
    /// Barscript variables.
    #[serde(default)]
    pub variables: Vec<Variable>,
    /// Custom widgets and buttons, drawn at the end of the bar.
    #[serde(default)]
    pub widgets: Vec<Widget>,
    /// Extra docks, each with its own edge, layout and key.
    #[serde(default)]
    pub docks: Vec<Dock>,

    pub accent_hex: String,
    pub hover_opacity: f64,
    pub dock: DockMode,
    pub intro_shown: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            schema_version: Config::CURRENT_SCHEMA_VERSION,
            items: Vec::new(),
            background: Background::Gradient,
            color_hex: "#15151C".into(),
            gradient_start: "#33205C".into(),
            gradient_end: "#0B1220".into(),
            gradient_angle: 120.0,
            opacity: 0.95,
            media_path: String::new(),
            bar_height: 68.0,
            width_fraction: 0.56,
            corner_radius: 22.0,
            item_size: 42.0,
            item_spacing: 10.0,
            margin: 20.0,
            edge: Edge::Bottom,
            show_running: true,
            show_labels: false,
            label_size: 9.0,
            animations: true,
            auto_hide: false,
            hide_delay: 0.25,
            follow_pointer: true,
            glow: true,
            glow_strength: 1.0,
            border: true,
            separator: true,
            command_button: true,
            panel_title: "Commands".into(),
            panel_prompt: "›".into(),
            panel_width: 560.0,
            panel_height: 474.0,
            panel_font: 11.5,
            panel_corner: 14.0,
            panel_opacity: 1.0,
            panel_position: PanelPosition::Center,
            panel_theme: PanelTheme::Bar,
            panel_color: "#0B0B10".into(),
            panel_chips: true,
            shortcuts: Vec::new(),
            aliases: Vec::new(),
            variables: Vec::new(),
            widgets: Vec::new(),
            docks: Vec::new(),
            accent_hex: "#FFFFFF".into(),
            hover_opacity: 0.16,
            dock: DockMode::Hide,
            intro_shown: false,
        }
    }
}

impl Config {
    /// Current schema version written by this build.
    pub const CURRENT_SCHEMA_VERSION: u32 = 1;

    /// Upgrade an older (or unversioned) config in place. Serde defaults have
    /// already filled any missing field, so v0 (legacy) -> v1 is just a
    /// version bump; future versions add their transforms here.
    pub fn migrate(&mut self) {
        if self.schema_version < Self::CURRENT_SCHEMA_VERSION {
            self.schema_version = Self::CURRENT_SCHEMA_VERSION;
        }
        // Keep hand-edited or very old values inside a sane range.
        if !self.opacity.is_finite() {
            self.opacity = Config::default().opacity;
        } else {
            self.opacity = self.opacity.clamp(0.0, 1.0);
        }
        if !self.hover_opacity.is_finite() {
            self.hover_opacity = Config::default().hover_opacity;
        } else {
            self.hover_opacity = self.hover_opacity.clamp(0.0, 1.0);
        }
        // Main bar geometry: a hand-edited or imported file must not be able to
        // give the bar a negative or enormous size.
        self.bar_height = sane(self.bar_height, 40.0, 200.0, 68.0);
        self.width_fraction = sane(self.width_fraction, 0.1, 1.0, 0.56);
        self.corner_radius = sane(self.corner_radius, 0.0, 40.0, 22.0);
        self.item_size = sane(self.item_size, 16.0, 96.0, 42.0);
        self.item_spacing = sane(self.item_spacing, 0.0, 40.0, 10.0);
        self.margin = sane(self.margin, 0.0, 200.0, 20.0);
        self.gradient_angle = sane(self.gradient_angle, -360.0, 360.0, 120.0);
        self.glow_strength = sane(self.glow_strength, 0.0, 3.0, 1.0);
        self.label_size = sane(self.label_size, 6.0, 20.0, 9.0);
        self.hide_delay = sane(self.hide_delay, 0.0, 10.0, 0.25);
        // A dock with no name cannot be addressed by a command, so name it.
        for (index, dock) in self.docks.iter_mut().enumerate() {
            dock.tidy();
            if dock.name.is_empty() {
                dock.name = format!("dock{}", index + 1);
            }
        }
    }

    /// The index of the extra dock with this name.
    pub fn dock_index(&self, name: &str) -> Option<usize> {
        self.docks
            .iter()
            .position(|dock| dock.name.eq_ignore_ascii_case(name))
    }

    /// The panel's size, kept inside what a screen can usefully show.
    pub fn panel_size(&self) -> (f64, f64) {
        let width = if self.panel_width.is_finite() {
            self.panel_width.clamp(360.0, 900.0)
        } else {
            560.0
        };
        let height = if self.panel_height.is_finite() {
            self.panel_height.clamp(300.0, 820.0)
        } else {
            474.0
        };
        (width, height)
    }

    pub fn panel_font_size(&self) -> f64 {
        if self.panel_font.is_finite() {
            self.panel_font.clamp(9.0, 18.0)
        } else {
            11.5
        }
    }

    pub fn panel_corner_radius(&self) -> f64 {
        if self.panel_corner.is_finite() {
            self.panel_corner.clamp(0.0, 30.0)
        } else {
            14.0
        }
    }

    pub fn panel_alpha(&self) -> f64 {
        if self.panel_opacity.is_finite() {
            self.panel_opacity.clamp(0.4, 1.0)
        } else {
            1.0
        }
    }

    /// One line about the panel, for the terminal front end.
    #[cfg(not(target_os = "macos"))]
    pub fn panel_summary(&self) -> String {
        let (width, height) = self.panel_size();
        format!(
            "{width:.0}×{height:.0} panel · {} · {} key(s)",
            self.panel_theme.label().to_ascii_lowercase(),
            self.shortcuts.len()
        )
    }

    /// How many icons fit beside each other along the bar's long edge.
    pub fn fitted_item_size(&self, length: f64, count: usize) -> f64 {
        if count == 0 {
            return self.item_size;
        }
        let available = length - 32.0;
        let spacing = self.item_spacing * (count.saturating_sub(1)) as f64;
        let per_item = (available - spacing) / count as f64;
        self.item_size.min((per_item - 8.0).max(20.0))
    }
}

fn next_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    format!("{nanos:x}-{:x}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

pub struct Preset {
    pub title: &'static str,
    pub detail: &'static str,
    pub apply: fn(&mut Config),
}

pub const PRESETS: [Preset; 4] = [
    Preset {
        title: "Midnight",
        detail: "Deep indigo glass",
        apply: |c| {
            c.background = Background::Gradient;
            c.gradient_start = "#33205C".into();
            c.gradient_end = "#0B1220".into();
            c.color_hex = "#15151C".into();
            c.opacity = 0.95;
        },
    },
    Preset {
        title: "Graphite",
        detail: "Quiet, flat, fast",
        apply: |c| {
            c.background = Background::Color;
            c.color_hex = "#141418".into();
            c.opacity = 0.9;
        },
    },
    Preset {
        title: "Aurora",
        detail: "Teal into violet",
        apply: |c| {
            c.background = Background::Gradient;
            c.gradient_start = "#0F766E".into();
            c.gradient_end = "#312E81".into();
            c.gradient_angle = 150.0;
            c.opacity = 0.92;
            c.accent_hex = "#2DD4BF".into();
        },
    },
    Preset {
        title: "Ember",
        detail: "Warm amber dusk",
        apply: |c| {
            c.background = Background::Gradient;
            c.gradient_start = "#7C2D12".into();
            c.gradient_end = "#18181B".into();
            c.gradient_angle = 90.0;
            c.opacity = 0.95;
            c.accent_hex = "#FB923C".into();
        },
    },
];
