# LiveMac

<img src="Assets/LiveMac-1024.png" width="120" alt="LiveMac logo">

Made by **ddecoy067-cyber**. Version 1.1.

LiveMac is an animated wallpaper app for macOS. It is written in Python 3 and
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
- Python 3.11 or later
- Xcode Command Line Tools (`xcrun clang`), to build the screen saver
- PyObjC, installed by the build script

## Build and run

```sh
Scripts/build.sh
open "dist/LiveMac.app"
```

`build.sh` does five things:

1. Builds `Saver/LivelySaverView.m` with clang into the `LiveMac.saver` bundle.
2. Copies the Python package and the web interface into the app bundle.
3. Makes `LiveMac.icns` from `Assets/LiveMac-1024.png` with `sips` and
   `iconutil`.
4. Makes a virtual environment in the bundle and installs `requirements.txt`.
5. Signs the app and the saver ad hoc, so macOS can load them.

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

For development, run the sources directly:

```sh
python3 -m venv .venv
.venv/bin/pip install -r requirements.txt
PYTHONPATH=App .venv/bin/python3 -m lively.main
```

## How it works

The app has four parts:

1. **The library** (`App/lively/store.py`) keeps the list of wallpapers and the
   settings in `library.json`. It holds no window and needs no macOS to run.
2. **The window** (`App/lively/ui.py`) shows a local web page (`App/ui/`). The
   page sends one message for each button, and Python sends the new state back.
3. **The engine** (`App/lively/engine.py`) makes the borderless desktop
   windows. It asks a session (`App/lively/sessions.py`) for the surface in it.
4. **The screen saver** (`Saver/`) is written in Objective-C. macOS loads it in
   its own process, so Python cannot run there. The app copies it into place.

A click in the page goes to `ui.py`, then to `store.py`, then to `engine.py`,
and the new state goes back to the page. Only the engine draws on the desktop.

## Credits

LiveMac uses these libraries and frameworks:

- **Python 3** — the app and the tools. PSF License 2.0.
  <https://www.python.org>
- **PyObjC 13.1** — the bridge from Python to macOS. MIT License.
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
- **Google Fonts** — the reference families that `Tools/fontid.py` downloads
  for its own comparison. SIL Open Font License. No font is shipped with
  LiveMac. <https://fonts.google.com>
- **brotli** — optional, for WOFF2 files in the font tool. MIT License.
  <https://github.com/google/brotli>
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
- The virtual environment in the bundle uses the Python of the build machine.
  Build the app again after you move it or change Python.

## Tests

```sh
python3 -m unittest discover -s App/tests
```

The tests cover the store, the importer, the zip checks and ratio, folder links,
confined paths, the catalogue links, the pack limits, a broken library file,
Launch at Login support, the one-file import, a second click on the active
wallpaper, the span and fullscreen settings, the data folder, special files and
a manifest that points into a dot folder. They do not need macOS, PyObjC or a
display.

Four more checks keep the page and the Python side in step: every page id that
`app.js` looks up exists in `index.html`, every command that the page sends has
a handler in `ui.py`, every setting name is in `store.SETTING_NAMES`, and both
sides use the same message handler name.

The screen saver installer is tested on a temporary home folder: install,
update, a foreign saver that must not be overwritten, and a missing saver
bundle.

## Testing on Linux

The desktop windows and the screen saver need macOS. The logic, the page checks
and the tools run on Linux:

```sh
Scripts/test.sh
```

This compiles the Python files, runs the tests, checks the JavaScript with
`node --check` when Node is installed, and checks the shell scripts. It works
from any folder.

On Linux, `python3 -m lively.main` stops with a clear message: LiveMac needs
macOS 13 or later. It does not show a traceback.

## Command line tools

`Tools/` holds five Python tools. They use the standard library only; WOFF2
needs `brotli`, and a JPEG or WebP picture needs `pillow` (PNG needs nothing).

```sh
python3 Tools/scrape_site.py     # copy wallpaperengine.io/en, strip every font
python3 Tools/fontid.py --identify Font.ttf
python3 Tools/fontid.py --build-db
python3 Tools/font_style.py      # look the style up, then draw a new font
python3 Tools/font_style.py --no-lookup
python3 Tools/font_replica.py    # the older Arimo-based replica
python3 Tools/font_maker.py --sample Letters.png --text ABC --images Wallpapers/
```

`font_style.py` writes `Tools/out/original/LiveMacOriginal-Regular.ttf`: new
outlines, the measured advance widths, 96 characters.

### Letters from pictures

`font_maker.py` learns a few letters from one picture, finds the same letters in
other pictures and traces a new font from their pixels. Add `--install` to copy
the result to `~/Library/Fonts`.

```sh
python3 Tools/font_maker.py --sample Letters.png --text ABCDEFGHIJKLMNOPQRSTUVWXYZ \
    --images Wallpapers/ --family "Site Letters" --install
```

The sample must be a clean line of letters, and `--text` must list them in the
same order. The tool says which picture has text and which has none, and it
refuses a letter it does not know. The font is new: every outline comes from a
picture, and the name table lists the pictures.

Pictures that have no extension in their name are fine: the kind comes from the
first bytes of the file.

`--site` reads a page and saves the pictures it links to. Some sites, such as
`www.wallpaperengine.space`, sit behind a bot check and answer 429 ("Vercel
Security Checkpoint"). The tool waits and tries three times. Then it tries a
real browser. It uses [ego lite](https://github.com/citrolabs/ego-lite), which
passes the check and keeps your logins:

1. Download ego lite for macOS or Windows from that page.
2. Open the app once. It adds the `ego-browser` command to your `PATH`.

Without ego lite, save the page in your browser (File > Save As, HTML only)
and give the saved copy. The address still says where the page came from, so
the relative links work:

```sh
python3 Tools/font_maker.py --sample Letters.png --text ABC \
    --site https://www.wallpaperengine.space/wallpaper --page saved.html
```

The pictures themselves come from `media.wallpaperengine.space`, which is not
behind the check, so a saved page is enough. `--images` with a folder of saved
pictures always works.

> A font built this way copies the shapes of the pictures. Use it only on
> pictures you have the right to use.

## Layout

```
App/lively/       the app (Python)
  models.py       items, presets and kinds
  store.py        library.json, settings, launch at login
  library.py      catalogue links and the pack importer
  presets.py      the seven animated scenes
  sessions.py     video, image, web and preset sessions
  engine.py       the desktop windows, span and fullscreen pause
  ui.py           the library window and its bridge
  login.py        SMAppService
  lockscreen.py   saver install and signing
  main.py         menu bar and app start
App/ui/           index.html, app.js, style.css
App/tests/        tests for the logic (no macOS needed)
Assets/           the 1024 px logo
.github/          the macOS build workflow
Saver/            the screen saver (Objective-C)
Scripts/build.sh  the build
Scripts/test.sh   every check that needs no macOS
Tools/            the font and site tools
```
