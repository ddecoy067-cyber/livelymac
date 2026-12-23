# MacPaws

![MacPaws logo](../assets/macpaws-logo.jpg)

A lightweight, customisable floating task bar for macOS, written in Rust and
drawn directly with AppKit. No SwiftUI, no webview, no helper process — one
Rust binary.

The command panel, the language, the timers, the settings file and the keyboard
shortcuts also build and run on Linux, as a terminal panel (see *Linux*).

- One process. No helper daemons, no XPC services, no webview, no SwiftUI.
- Rust only — no C, C++, Objective-C or Swift source.
- One borderless panel for the bar, one normal window for settings.
- Idle cost is two small timers: an optional 8 Hz auto-hide/follow tick, plus
  a 1 s `stat` that picks up hand edits to `config.json`.
- All state is a single small JSON file.

## Features

**The bar**

- Sits on the bottom, left or right edge of the screen, above normal windows and
  on every Space, including full-screen Spaces.
- Length, height, margin, corner radius, item size and item spacing are all
  adjustable; icons shrink automatically to fit when space runs short.
- Optional glow (soft shadow behind the bar) and a fade animation for
  auto-hide.
- One accent colour drives the running dot, the separator, hover tint and
  labels; the hover tint strength and the hairline border are separate settings.
- Optional labels under the icons, with a label size setting.
- 26 pt of transparent padding around the bar: clicks in that padding go
  straight to whatever is behind it, so the bar never blocks the desktop.
- A one-point separator between pinned items and running apps.

**Backgrounds**

- Flat colour, linear gradient (start, end, angle), a still image, a video or an
  animated GIF.
- Still images are aspect-filled and cached, videos loop muted through
  `AVQueuePlayer` + `AVPlayerLooper` and keep playing while Windows are opened.
- Opacity applies to every background style.

**What you can pin**

- Apps, files, folders and links.
- Reorder with the arrow buttons in settings, remove with the cross button, and
  give any item a custom icon image.
- Files and folders can open or reveal in Finder.
- Right-click an item on the bar to open, reveal, set its icon or remove it.
- Right-click the bar for settings, show/hide, pin an app and auto-hide.

**Running apps**

- Apps that are open appear after your pinned items and are sorted by name.
- Click to switch to the app; right-click to pin it or quit it.
- Apps pinned already are not repeated.

**Auto-hide**

- Fades the bar out after a configurable delay (0–2 s), and brings it back as
  soon as the pointer comes near it.
- "Show the bar" forces it visible for 2.5 seconds.
- Without animation the fade is instant; the fade step is 0.16 alpha per tick.

**System integration**

- Follows the pointer across displays when more than one screen is attached.
- "Open at login" writes a per-user LaunchAgent (no privileged helper, no
  `SMAppService`).
- The system Dock can be hidden for as long as the bar runs (the default), so
  the two never sit on top of each other. MacPaws changes the same `autohide`
  setting System Settings changes and restores the previous value on quit —
  from the menu, ⌘Q, Ctrl-C or SIGTERM; it never patches system files or asks
  for extra permissions. If the app is force-killed (SIGKILL) the Dock stays
  hidden only until the next launch (or `macpaws --restore-dock`), which
  detects the stale borrow and restores it.
- Three Dock modes: hide while MacPaws runs, auto-hide it permanently, or leave
  it completely alone.

**Extra docks**

- Besides the main bar, any number of extra docks can sit on the bottom, left or
  right edge. Each has its own items, size, spacing, corner radius, margin and
  key, so one edge can carry a work dock and another a media dock.
- `docks add left Work` creates one, `docks pin Work app /Applications/Safari.app`
  fills it, `docks layout Work height 80` and `docks shortcut Work cmd+shift+1`
  shape it, and `docks show|hide|remove` manage it. `docks` lists them.
- `docks edge Work bottom` moves a dock to another edge and keeps its items,
  layout and style, so the same dock can be tried on each side.
- Each dock has the bar's appearance settings: `docks style Work background
  gradient`, `color`, `start`, `end`, `angle`, `opacity`, `labels`, `labelSize`,
  `glow`, `glowStrength` and `border`. Labels show on bottom docks, where there
  is room under the icons; image and video backgrounds fall back to the
  gradient.
- A dock with a key gets its own entry in the Actions menu, so the key shows and
  hides that dock without touching the others.

**Settings**

- A normal, resizable window with an intro on first launch.
- Live preview of the background, four one-click presets (Midnight, Graphite,
  Aurora, Ember) and every option grouped into Background, Bar, Items,
  Behaviour and About.
- Around 30 live controls: background type and colours, gradient angle, opacity,
  edge, height, length, corner radius, item size and spacing, margin, glow and
  its strength, hairline border, separator, accent colour, hover tint, labels
  and their size, animations, auto-hide and delay, pointer following, running
  apps, the Dock mode, per-item action and custom icon, and reset/replay.
- Every control applies immediately; dragging a slider repaints without
  rebuilding the bar.

**The command panel**

- The last cell of the bar is a small terminal button. It opens a console that
  floats over the desktop: one line to type in, one output box, and a grid of
  snippets.
- Everything it does is a line of **Barscript** (see below), not a hand-wired
  button: timers, Calendar, Spotify and Music, opening apps, web search, notes,
  screenshots, locking the screen, keeping the Mac awake, shell commands and
  your own Apple Shortcuts.
- 27 prebuilt snippets run with one click; the ones with `<placeholders>` fill
  the line in instead, so you can edit before pressing Return.
- As a command name is typed, a popover ranks matching commands and aliases
  with the same fuzzy matcher `palette` uses: ↑/↓ picks, Tab fills the line in,
  Return runs the highlighted command. It goes away once the line has a space.
- `help` inside the panel lists all 76 commands with their exact syntax, and
  `help timer` explains one of them.
- Every part of the panel is a setting: width, height, type size, corner radius,
  opacity, where on the screen it opens, the background (the bar's own or one
  colour), its tint, whether the snippets show, and the title and prompt. Each
  control in Settings › Commands applies as you move it.
- `bind cmd+shift+t timer 25m Focus` gives any command a key. The keys appear in
  an **Actions** menu, work as soon as they are typed, and are listed by `binds`.
- Escape closes it.
- Also reachable from ⌘K in the menu bar, the bar's right-click menu, and the
  Settings window. Its button can be switched off in Behaviour.

## Widgets and buttons

A widget is a small rounded button at the right end of the bar, just before the
terminal button. Its kind says what it shows, and its `command` is a Barscript
line, so a click can do anything the language can do.

Start from one of the prebuilt kinds:

```text
widget add clock            # the time
widget add battery          # charge and power source
widget add weather London   # the city becomes the title
widget add shell "date +%F" # any shell command's output
widget add lock             # a button that locks the screen
widget add screenshot       # a button that takes a screenshot
widget add music            # a button that skips to the next track
widget add focus            # a button that starts a 25 minute timer
```

Or write a button outright, with any title and any line:

```text
widget button "Publish" "run npm publish | notify done"
widget button "Notes" notes
```

`widgets` lists what is on the bar, with its live value and what a click runs;
`widget remove 2` takes one off. The list of prebuilt kinds is in
`src/widgets.rs` (`TEMPLATES`), and adding one there is a few lines.

Values come from the machine: the clock, the battery, the weather and the shell
run on a worker thread that fills a small cache, and the bar only copies from
that cache while it draws. A slow weather request delays its own value, never a
frame.

On Linux the bar does not exist, so widgets can be created and listed but not
drawn.

## How it works

### One process, two windows

`main.rs` sets up `NSApplication`, the app menu (Quit, Edit, Window menus plus a
"Task Bar" menu) and an `NSApplicationDelegate`. The delegate starts the bar and
observes workspace notifications.

The bar is an `NSPanel` created with:

| Property | Value | Why |
| --- | --- | --- |
| Style | borderless + non-activating | never steals focus from the app you clicked |
| Level | `NSStatusWindowLevel` | floats above normal windows |
| Collection behaviour | all Spaces, stationary, full-screen auxiliary, ignored by ⌘` | lives on every desktop |
| Shadow / background | off / clear | the bar draws its own shadow and shape |

Settings is an ordinary `NSWindow` that can be resized (minimum 720 × 520).

### Drawing

`BarView.drawRect` paints in this order:

1. **Glow** — an `NSShadow` blur behind a rounded rect, if enabled.
2. **Background** — `paint_background` clips to the corner radius, then fills
   with a colour, `NSGradient`, or a still image (aspect-filled over a 30 %
   black plate). Video paints black here; the movie layer sits above it.
3. **Media subview** — for video/GIF only. Created once per background and kept
   across reloads, so the clip does not restart when you open an app.
4. **Items** — one small `NSView` per pinned or running app, each drawing its own
   hover highlight and running dot.
5. **Border overlay** — a separate view drawing the 1 pt ring, filled with a
   vertical white gradient (0.32 → 0.05) so it stays visible over video.
6. **Separator / empty hint** — drawn as views for the same reason.

The bar is laid out as a fraction of the screen's visible frame (default 56 %,
clamped to 280 pt and the screen size), with item size chosen by
`fitted_item_size`: `min(itemSize, max(20, (length − 32 − spacing) / count − 8))`.

### Click-through

`BarView.hitTest:` converts the point to local coordinates and returns `nil`
outside the bar rect, so the transparent padding lets clicks through. While
auto-hide has faded the bar out it refuses hits unless the pointer is near it or
a forced show is active. `acceptsFirstMouse:` lets the first click act
immediately.

### Auto-hide state machine

A repeating `NSTimer` (0.12 s, 0.06 s tolerance) only exists when it is needed:
auto-hide is on, or the pointer should follow across multiple displays. Each
tick:

- moves the panel to the screen under the pointer when following;
- checks whether the pointer is within 28 pt of the panel;
- starts a leave timestamp on exit and hides once the configured delay passed;
- steps the panel's alpha by 0.16 toward 0 or 1 (or jumps when animations are
  off).

Reloading `config.json` runs on a separate 1 s timer (0.5 s tolerance), so hand
edits still take effect when the auto-hide tick does not exist.

### Colour resolution

Every colour the bar draws — background stops, the border gradient, hover
highlights, the running dot — is resolved through `util::color`, which uses the
shared `color::rgba` parser (`#RGB`, `#RRGGBB` or `#RRGGBBAA`, the hash
optional) and builds the `NSColor`. That parser is the only hex parser in the
project: the terminal panel calls the same function, and its tests run on every
platform.

### Settings window

Every control is placed by hand. Width is read from the live view, and the
window's `layout` repositions the panel popup and scroll view as it resizes.
Views are re-flowed **once, when the drag ends** (`viewDidEndLiveResize`), not on
every resize step, so dragging stays smooth.

### Persistence

State lives in `~/Library/Application Support/MacPaws/config.json` (set
`TASKBAR_CONFIG_DIR` to move the whole settings directory somewhere else; the
tests use a temporary one so they never touch a real install):

- Every change updates an in-memory `Config` under a `Mutex`.
- Writes go to a background thread that waits 250 ms and keeps only the newest
  snapshot, so dragging a slider never blocks the main thread on disk I/O.
- A save is atomic: the new file is written to a temporary file beside it,
  flushed, then renamed over `config.json`, so a crash mid-write leaves the
  previous config intact instead of a truncated one. Each write uses its own
  temporary name, so two writers cannot share one. `restore` writes the same
  way.
- A queued save is dropped if `config.json` changed on disk while it waited, or
  if a reload replaced its state in the meantime, so the 250 ms debounce can
  never write over a hand edit.
- `reload` and `restore` drop the undo snapshot along with the in-memory state,
  so `undo` can never write an older config over a file you just edited by hand.
- On quit, `applicationWillTerminate:` flushes the last state synchronously.
- Missing fields fall back to defaults (`#[serde(default)]`), so hand-edited and
  older files keep working.
- On first run without a config file, the app starts from built-in defaults.
  (The old SwiftUI build's `UserDefaults` import has been removed along with
  the Swift source.)

### Runtime work avoidance

- Workspace notifications fire on launch, terminate **and activation**. A
  signature of `(pid, name)` is compared first, so switching apps does not rebuild
  the bar; only a real change to the running set does.
- Icons passed to views are cached by path (bounded caches), as are bundle
  identifiers, the generic fallback icon and the current still background.
- Hot paths (drawing, hit-testing, the tick) read the config through a borrow
  (`store::with_config`) instead of cloning it; the hit test runs on every mouse
  move over the panel.
- Slider drags call `bar::refresh()` (re-layout + repaint) instead of
  `bar::reload()` (tear down and rebuild every item view). Only the label-size
  slider rebuilds.
- `layout_panel` skips `setFrame:` when the frame is unchanged.

## Performance and footprint

The release profile uses `opt-level = 3`, fat LTO, one codegen unit, `panic =
"abort"` and symbol stripping. Expected footprint is a single process of a few
megabytes plus AppKit/AVFoundation, which are already mapped by the system; the
binary itself is on the order of a megabyte.

Runtime cost is driven by events, not a loop: drawing happens on invalidation,
the only timer is the optional 0.12 s auto-hide/follow tick, and file writes are
batched off the main thread.

Colour strings are parsed on demand in `util::color`; that step is a few string
operations, and AppKit's colour creation and drawing dominate a frame. No
end-to-end profiling was possible (see *Verification status*).

## Requirements and build

macOS 13 or later. Everything else comes from one file:

```sh
cd rust
brew bundle --file=requirements.txt    # cargo, rustc, rustfmt, clippy
./scripts/make-app.sh                 # release build + MacPaws.app bundle
open MacPaws.app
```

`requirements.txt` is a Brewfile, so `brew bundle` is the whole install step and
is safe to re-run: it installs what is missing and skips the rest. It lists one
package, `rust`, because Homebrew's `rust` formula already includes cargo,
rustc, clippy and rustfmt. `codesign` and the macOS SDK are Apple's, not
Homebrew's; run `xcode-select --install` once if `xcode-select -p` prints
nothing.

The repo pins the toolchain in `rust-toolchain.toml`: Rust 1.100.1, with
`rustfmt`, `clippy` and the `aarch64-apple-darwin` target. A plain `cargo
build` therefore uses that version, not whatever `brew` installed — `rustup`
downloads 1.100.1 on the first cargo command in `rust/` and caches it. To check
which version is active, run `rustup show` inside `rust/`. CI uses the same
file, so your machine and CI compile with the same tools.

The script builds, copies the binary and `Info.plist` into `MacPaws.app`,
ad-hoc signs it and prints the path. Sign with a Developer ID for distribution.

Quick run without a bundle:

```sh
cargo run
```

On Linux there is nothing extra to install and no bundle: `cargo build --release`
produces one binary with no GTK, Qt or X11 dependency. See *Linux* for how to run
it and how the commands map to freedesktop tools.

Without a bundle macOS sees the app as `macpaws`, and the login item would point
at the debug binary; use the bundle for anything you keep.

## Continuous integration

`.github/workflows/ci.yml` runs on every push, on every pull request, and by
hand from the Actions tab. It has one job on GitHub's `ubuntu-latest` runner,
and every step runs in `rust/`:

1. `cargo fmt --check` — fails if the code is not formatted.
2. `cargo clippy --all-targets -- -D warnings` — lints the tests too, and any
   warning fails the job.
3. `cargo test` — the same 61 tests you run locally.
4. `cargo check --target aarch64-apple-darwin` — type-checks the macOS half on
   Linux, so code that only compiles against AppKit is still checked.

The job reads `rust-toolchain.toml`, so it uses the same Rust 1.100.1, rustfmt
and clippy as your machine, and installs the `aarch64-apple-darwin` target from
it. It then caches `~/.cargo/registry`, `~/.cargo/git` and `rust/target`, keyed
on `rust/Cargo.lock`, so a push that does not change dependencies starts
faster.

The job asks for read access to the repository only (`permissions: contents:
read`). Both actions are pinned to a commit SHA, with the tag in a comment
(`checkout` v4.4.0, `cache` v4.3.0), so a moved tag cannot change the code that
runs. Update the SHA and the comment together.

A red job means one of the four steps failed; the log names the step and the
first error. The macOS step is a type check only: it does not run the AppKit
code (see *Verification status*). Nothing in the workflow builds or signs a bundle; use `./scripts/make-app.sh` on a Mac for that.

Dependency audit (optional, needs network): `cargo audit` checks `Cargo.lock`
against the RustSec advisory database. It is not part of CI because it needs
network access; run it locally after `cargo install cargo-audit`.

## Configuration reference

All keys are optional; the value shown is the default.

| Key | Default | Meaning |
| --- | --- | --- |
| `items` | `[]` | Pinned items: `id`, `kind` (`app`, `file`, `folder`, `url`), `value`, `title`, optional `icon_path`, `action` (`open`, `reveal`) |
| `background` | `gradient` | `color`, `gradient`, `image`, `video` |
| `colorHex` | `#15151C` | Flat colour |
| `gradientStart` / `gradientEnd` | `#33205C` / `#0B1220` | Gradient ends |
| `gradientAngle` | `120` | 0–360°, counter-clockwise from horizontal |
| `opacity` | `0.95` | 0.2–1.0 |
| `mediaPath` | `""` | Image, video or GIF path |
| `barHeight` | `68` | 44–140 pt |
| `widthFraction` | `0.56` | 0.25–1.0 of the visible frame |
| `cornerRadius` | `22` | 0–42 pt |
| `itemSize` | `42` | 24–72 pt (icons shrink to fit) |
| `itemSpacing` | `10` | 2–28 pt |
| `margin` | `20` | Distance from the screen edge, 0–120 pt |
| `edge` | `bottom` | `bottom`, `left`, `right` |
| `showRunning` | `true` | Show open apps |
| `showLabels` | `false` | Names under icons |
| `labelSize` | `9` | 8–12 pt |
| `animations` | `true` | Fade when the bar hides and shows |
| `autoHide` | `false` | Fade out when the pointer leaves |
| `hideDelay` | `0.25` | 0–2 s |
| `followPointer` | `true` | Move to the display under the pointer |
| `glow` | `true` | Shadow behind the bar |
| `glowStrength` | `1.0` | Shadow scale, 0–1 |
| `border` | `true` | Hairline edge across the top of the bar |
| `separator` | `true` | Capsule between pinned and open apps |
| `accentHex` | `#FFFFFF` | Running dot, separator, hover tint and labels |
| `hoverOpacity` | `0.16` | Hover tint strength, 0–0.5 |
| `dock` | `hide` | `hide` (auto-hide the system Dock while running, restore on quit), `autohide` (leave it auto-hidden), `keep` (never touch it) |
| `commandButton` | `true` | The command button at the end of the bar |
| `panelTitle` | `"Commands"` | The panel's title, and the heading inside it |
| `panelPrompt` | `"›"` | Printed before each line in the console |
| `panelWidth` | `560` | 360–900 pt |
| `panelHeight` | `474` | 300–820 pt |
| `panelFont` | `11.5` | Console type size, 9–18 pt |
| `panelCorner` | `14` | 0–30 pt |
| `panelOpacity` | `1.0` | 0.4–1.0 |
| `panelPosition` | `center` | `top`, `center` or `bottom` of the screen |
| `panelTheme` | `bar` | `bar` paints the bar's background; `solid` uses `panelColor` |
| `panelColor` | `#0B0B10` | The solid tint (and the terminal panel's colour on Linux) |
| `panelChips` | `true` | Show the snippet grid |
| `shortcuts` | `[]` | `{ keys, command, title }` per key; written by `bind` |
| `introShown` | `false` | Intro already seen |

## Files

| File | Purpose |
| --- | --- |
| `src/main.rs` | Chooses the front end: the AppKit app on macOS, the terminal panel elsewhere |
| `src/mac.rs` | App delegate, menu bar, the Actions menu built from `shortcuts` |
| `src/tui.rs` | The Linux front end: interactive panel, `--exec`, `--daemon`, colours |
| `src/ui.rs` | The UI surface the language needs, per platform |
| `src/sys/mod.rs`, `src/sys/mac.rs`, `src/sys/linux.rs` | Every operating-system call, behind one interface |
| `src/shortcuts.rs` | Key chords: parsing, AppKit equivalents, menu labels |
| `src/color.rs` | The one hex → RGBA parser, used by both front ends |
| `src/bar.rs` | Panel, bar view, item views, background painting, border, media, tick |
| `src/settings.rs` | Settings window, hand layout, controls, intro, drop zone |
| `src/config.rs` | Config struct, enums, presets, fit maths |
| `src/store.rs` | Config store, debounced saving, migration, login item |
| `src/dock.rs` | Borrows the system Dock's `autohide` value while the bar runs, restores it on quit |
| `src/cmdbar.rs` | Command panel: text field, live suggestions, console, snippet chips, ⌘K entry |
| `src/script.rs` | Barscript: tokenizer, command table, snippets, execution |
| `src/timers.rs` | In-process timers and their single scheduler thread |
| `src/apps.rs` | Running apps, icons/bundle caches, workspace notifications |
| `src/actions.rs` | Opening items, open panels, link sheet |
| `src/util.rs` | Geometry, colours, fonts, tooltips |
| `Info.plist` | Bundle metadata (identifier `com.macpaws.bar`, macOS 13+) |
| `requirements.txt` | Brewfile: every package needed to build and run, installed with `brew bundle --file=requirements.txt` |
| `scripts/make-app.sh` | Builds and signs `MacPaws.app` |

## The command panel and Barscript

The bar's last cell is a terminal button. Click it and a console floats over
the desktop: one text field, one output box, and a grid of snippets. It is the
same panel from the menu bar (⌘K) and from Settings › Behaviour.

What makes it useful is that nothing is hard-coded per button. Every action is
a line of **Barscript**, and `help` prints the whole language:

```text
timer 25m Focus                       # count down, then notify
timer 10m Tea | notify tea is ready   # chain with |
cal 3                                 # the next three days of Calendar
spotify next                          # also play, pause, prev, track, volume 40
music play                            # the same for Apple Music
open Terminal                         # an app by name, or any file or folder
search apple silicon                  # the results open in your browser
note buy milk                         # timestamped into notes.md
run git status                        # any shell command, printed here
shortcut Morning                      # one of your Apple Shortcuts
preset aurora                         # restyle the bar from the console
```

### Grammar

The whole language fits in four lines:

```text
line    := command ( ('|' | ';') command )*
command := word argument*
argument := word | "quoted text" | 'quoted text'
comment := '#' to the end of the line
```

Commands run left to right and the first failure stops the chain. A bare number
is minutes (`timer 25` is `timer 25m`). An unknown command gets a "did you mean"
suggestion rather than a shrug.

### Commands

| Command | Does |
| --- | --- |
| `timer 5m Tea` | Count down, then post a Notification Center banner |
| `timers` / `cancel all` | What is counting down / stop everything |
| `cal 3` | Calendar events for the next three days |
| `spotify play` `next` `track` `volume 40` | Control Spotify |
| `music play` `next` `track` | Control Apple Music |
| `notify text` | A notification from MacPaws |
| `open Safari` | An app by name, or any file or folder |
| `url example.com` | Open a link |
| `search words` | Search the web |
| `note text` / `notes` | Append to, or open, `notes.md` |
| `run ls ~/Downloads` | Run a shell command, print its output |
| `shortcut Morning` | Run an Apple Shortcut |
| `screenshot [clip]` | Save to the Desktop, or copy to the clipboard |
| `lock` / `sleep` | Lock the screen / turn the display off |
| `awake 1h` | Keep the Mac awake for a while |
| `battery` / `ip` | Charge level / Wi-Fi address |
| `volume 40` / `say hello` | Output volume / speak |
| `bind cmd+shift+t timer 25m` | Give a command a key (`unbind`, `binds` to see them) |
| `preset aurora` | Midnight, Graphite, Aurora or Ember |
| `bar hide` `settings` `version` `clear` `help` | The panel itself, and the bar |
| `calc` `copy` `weather` `todo` `uptime` `disk` `mem` `alias` `unalias` `aliases` `history` `plugins` `backup` `backups` `restore` `var` `vars` `unset` `echo` `date` `random` `uuid` `base64` `count` `sort` `uniq` `reverse` `upper` `lower` `trim` `hostname` `whoami` `config` `reset` `export` `import` | New utilities |
| `widget add clock` / `widget button Title line` / `widgets` | Widgets and buttons on the bar |

### How it stays cheap

- Timers live in one mutex-guarded list on **one** thread that parks on a
  condition variable when the list is empty; there is no polling loop and no
  timer per countdown. Firing one posts a banner and drops it from the list.
- The panel is built once and reused; `show` only moves and orders it front.
- Parsing is a single pass over the line with borrows — no regex, no AST — and
  duration reading is a character loop.
- Commands run only when you press Return, and then on a worker thread: a slow
  shell command, the weather fetch or a plugin cannot freeze the panel while it
  runs. The prompt and the history entry are written at submit time, the result
  arrives when the command ends, and Return is ignored until it does — so a
  second Return never stacks a command or loses what is in the field. While a
  line runs the panel's header says so, and Escape stops it: the panel is free
  at once, a shell command or plugin is killed, and the cancelled line's late
  output is thrown away. The few lines that move the bar or open Settings hop
  back to the main thread, where AppKit insists on being used.
- Widget values are read on one worker thread into a small cache, so the bar's
  drawing path only copies a string; an idle widget costs nothing.
- Everything heavier than a string is a macOS process the command asks for
  (`osascript`, `screencapture`, `shortcuts`, `pmset`), spawned for that one
  command and reaped immediately.
- The first use of Calendar, Spotify or Music triggers the normal macOS
automation prompt; the panel reports the error if you decline.

## Opening at login

The toggle writes `~/Library/LaunchAgents/com.macpaws.bar.login.plist` and
bootstraps it with `launchctl`; switching it off boots the agent out and removes
the file. The agent stores the app's absolute path, so rebuilding to a different
location needs the toggle flipped again. No privileged helper or signed-bundle
entitlement is involved.

## Linux

The bar is AppKit, so it is macOS-only. Everything else — the command panel, the
language, the timers, the settings file and the shortcuts — builds and runs on
Linux with a terminal front end instead of a window:

```sh
cargo build --release
./target/release/macpaws                  # the panel (interactive)
./target/release/macpaws timer 5m tea     # run one line, wait for its timer
./target/release/macpaws --exec "…"       # for a desktop keyboard shortcut
./target/release/macpaws --daemon "…"     # stay alive so timers can fire
./target/release/macpaws --binds          # the keys you have given
./target/release/macpaws --config         # where the settings file lives
./target/release/macpaws --help
```

It needs no GTK, Qt or X11: the AppKit half is compiled out, so the same crate
builds into one small binary. A graphical Linux bar (layer-shell/GTK) is not
shipped; the shared config, language, timers and shortcuts are the same, so a
future front end can reuse them. Settings live in
`$XDG_CONFIG_HOME/macpaws/config.json` (or `~/.config/macpaws/config.json`) with
the same schema as macOS; `panelColor`, `panelTitle` and `panelPrompt` also
colour and label the terminal panel.

The commands are the same; the tools underneath are the desktop's:

| macOS | Linux |
| --- | --- |
| Notification Center | `notify-send` |
| `open`, NSWorkspace | `xdg-open`, `gtk-launch` |
| Spotify and Music through AppleScript | `playerctl` (any MPRIS player) |
| Calendar through AppleScript | `khal list`, otherwise the `cal -3` grid |
| `screencapture` | `grim`, `gnome-screenshot`, `spectacle`, `scrot` |
| `pmset`, `CGSession` | `loginctl`, `xset`, `swaymsg`, `swaylock` |
| `caffeinate` | `systemd-inhibit` |
| `say` | `spd-say`, `espeak` |
| `shortcuts run` | a desktop keyboard shortcut pointed at `macpaws --exec` |
| launchd login item | `~/.config/autostart/macpaws.desktop` |

Each tool is looked for when the command runs; when it is missing the panel says
what to install instead of failing silently.

Shortcuts work the same way on both platforms: `bind`, `unbind` and `binds` edit
one list in the settings file. On macOS the list becomes the **Actions** menu,
with its key equivalents; those are app-local, so a key that must work in every
app belongs in an Apple Shortcut or the desktop's own shortcut settings. On
Linux `binds` prints what to bind, and `--exec` is what you bind to:

```sh
bind cmd+shift+t timer 25m Focus
# desktop shortcut → macpaws --exec "timer 25m Focus"
```

## Languages

The app is Rust. The panel, views, settings, storage and app watching are all
Rust source; the Objective-C runtime is reached through `objc2` / `objc2-app-kit`,
which call AppKit, AVFoundation and QuartzCore directly. No Objective-C, C, C++
or Swift source is compiled, so the build is `cargo build` with no extra
toolchain step.

## Limits

- macOS has no restylable system task bar, so MacPaws draws its own floating bar.
  It does not replace the system Dock: it auto-hides it through the same
  `autohide` preference System Settings writes, and puts the old value back when
  it quits (menu Quit, ⌘Q, Ctrl-C or SIGTERM). Only a force-kill (SIGKILL) skips
  that, and then the next launch (or
  `macpaws --restore-dock`) detects the stale borrow and restores the Dock; you
  can also do it by hand with
  `defaults write com.apple.dock autohide -bool false && killall Dock`.
- Hiding or restoring the Dock restarts it once, so the Dock flashes for a
  moment when MacPaws starts and quits.
- MacPaws is an accessory app: it has no Dock icon and does not appear in the
  app switcher. The bar is still a regular window owned by the app, not a system
  extension.
- Settings are per user; there is no sync between machines.

## Remaining follow-ups

Implemented in this round (shared, Linux-testable): variables, plugins,
config backup/restore, history search, and backup-name traversal protection.

Still outstanding (need macOS UI or packaging work not possible on this host):

- Accessibility (VoiceOver labels, keyboard navigation, focus rings,
  high-contrast) in the AppKit bar, panel and settings.
- Drag-and-drop reordering of pinned items in Settings (arrow buttons exist).
- A graphical Linux bar (layer-shell/GTK) reusing the shared config/language;
  the terminal front end remains the Linux UI.
- Signed/notarised bundle plus a Homebrew formula (ad-hoc signing exists in
  `scripts/make-app.sh`).
- Injectable command runner / sys mocking for CI coverage of macOS code paths;
  unit tests cover the pure helpers (calc, parse, variables, backup).
- Real-Mac verification of the AppKit windows, timers, osascript and shortcuts.

## Verification status

Everything below was run on a Linux host (Ubuntu 24.04, x86_64) against this
tree.

**Run, not just compiled, on Linux:**

- `cargo test` builds the crate for the host and runs 61 tests: the tokenizer,
  quoting, `|`/`;` chaining and comments, the whole snippet table against the
  command table, durations (`5m`, `1h30m`, `25`, `1.5h`, `0`), the key-chord
  parser with its `plain`/`label` round trip, and the colour parser.
- `cargo clippy --all-targets` and `cargo fmt --check` are clean.
- The binary was driven: `help`, an unknown command (exit status 1), `timer 1s`
  (fired after 1.0 s and exited), `bind`/`binds`/`unbind` (written through to
  `config.json`), `ip`, `volume 40` and `battery` (each naming the missing tool),
  `preset aurora`, `--binds` and `--config`.

**Type-checked for macOS:** `cargo check --target aarch64-apple-darwin` and
`--target x86_64-apple-darwin` both finish with no errors and no warnings.

**Not verified:**

- The AppKit windows (bar, command panel, settings) have not been drawn, clicked
  or scrolled on macOS here, no timer has fired there, and no `osascript`,
  Calendar, Spotify or `screencapture` call has been made. That half — including
  the panel's new size, type, corner, tint and placement — is checked by the type
  checker only.
- The CI workflow has not run on GitHub yet. Its four steps were each run by
  hand on this host with the pinned toolchain and passed, but the YAML itself is
  unexercised.
- There was no Linux desktop either (no display server, no `notify-send`,
  `xdg-open` or `playerctl`), so the Linux commands were exercised through their
  "tool missing" paths rather than their successful ones.

## macOS verification checklist

Run this on a real Mac after `cd rust && ./scripts/make-app.sh && open MacPaws.app`.
Check each item and note the result; everything here is type-checked only on
Linux.

### Build and launch

- [ ] `./scripts/make-app.sh` finishes without errors and produces `MacPaws.app`.
- [ ] `open MacPaws.app` launches; a floating bar appears at the top of the screen.
- [ ] The bar stays above other windows (floating level) and does not steal focus
      from the frontmost app.
- [ ] `macpaws --exec 'version'` prints `MacPaws 1.2.0` and exits 0.
- [ ] `macpaws --binds` lists bindings (empty on a fresh install) and exits 0.
- [ ] `macpaws --config` prints the config path and exits 0.

### Bar and command panel

- [ ] Clicking the bar opens the command panel; pressing Escape (or the close
      button) dismisses it.
- [ ] Typing `help` lists all commands; `help timer` shows usage and summary.
- [ ] An unknown command shows a "did you mean …?" suggestion when close.
- [ ] Typing `ti` opens a ranked popover (`timer`, `timers`); ↑/↓ moves the
      highlight, Tab keeps the panel open and fills in the name, Return runs the
      highlighted command.
- [ ] The popover hides once the line contains a space, and Escape dismisses it
      before closing the panel.
- [ ] `calc 2*(3+4)` shows `= 14`; `calc 1/0` shows an error.
- [ ] `copy hello` copies `hello` to the system clipboard (paste into TextEdit).
- [ ] `preset aurora` restyles the bar; `preset midnight` restores it.
- [ ] `bar hide` / `bar show` / `bar toggle` work and the bar reappears.
- [ ] `widget add clock` puts a live clock at the right end of the bar, left of
      the terminal button, and it keeps time while the bar is visible.
- [ ] `widget add battery` and `widget add ip` show this machine's values;
      `widget button Test "notify hi"` makes a button that posts a notification.
- [ ] `widgets` lists each widget with its value, and `widget remove 1` removes
      it from the bar at once.
- [ ] `run sleep 5` leaves the panel usable: typing, ↑/↓ and snippets still
      respond, and the output appears when the command ends.
- [ ] Pressing Return again while `run sleep 5` is still going adds no second
      prompt line, and the line stays in the field.
- [ ] During `run sleep 5` the header reads `running · esc stops it · run sleep
      5`; Escape stops it, `⏹ stopped run sleep 5` appears, and the panel takes
      the next command while the old line's output never shows up.
- [ ] Panel size, type, corner radius, tint and placement match the `Layout`
      fields in `config.json` (edit and `reload()`).
- [ ] Editing `config.json` in another program (say `opacity`) changes the bar
      within ~1 s, with no restart and no `reload` command.

### Shortcuts

- [ ] `bind cmd+shift+t timer 25m Focus` succeeds and `binds` lists it.
- [ ] Pressing `cmd+shift+t` runs the bound command.
- [ ] `unbind cmd+shift+t` removes it; `binds` no longer lists it.
- [ ] A plain key (no modifier) is rejected with a helpful message.

### Timers and notifications

- [ ] `timer 3s Tea` counts down and fires a Notification Center banner
      `Tea` after ~3 s.
- [ ] `timers` lists the running timer while it counts down.
- [ ] `cancel 1` (or `cancel all`) stops it; `timers` reports none running.
- [ ] `notify hello` shows a Notification Center banner.
- [ ] `say hello` speaks the words.

### System integrations

- [ ] `open Safari` (or any installed app) launches it.
- [ ] `url example.com` opens the default browser.
- [ ] `search apple silicon` opens a Google search.
- [ ] `screenshot` saves a PNG to `~/Desktop`; `screenshot clip` copies to clipboard.
- [ ] `lock` locks the screen; `sleep` turns the display off.
- [ ] `battery`, `ip`, `uptime`, `disk`, `mem` print real values.
- [ ] `volume 40` sets output volume; `volume` with no arg errors.
- [ ] `cal 3` lists upcoming Calendar events (grant Automation permission).
- [ ] `spotify play` / `music next` control a running player.
- [ ] `shortcut <name>` runs an Apple Shortcut.

### Settings window

- [ ] `settings` opens the settings window.
- [ ] Pinned items can be reordered with the arrow buttons.
- [ ] Editing a shortcut in settings persists across restart.
- [ ] Theme presets apply and persist.

### Persistence and config

- [ ] `backup` creates a file under `~/Library/Application Support/MacPaws/backups/`.
- [ ] `backups` lists it; `restore <name>` restores and reloads config.
- [ ] `backup ../evil` is rejected (path traversal).
- [ ] `var x 5` then `vars` shows `x = 5`; `$x` expands in later commands.
- [ ] `alias hi ip` then `hi` runs `ip`; `unalias hi` removes it.
- [ ] `history search ip` filters history.

### Login item

- [ ] Enabling "open at login" in settings registers a LaunchAgent; logging out
      and back in relaunches MacPaws.

### Plugins

- [ ] Placing an executable `macpaws-hello` on `$PATH` makes `plugins` list
      `hello` and `hello` run it.
- [ ] A plugin that never exits leaves the panel usable for 10 s, then is stopped
      with a message instead of
      freezing the panel.

Mark each box after exercising it on macOS; file any failure as a bug with the
command and observed output.
