# LiveMac

<img src="Assets/LiveMac-1024.png" width="120" alt="LiveMac logo">

Made by **ddecoy067-cyber**. Version 1.1.

LiveMac is an animated wallpaper app for macOS. It is written in Rust and
Objective-C. It uses no Swift. It draws a video, a GIF, a picture, a web page or
a built-in scene on the desktop, behind the Finder icons. The lock screen can
show the same wallpaper through a screen saver.

LiveMac is inspired by **Lively Wallpaper** for Windows. It is an independent
app for macOS and shares no code with Lively.

- Lively Wallpaper: <https://github.com/lively-community/lively>
- Lively site: <https://livelywallpaper.io>

## Inspired by Lively Wallpaper

LiveMac copies these ideas from Lively:

| Lively | LiveMac |
| --- | --- |
| Video, GIF, WebP, web page and shader-free scene wallpapers | Video, GIF, animated WebP, web page and seven Core Animation presets |
| Install a Lively `.zip` pack or a Wallpaper Engine project folder | The same, with a check of every zip entry before it is opened |
| Library with cards, search and a preview of each wallpaper | The same, plus sort by name, kind or the order you added them |
| Drag and drop, click-through, mute, scaling | Click-through, mute and Fill / Fit / Stretch |
| Full multi-monitor support, span or duplicate | One window per screen, or one wallpaper spanned across all screens |
| Pause the wallpaper while a fullscreen game runs | Pause while a normal window covers a whole screen |
| Any wallpaper as a screensaver | The same wallpaper in a macOS screen saver |
| Sites to find wallpapers | Catalogue links to livelywallpaper.net, wallpaperengine.space and wallpaperengine.io |

LiveMac does not run shaders, Shadertoy pages, Unity games or Windows
codec packs. A Lively `scene.pkg` cannot be played on macOS.

## What it does

- **Presets**: Aurora, Starfield, Nebula, Rain, Snow, Bokeh and Lava. Core
  Animation layers, drawn on the GPU.
- **Video**: MP4, MOV, M4V, MPG, MPEG and AVI. It loops and is muted by default.
- **Pictures, GIFs and WebP**: PNG, JPEG, GIF, HEIC, WebP, BMP and TIFF. An
  animated GIF or WebP loops in a web view.
- **Web pages**: a full `https` address, or a local HTML file.
- **Packs**: install a Lively `.zip`, a Wallpaper Engine project folder, or one
  media file. Everything is copied into Application Support.
- **Fit modes**: Fill, Fit and Stretch for videos, GIFs and pictures. A web page
  sets its own size, and a preset fills the screen, so the list is disabled for
  them.
- **Span across screens**: one wide wallpaper over every screen. Without it,
  each screen shows the same wallpaper.
- **Pause in fullscreen apps**: the wallpaper freezes while a normal window
  covers a whole screen, and plays again when that window goes away.
- **Click-through** lets the mouse reach the desktop. **Launch at Login** uses
  `SMAppService`.
- **Search and sort**: the My Wallpapers section has a search box and a sort by
  name, kind or the order you added them.
- **Keyboard**: Tab reaches every control, arrow keys move between cards, Enter
  opens a card, and Escape closes a dialog. A dialog keeps Tab inside itself.
- **Messages**: a message has a close button. Imports and the screen saver
  install run in the background, so the window does not freeze.
- **Menus**: Edit gives Cmd+C, Cmd+V and the other standard keys. Window gives
  Cmd+M and Cmd+W.
- **Pause**: a video stops, a preset freezes, a GIF shows its first frame, and a
  web page is asked to pause its media. A site can ignore that ask.
- **Lock screen**: installs the `LiveMac.saver` screen saver in
  `~/Library/Screen Savers`.

## Requirements

- macOS 13 or later
- Rust, installed from https://rustup.rs
- Xcode Command Line Tools (`xcrun clang`), to build the screen saver

## Build and run

```sh
Scripts/build.sh
open "dist/LiveMac.app"
```

`build.sh` does four things:

1. Builds the Rust app with cargo into `target/release/livelymac`.
2. Builds `Saver/LivelySaverView.m` with clang into the `LiveMac.saver` bundle.
3. Copies the web interface and the screen saver into the app bundle, and makes
   `LiveMac.icns` from `Assets/LiveMac-1024.png` with `sips` and `iconutil`.
4. Signs the app and the saver ad hoc, so macOS can load them.

The script stops with a clear message on a machine that is not macOS.

## Build on GitHub

`.github/workflows/macos.yml` builds the app and the screen saver on a macOS
runner. It runs on each push, on each pull request and on request. It does four
things:

1. Runs `Scripts/test.sh`.
2. Runs `Scripts/build.sh`.
3. Checks both bundles: the plists, the icon, the screen saver class, the
   signature of the screen saver, and the Python packages inside the app.
4. Keeps `LiveMac.app` as a workflow artifact.

The runner is Apple Silicon, so the artifact is an Apple Silicon app.

The build installs wheels only, from exact versions in `requirements.txt`, so a
package cannot run its own build code.

For development on macOS, run the built binary:

```sh
cargo build
LIVEMAC_RESOURCES="$PWD/App/ui" ./target/debug/livelymac
```

## How it works

The app has four parts:

1. **The library** (`src/store.rs`, `src/library.rs`) keeps the list of
   wallpapers and the settings in `library.json`. It holds no window and needs
   no macOS to run.
2. **The window** (`src/ui.rs`) shows a local web page (`App/ui/`). The page
   sends one message for each button, and Rust sends the new state back.
3. **The engine** (`src/engine.rs`) makes the borderless desktop windows. It
   asks a session (`src/sessions.rs`) for the surface in it.
4. **The screen saver** (`Saver/`) is written in Objective-C. macOS loads it in
   its own process, so Rust cannot run there. The app copies it into place.

A click in the page goes to `ui.rs`, then to `store.rs`, then to `engine.rs`,
and the new state goes back to the page. Only the engine draws on the desktop.

## Credits

LiveMac uses these libraries and frameworks:

- **Rust** — the app and every tool. MIT or Apache-2.0.
- **objc2** — the bridge from Rust to macOS. MIT License.
  The packages are `pyobjc-framework-Cocoa`, `pyobjc-framework-Quartz`,
  `pyobjc-framework-CoreMedia`, `pyobjc-framework-AVFoundation`,
  `pyobjc-framework-WebKit` and `pyobjc-framework-ServiceManagement`.
  <https://github.com/ronaldoussoren/pyobjc>
- **AppKit, Foundation** — the window, the menu bar, the file panels and the
  preferences. Part of macOS. <https://developer.apple.com/documentation/appkit>
- **WebKit** — the interface page and the web wallpapers. Part of macOS.
  <https://developer.apple.com/documentation/webkit>
- **AVFoundation and CoreMedia** — video playback and video previews. Part of
  macOS. <https://developer.apple.com/documentation/avfoundation>
- **Quartz, QuartzCore (Core Animation), ImageIO** — the preset scenes, the
  layers and the picture previews. Part of macOS.
  <https://developer.apple.com/documentation/quartzcore>
- **ScreenSaver** — the screen saver host. Part of macOS.
  <https://developer.apple.com/documentation/screensaver>
- **ServiceManagement** — Launch at Login. Part of macOS.
  <https://developer.apple.com/documentation/servicemanagement>
- **Lively Wallpaper** — the product idea and the feature list. Microsoft
  Public License (Ms-PL). No code is copied.
  <https://github.com/lively-community/lively>
- **Google Fonts** — the reference families that `livelymac-font identify
  --build-db` downloads for its own comparison. SIL Open Font License. No font
  is shipped with LiveMac. <https://fonts.google.com>
- **brotli** — the Rust `brotli` crate, for WOFF2 files in the font tool. MIT
  License. <https://github.com/dropbox/rust-brotli>
- **image** — the Rust `image` crate, to read and write pictures. MIT or
  Apache-2.0. <https://github.com/image-rs/image>
- **ureq, regex, sha2, flate2, url, base64** — the Rust HTTP, text, hash and
  encoding libraries used by `fontkit`. MIT or Apache-2.0.
- **The logo** — made for LiveMac with an image generator. It is not copied from
  Lively or from another app. `Assets/LiveMac-1024.png`.

The JavaScript page uses no library. The screen saver uses no library beyond
the Apple frameworks above.

## Safety

- A pack manifest cannot point outside its own folder, and must be under 4 MB.
- A single file is copied, never moved or linked, into Application Support.
- A `.zip` is checked before it is opened: `..` paths, absolute paths, links,
  encrypted files, archives over 4 GB and archives that expand more than 200
  times are refused. The check reads every entry, not only the total.
- A folder pack is copied file by file. Links and special files are skipped, so
  a pack cannot copy another folder or block the import.
- A copy that fails is deleted, so no half pack stays on disk.
- A wallpaper that cannot be shown is removed again, and the old wallpaper
  stays on the desktop.
- New web wallpapers must use `https` and may not hold a user name or a
  password. A saved page with `http` is not shown.
- The library window runs a local page. It may not navigate away; only files in
  its own folder load. Remote pages run only as the wallpaper.
- Catalogue links must use `https`, on an allowed host.
- The saver is removed only when its bundle identifier is ours.
- A library file that is not valid JSON is kept as `library.json.corrupt`, and
  the app starts with the presets.
- A web wallpaper runs the site's own JavaScript. Add only sites you trust.

## Data files

- `~/Library/Application Support/LiveMac/library.json` — the wallpaper list and
  the settings.
- `~/Library/Application Support/LiveMac/Wallpapers/` — the copied wallpapers.
- `~/Library/Screen Savers/LiveMac.saver` — the installed screen saver.

An older install that used the `LivelyMac` folder keeps using it, so its
library is not lost.

## Limits

- macOS has no public API to draw on the lock screen. The screen saver is the
  only supported way, and you must select it in System Settings.
- Wallpaper Engine `scene.pkg` files cannot be played. Use a video, a web page
  or a picture.
- A web page may ignore the pause request, and it sets its own size.
- The app must be started from the `.app` bundle for Launch at Login to work.
- A pack is copied as a whole, so a web page in a subfolder still finds its
  files next to it.
- A card whose file went away says "File missing" and is dimmed.
- The search text and the sort order are not saved. They last until the app
  quits.
- "Pause in fullscreen apps" reads the front windows every three seconds. It
  pauses for a window that is exactly one screen in size. It cannot tell a game
  from a large app window.
- The page changes only the cards that changed, so a click does not decode
  every preview again or move the scroll.
- The app binary is a native Apple Silicon build. Build it again after you move it.

## Tests

```sh
cargo test
```

The tests cover the store, the importer, the zip checks and ratio, folder links,
confined paths, the catalogue links, the pack limits, a broken library file,
Launch at Login support, the one-file import, a second click on the active
wallpaper, the span and fullscreen settings, the data folder, special files and
a manifest that points into a dot folder. They run on Linux and macOS, without a
display.

The screen saver installer is tested on a temporary home folder: install,
update, a foreign saver that must not be overwritten, and a missing saver
bundle.

The JavaScript page is checked with `node --check`. The Objective-C screen
saver is built only on macOS.

## Testing on Linux

The desktop windows and the screen saver need macOS. The logic, the page checks
and the tools run on Linux:

```sh
Scripts/test.sh
```

This runs every Rust test (including the font, scrape and subset tests), checks
the JavaScript with `node --check` when Node is installed, and checks the shell
scripts. It works from any folder.

On Linux, the binary stops with a clear message: LiveMac needs macOS 13 or
later. It does not show a traceback.

## The font tool (Rust)

`fontkit/` holds every font tool. It is pure Rust and needs no Python. The
command is `livelymac-font`:

```sh
cargo build -p fontkit --release
livelymac-font make --sample Letters.png --text ABC --images Wallpapers/
livelymac-font scrape https://example.com/wallpaper
livelymac-font identify Font.ttf
livelymac-font identify --build-db
livelymac-font fetch --all
livelymac-font list
livelymac-font widget latest
```

### Letters from a live wallpaper

`make` learns a few letters from one sample picture, looks at every picture in
the given files or folders, finds the same letters, and traces a new TrueType
font from their pixels. Add `--install` to copy the result to `~/Library/Fonts`.

```sh
livelymac-font make --sample Letters.png --text ABCDEFGHIJKLMNOPQRSTUVWXYZ \
    --images Wallpapers/ --family "Site Letters" --install
```

The sample must be a clean line of letters, and `--text` must list them in the
same order. The tool says which picture has text and which has none, and it
refuses a letter it does not know. Every outline comes from a picture, and the
name table lists the pictures. Pictures with no extension are fine: the kind
comes from the first bytes of the file.

With `--site`, the tool reads a page, saves its media, and looks at every
picture too. The scraper separates the **main video** (the live wallpaper) from
the other **subsets** (previews, posters, pictures and other videos):

- A `<video>` tag gives 100 points, `og:video` gives 90, a video file gives 20,
  `mp4`/`webm` gives 10, and each megabyte gives 1 point (up to 200).
- A name with `preview`, `wallpaper`, `main`, `live`, `loop`, `background`,
  `scene` or `video` gives 20 more points.
- A name with `thumb`, `poster`, `sample`, `teaser`, `trailer`, `icon`, `logo`
  or `avatar` takes 40 points away.
- The video with the highest score wins. The report says why.

Every picture the scraper saves is checked for text. The report lists the size,
the number of text lines and the number of letter shapes.

Some sites sit behind a bot check and answer 429. The tool waits and tries three
times. If the page still fails, save it in your browser (File > Save As, HTML
only) and pass the saved copy; the address still says where the page came from,
so relative links work:

```sh
livelymac-font make --sample Letters.png --text ABC \
    --site https://example.com/wallpaper --page saved.html
```

### Subsets on GitHub

Each finished extract is a folder `subsets/<key>/` on the `subsets` branch of
`ddecoy067-cyber/livelymac`:

- `manifest.json` — all facts: source, title, main video, subsets, font family,
  letters, per-picture letter matches, previews, files, sizes and SHA-256.
- `README.md` — the post: the same facts in text, with the preview and the
  pictures shown inline.
- `font.ttf`, `preview.png`, `images/` and `assets/`.

All files of one extract land in **one commit**. The commit message holds the
source, the main video, the number of subsets, the font and the image names.

Before tracing, `make` checks the local cache first and then GitHub. When the
subset is already there, the client **downloads it instead of building the font
again**. Only a missing subset is traced, and then it is published. This needs a
token in `LIVEMAC_GH_TOKEN`, `GITHUB_TOKEN` or `GH_TOKEN`.

```sh
livelymac-font fetch --all       # download every subset that is not cached
livelymac-font fetch <key>       # download one subset
livelymac-font list --remote     # show the subsets on GitHub
```

`fetch --all` makes every subset downloadable on a new machine. A downloaded
subset is checked against the SHA-256 in its manifest before it is kept, and a
tampered file is refused.

### Font widget for MacPaws

MacPaws has a `font` widget. It shows the family of the newest cached subset
(or of the subset named by its source) in the bar:

```
widget add font            # the newest traced font
widget add font <key>      # one subset by key
```

The widget reads only the local cache, so drawing the bar never waits on the
network.

### A font file recogniser

`identify` reads TrueType, OpenType, WOFF and WOFF2 files, takes the name table,
the metrics and the width fingerprint, and matches the file against a
reference set of open fonts:

```sh
livelymac-font identify Font.ttf
livelymac-font identify --build-db
livelymac-font identify --no-names Font.ttf
```

> A font traced from pictures copies their shapes. Use it only on pictures you
> have the right to use.

## Layout

```
src/              the LiveMac app (Rust)
  models.rs       items, presets and kinds
  store.rs        library.json, settings, launch at login
  library.rs      catalogue links and the pack importer
  presets.rs      the seven animated scenes
  sessions.rs     video, image, web and preset sessions
  engine.rs       the desktop windows, span and fullscreen pause
  ui.rs           the library window and its bridge
  login.rs        SMAppService
  lockscreen.rs   saver install and signing
macpaws/          the task bar and command panel (Rust)
fontkit/          the font, scrape and subset tools (Rust)
  src/image.rs    picture loading
  src/shapes.rs   text lines and letter matching
  src/trace.rs    outline tracing and TrueType writing
  src/font.rs     font reader, metrics and recogniser
  src/scrape.rs   page scraper, main video and subsets
  src/subsets.rs  GitHub store, cache, manifest and README post
  src/pipeline.rs one make-a-font run
  src/bin/livelymac-font.rs  the command line tool
App/ui/           index.html, app.js, style.css
Assets/           the 1024 px logo
.github/          the macOS build workflow
Saver/            the screen saver (Objective-C)
Scripts/build.sh  the build
Scripts/test.sh   every check that needs no macOS
```
