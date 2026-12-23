//! The command panel: one small console that floats above your desktop.
//!
//! It is a language, not a wall of buttons. The text field takes Barscript
//! (`script.rs`), the box under it is the console, and the chips are prebuilt
//! snippets that fill the line in for you. As a command name is typed,
//! `script::suggestions` ranks matching commands and aliases in a popover:
//! ↑/↓ pick, Tab completes, Return runs. A line runs on a worker thread, so a
//! slow shell command, a weather fetch or a plugin that never exits leaves the
//! panel usable; the result comes back to the main thread when it is done, and
//! Return is ignored until then so commands cannot stack. While a line runs the
//! header says so and Escape stops it.
//!
//! Every measurement comes from the settings file (`Layout`), so the panel's
//! size, type, corner, tint, opacity, placement, title, prompt and snippets are
//! the user's, and `reload` rebuilds it in place when one of them changes.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AllocAnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSBezierPath, NSBorderType, NSColor, NSControl,
    NSControlTextEditingDelegate, NSFloatingWindowLevel, NSFocusRingType, NSLineBreakMode, NSPanel,
    NSScreen, NSScrollView, NSTextAlignment, NSTextField, NSTextFieldDelegate, NSTextView,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindowCollectionBehavior, NSWindowStyleMask,
    NSWindowTitleVisibility,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSRange, NSRect};

use crate::config::{PanelPosition, PanelTheme};
use crate::script::{self, Preset};
use crate::{cancel, store, ui, util};

/// Lines kept in the console; the rest scroll away.
const HISTORY_LIMIT: usize = 400;
/// The snippet grid: three or four across, five rows down.
const ROWS: usize = 5;
/// How many completion rows the popover shows above the console.
const SUGGESTION_ROWS: usize = 6;
/// One completion row's height, in points.
const SUGGESTION_ROW: f64 = 22.0;
/// The header hint when nothing is running.
const HINT_IDLE: &str = "↑↓ pick · tab completes · esc closes";

// MARK: - Layout

/// One snapshot of the panel's geometry, taken when it is built.
#[derive(Clone)]
struct Layout {
    width: f64,
    height: f64,
    pad: f64,
    header_y: f64,
    input_y: f64,
    input_h: f64,
    suggest_y: f64,
    out_y: f64,
    out_h: f64,
    chips_title_y: f64,
    chips_y: f64,
    chip_h: f64,
    chip_gap: f64,
    columns: usize,
    rows: usize,
    chips: bool,
    font: f64,
    corner: f64,
    alpha: f64,
    position: PanelPosition,
    theme: PanelTheme,
    color: String,
    title: String,
    prompt: String,
}

impl Layout {
    fn load() -> Layout {
        store::with_config(|config| {
            let (width, height) = config.panel_size();
            let pad = 20.0;
            let (input_y, input_h) = (42.0, 36.0);
            let out_y = 90.0;
            let chip_h = 28.0;
            let chip_gap = 8.0;
            let chips = config.panel_chips;
            let columns = if width >= 640.0 { 4 } else { 3 };
            let shown = if chips {
                script::PRESETS.len().min(columns * ROWS)
            } else {
                0
            };
            let rows = if chips {
                shown.div_ceil(columns).max(1)
            } else {
                0
            };
            let grid = if chips {
                rows as f64 * (chip_h + chip_gap) - chip_gap
            } else {
                0.0
            };
            let chips_title_y = if chips {
                height - pad - grid - 26.0
            } else {
                height - pad
            };
            let out_h = (chips_title_y - 12.0 - out_y).max(80.0);
            let title = if config.panel_title.trim().is_empty() {
                "Commands".to_string()
            } else {
                config.panel_title.clone()
            };
            let prompt = if config.panel_prompt.trim().is_empty() {
                "›".to_string()
            } else {
                config.panel_prompt.clone()
            };
            Layout {
                width,
                height,
                pad,
                header_y: 16.0,
                input_y,
                input_h,
                suggest_y: input_y + input_h + 6.0,
                out_y,
                out_h,
                chips_title_y,
                chips_y: chips_title_y + 24.0,
                chip_h,
                chip_gap,
                columns,
                rows,
                chips,
                font: config.panel_font_size(),
                corner: config.panel_corner_radius(),
                alpha: config.panel_alpha(),
                position: config.panel_position,
                theme: config.panel_theme,
                color: config.panel_color.clone(),
                title,
                prompt,
            }
        })
    }

    fn content_width(&self) -> f64 {
        self.width - 2.0 * self.pad - 20.0
    }

    fn chip_width(&self) -> f64 {
        (self.width - 2.0 * self.pad - self.chip_gap * (self.columns as f64 - 1.0))
            / self.columns as f64
    }

    fn chip_count(&self) -> usize {
        if !self.chips {
            return 0;
        }
        script::PRESETS.len().min(self.columns * self.rows)
    }
}

thread_local! {
    static PANEL: RefCell<Option<Retained<NSPanel>>> = const { RefCell::new(None) };
    static ROOT: RefCell<Option<Retained<Root>>> = const { RefCell::new(None) };
    static HANDLER: RefCell<Option<Retained<Handler>>> = const { RefCell::new(None) };
    static INPUT: RefCell<Option<Retained<NSTextField>>> = const { RefCell::new(None) };
    static CONSOLE: RefCell<Option<Retained<NSTextView>>> = const { RefCell::new(None) };
    static CHIPS: RefCell<Vec<Retained<Chip>>> = const { RefCell::new(Vec::new()) };
    static MENU: RefCell<Option<Retained<SuggestionList>>> = const { RefCell::new(None) };
    static HISTORY: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Saved command lines from history.txt, oldest first.
    static CMD_HISTORY: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Index into CMD_HISTORY currently shown in the field, or None when the
    /// field holds a fresh draft.
    static HISTORY_CURSOR: Cell<Option<usize>> = const { Cell::new(None) };
    /// The text the user had typed before walking into the history.
    static HISTORY_DRAFT: RefCell<String> = const { RefCell::new(String::new()) };
    static LAYOUT: RefCell<Layout> = RefCell::new(Layout::load());
    /// Whether a line is still running on its worker thread.
    static RUNNING: Cell<bool> = const { Cell::new(false) };
    /// The same flag, with a number that changes on every run. A worker whose
    /// number is stale (its line was cancelled) drops its result.
    static RUN_ID: Cell<u64> = const { Cell::new(0) };
    /// The line that is running, for the header.
    static RUNNING_LINE: RefCell<String> = const { RefCell::new(String::new()) };
    static HINT: RefCell<Option<Retained<NSTextField>>> = const { RefCell::new(None) };
}

fn layout() -> Layout {
    LAYOUT.with(|slot| slot.borrow().clone())
}

fn marker() -> MainThreadMarker {
    MainThreadMarker::new().expect("MacPaws runs on the main thread")
}

/// Writes the header hint: what the keys do, or that a line is running.
fn set_hint(text: &str) {
    HINT.with(|slot| {
        if let Some(hint) = slot.borrow().as_ref() {
            hint.setStringValue(&util::ns(text));
        }
    });
}

fn running_hint() -> String {
    let line = RUNNING_LINE.with(|slot| slot.borrow().clone());
    format!("running · esc stops it · {line}")
}

fn handler() -> Retained<Handler> {
    HANDLER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(unsafe { msg_send![Handler::alloc(marker()), init] });
        }
        slot.as_ref().unwrap().clone()
    })
}

// MARK: - Public API

#[allow(deprecated)]
pub fn show() {
    let mtm = marker();
    let panel = ensure(mtm);
    place_panel(&panel);
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    panel.makeKeyAndOrderFront(None);
    focus_input();
    refresh_command_history();
    HISTORY_CURSOR.set(None);
    HISTORY_DRAFT.with(|draft| draft.borrow_mut().clear());
    refresh_suggestions();
}

pub fn hide() {
    PANEL.with(|slot| {
        if let Some(panel) = slot.borrow().as_ref() {
            panel.orderOut(None);
        }
    });
}

pub fn toggle() {
    let visible = PANEL.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|panel| panel.isVisible())
    });
    if visible {
        hide();
    } else {
        show();
    }
}

/// Rebuilds the panel from the settings file. The console keeps its history,
/// and a visible panel stays visible — just with the new look.
pub fn reload() {
    let was_visible = PANEL.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|panel| panel.isVisible())
    });
    PANEL.with(|slot| {
        if let Some(panel) = slot.borrow_mut().take() {
            panel.orderOut(None);
        }
    });
    ROOT.with(|slot| *slot.borrow_mut() = None);
    INPUT.with(|slot| *slot.borrow_mut() = None);
    CONSOLE.with(|slot| *slot.borrow_mut() = None);
    CHIPS.with(|slot| slot.borrow_mut().clear());
    MENU.with(|slot| *slot.borrow_mut() = None);
    HINT.with(|slot| *slot.borrow_mut() = None);
    LAYOUT.with(|slot| *slot.borrow_mut() = Layout::load());
    if was_visible {
        show();
    } else {
        let mut rebuilt = false;
        PANEL.with(|slot| rebuilt = slot.borrow().is_some());
        let _ = rebuilt;
    }
}

/// Opens the panel and runs one line, used by the bar's right-click menu.
pub fn run_line(line: &str) {
    show();
    set_input(line);
    submit_line(line);
}

pub fn clear_output() {
    HISTORY.with(|history| history.borrow_mut().clear());
    render();
}

pub fn push_output(text: &str) {
    HISTORY.with(|history| {
        let mut history = history.borrow_mut();
        for line in text.lines() {
            history.push(line.to_string());
        }
        let excess = history.len().saturating_sub(HISTORY_LIMIT);
        if excess > 0 {
            history.drain(..excess);
        }
    });
    render();
}

// MARK: - Panel

fn ensure(mtm: MainThreadMarker) -> Retained<NSPanel> {
    if let Some(panel) = PANEL.with(|slot| slot.borrow().clone()) {
        return panel;
    }

    LAYOUT.with(|slot| *slot.borrow_mut() = Layout::load());
    let metrics = layout();
    let handler = handler();
    let root = Root::make(mtm, &handler, &metrics);
    let frame = util::rect(0.0, 0.0, metrics.width, metrics.height);
    root.setFrame(frame);

    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        frame,
        NSWindowStyleMask::Titled | NSWindowStyleMask::FullSizeContentView,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setTitle(&util::ns(&metrics.title));
    panel.setTitlebarAppearsTransparent(true);
    panel.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    panel.setMovableByWindowBackground(true);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(true);
    panel.setFloatingPanel(true);
    panel.setLevel(NSFloatingWindowLevel);
    panel.setHidesOnDeactivate(false);
    panel.setAlphaValue(metrics.alpha);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setContentView(Some(&root));

    PANEL.with(|slot| *slot.borrow_mut() = Some(panel.clone()));
    ROOT.with(|slot| *slot.borrow_mut() = Some(root));
    push_output(script::WELCOME);
    panel
}

/// Puts the panel on the display the pointer is on, at the chosen height.
fn place_panel(panel: &NSPanel) {
    let mtm = marker();
    let metrics = layout();
    let pointer = objc2_app_kit::NSEvent::mouseLocation();
    let screens = NSScreen::screens(mtm);
    let screen = screens
        .iter()
        .find(|screen| util::rect_contains(screen.frame(), pointer))
        .or_else(|| NSScreen::mainScreen(mtm));
    let Some(screen) = screen else { return };
    let visible = screen.visibleFrame();
    let x = visible.origin.x + (visible.size.width - metrics.width) / 2.0;
    let y = match metrics.position {
        PanelPosition::Top => visible.origin.y + visible.size.height - metrics.height - 24.0,
        PanelPosition::Center => visible.origin.y + (visible.size.height - metrics.height) * 0.55,
        PanelPosition::Bottom => visible.origin.y + 24.0,
    };
    panel.setFrame_display(util::rect(x, y, metrics.width, metrics.height), true);
}

// MARK: - Console output

fn render() {
    let text = HISTORY.with(|history| {
        let history = history.borrow();
        let start = history.len().saturating_sub(HISTORY_LIMIT);
        history[start..].join("\n")
    });
    CONSOLE.with(|slot| {
        if let Some(console) = slot.borrow().as_ref() {
            console.setString(&util::ns(&text));
            // NSString counts UTF-16 units, not bytes: scroll past the end of
            // what was just written.
            let length = console.string().length();
            console.scrollRangeToVisible(NSRange::new(length, 0));
        }
    });
}

// MARK: - Input

fn focus_input() {
    let (Some(panel), Some(input)) = (
        PANEL.with(|slot| slot.borrow().clone()),
        INPUT.with(|slot| slot.borrow().clone()),
    ) else {
        return;
    };
    panel.makeFirstResponder(Some(&input));
}

fn set_input(text: &str) {
    INPUT.with(|slot| {
        if let Some(input) = slot.borrow().as_ref() {
            input.setStringValue(&util::ns(text));
        }
    });
}

fn input_text() -> String {
    INPUT.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|input| input.stringValue().to_string())
            .unwrap_or_default()
    })
}

/// Recomputes the popover for what is being typed. Only the command name is
/// completed: once the line has a space in it the popover goes away.
fn refresh_suggestions() {
    let text = input_text();
    let query = text.trim();
    let items = if query.is_empty() || query.contains(char::is_whitespace) {
        Vec::new()
    } else {
        script::suggestions(query, SUGGESTION_ROWS)
    };
    let metrics = layout();
    MENU.with(|slot| {
        if let Some(list) = slot.borrow().as_ref() {
            list.setFrame(util::rect(
                metrics.pad,
                metrics.suggest_y,
                metrics.width - metrics.pad * 2.0,
                items.len() as f64 * SUGGESTION_ROW + 8.0,
            ));
            list.set_items(&items);
        }
    });
}

fn clear_suggestions() {
    MENU.with(|slot| {
        if let Some(list) = slot.borrow().as_ref() {
            list.set_items(&[]);
        }
    });
}

fn chosen_suggestion() -> Option<String> {
    MENU.with(|slot| slot.borrow().as_ref().and_then(|list| list.chosen()))
}

fn move_selection(delta: isize) {
    MENU.with(|slot| {
        if let Some(list) = slot.borrow().as_ref() {
            list.move_selection(delta);
        }
    });
}

/// Puts the highlighted name in the field, with a space so arguments can follow.
/// Returns false when there is nothing highlighted, so Tab can keep its usual
/// job of moving focus.
fn accept_suggestion() -> bool {
    let Some(name) = chosen_suggestion() else {
        return false;
    };
    put_input(&format!("{name} "));
    // The name is complete now, so the popover has nothing left to offer.
    clear_suggestions();
    focus_input();
    true
}

/// Replaces the line and puts the caret at its end. While the field is being
/// edited the field editor owns the text, so writing through it keeps what is
/// on screen and what `stringValue` returns in step.
fn put_input(text: &str) {
    let text = util::ns(text);
    INPUT.with(|slot| {
        let slot = slot.borrow();
        let Some(input) = slot.as_ref() else {
            return;
        };
        match input.currentEditor() {
            Some(editor) => {
                editor.setString(&text);
                editor.setSelectedRange(NSRange::new(text.length(), 0));
            }
            None => input.setStringValue(&text),
        }
    });
}

/// Re-reads history.txt into memory.
fn refresh_command_history() {
    CMD_HISTORY.with(|history| *history.borrow_mut() = script::history_entries());
}

/// Walks one step older in the command history.
fn history_older() {
    if CMD_HISTORY.with(|history| history.borrow().is_empty()) {
        refresh_command_history();
    }
    let entries = CMD_HISTORY.with(|history| history.borrow().clone());
    if entries.is_empty() {
        return;
    }
    match HISTORY_CURSOR.get() {
        None => {
            HISTORY_DRAFT.with(|draft| *draft.borrow_mut() = input_text());
            let index = entries.len().saturating_sub(1);
            HISTORY_CURSOR.set(Some(index));
            set_input(&entries[index]);
        }
        Some(0) => {}
        Some(index) => {
            let index = index - 1;
            HISTORY_CURSOR.set(Some(index));
            set_input(&entries[index]);
        }
    }
    clear_suggestions();
}

/// Walks one step newer, restoring the draft past the newest entry.
fn history_newer() {
    let entries = CMD_HISTORY.with(|history| history.borrow().clone());
    if entries.is_empty() {
        return;
    }
    match HISTORY_CURSOR.get() {
        None => {}
        Some(index) if index + 1 >= entries.len() => {
            let draft = HISTORY_DRAFT.with(|draft| draft.borrow().clone());
            HISTORY_CURSOR.set(None);
            set_input(&draft);
        }
        Some(index) => {
            let index = index + 1;
            HISTORY_CURSOR.set(Some(index));
            set_input(&entries[index]);
        }
    }
    clear_suggestions();
}

/// Runs the text field's contents.
fn submit() {
    // One command at a time. Return is ignored while one runs, and the line is
    // left in the field, so a second Return neither stacks nor loses anything.
    if RUNNING.with(Cell::get) {
        focus_input();
        return;
    }
    // A highlighted suggestion is the command Return runs; with no popover up,
    // Return runs exactly what was typed.
    let line = match chosen_suggestion() {
        Some(name) => name,
        None => input_text().trim().to_string(),
    };
    if line.is_empty() {
        focus_input();
        return;
    }
    // Empty the line and drop the popover before the command runs, so a slow
    // one shows the prompt with nothing stale above it.
    set_input("");
    focus_input();
    submit_line(&line);
}

fn submit_line(line: &str) {
    // Chips and the bar's menu come here directly, so the guard lives here too.
    if RUNNING.with(Cell::get) {
        return;
    }
    clear_suggestions();
    push_output(&format!("{} {line}", layout().prompt));
    // Paint the prompt before the command starts, so the panel never looks
    // stuck and the field is ready for the next line.
    PANEL.with(|slot| {
        if let Some(panel) = slot.borrow().as_ref() {
            panel.displayIfNeeded();
        }
    });
    // History is written now, at submit time, not when a slow command ends.
    script::record_history(line);
    let trimmed = line.trim().to_string();
    CMD_HISTORY.with(|history| {
        let mut history = history.borrow_mut();
        if history.last().map(String::as_str) != Some(trimmed.as_str()) {
            history.push(trimmed);
            if history.len() > 200 {
                let excess = history.len() - 200;
                history.drain(..excess);
            }
        }
    });
    HISTORY_CURSOR.set(None);
    HISTORY_DRAFT.with(|draft| draft.borrow_mut().clear());

    // Every line gets a run number, so a cancelled worker's late result can be
    // told apart from the line that owns the panel now. `script::run` clears
    // the cancel flag itself when the worker starts.
    let run = RUN_ID.with(|counter| {
        counter.set(counter.get() + 1);
        counter.get()
    });
    RUNNING.with(|running| running.set(true));
    RUNNING_LINE.with(|slot| *slot.borrow_mut() = line.to_string());
    set_hint(&running_hint());

    let line = line.to_string();
    std::thread::Builder::new()
        .name("taskbar-command".into())
        .spawn(move || {
            // A panic must still report back: otherwise the panel would stay
            // busy and Return would never work again.
            let output =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| script::run(&line)))
                    .unwrap_or_else(|_| "✕ that command stopped unexpectedly".to_string());
            ui::on_main(move || finish_run(run, &output));
        })
        .expect("taskbar command thread");
}

/// Back on the main thread: the command is over, so show what it printed and
/// let Return work again. A cancelled line no longer owns the panel, so its
/// late result is dropped.
fn finish_run(run: u64, output: &str) {
    if RUN_ID.with(Cell::get) != run {
        return;
    }
    RUNNING.with(|running| running.set(false));
    RUNNING_LINE.with(|slot| slot.borrow_mut().clear());
    set_hint(HINT_IDLE);
    if !output.is_empty() {
        push_output(output);
    }
}

/// Stops the running line. The panel is free at once, so the next command can
/// start; the cancelled worker's result is thrown away when it arrives. A shell
/// command or a plugin is killed. A command already inside another system call
/// (for example `osascript`) ends when that call does.
fn cancel_run() {
    if !RUNNING.with(Cell::get) {
        return;
    }
    cancel::request();
    RUN_ID.with(|counter| counter.set(counter.get() + 1));
    RUNNING.with(|running| running.set(false));
    let line = RUNNING_LINE.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
    set_hint(HINT_IDLE);
    push_output(&format!("⏹ stopped {line}"));
}

/// A chip either runs its snippet or, when the snippet is a template, types it.
fn activate_chip(index: usize) {
    let Some(preset) = script::PRESETS.get(index) else {
        return;
    };
    show();
    if preset.code.contains('<') {
        set_input(preset.code);
        clear_suggestions();
        focus_input();
    } else {
        submit_line(preset.code);
    }
}

// MARK: - Root view

#[derive(Default)]
struct RootIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBCommandRoot"]
    #[ivars = RootIvars]
    struct Root;

    impl Root {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let metrics = layout();
            let radius = metrics.corner;

            util::color(&metrics.color, 0.94).setFill();
            util::rounded(bounds, radius).fill();

            if metrics.theme == PanelTheme::Bar {
                // The user's own bar background, dimmed enough to read text on.
                let clip = util::rounded(bounds, radius);
                let graphics = objc2_app_kit::NSGraphicsContext::currentContext();
                if let Some(context) = graphics.as_ref() {
                    context.saveGraphicsState();
                }
                clip.addClip();
                store::with_config(|config| crate::bar::paint_background(config, bounds, radius));
                util::color("#000000", 0.34).setFill();
                NSBezierPath::fillRect(bounds);
                if let Some(context) = graphics.as_ref() {
                    context.restoreGraphicsState();
                }
            }

            // The input well and the console well.
            util::color("#FFFFFF", 0.07).setFill();
            util::rounded(
                util::rect(
                    metrics.pad,
                    metrics.input_y,
                    metrics.width - metrics.pad * 2.0,
                    metrics.input_h,
                ),
                9.0,
            )
            .fill();
            util::color("#000000", 0.32).setFill();
            util::rounded(
                util::rect(
                    metrics.pad,
                    metrics.out_y,
                    metrics.width - metrics.pad * 2.0,
                    metrics.out_h,
                ),
                10.0,
            )
            .fill();

            if metrics.chips {
                // A hairline above the snippets.
                util::color("#FFFFFF", 0.07).setFill();
                NSBezierPath::fillRect(util::rect(
                    metrics.pad,
                    metrics.chips_title_y - 10.0,
                    metrics.width - metrics.pad * 2.0,
                    1.0,
                ));
            }
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            arrange();
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel(&self, _sender: Option<&AnyObject>) {
            hide();
        }
    }

    unsafe impl NSObjectProtocol for Root {}
);

impl Root {
    fn make(mtm: MainThreadMarker, handler: &Handler, metrics: &Layout) -> Retained<Self> {
        let frame = util::rect(0.0, 0.0, metrics.width, metrics.height);
        let view: Retained<Self> = unsafe { msg_send![Self::alloc(mtm), initWithFrame: frame] };
        view.setFrame(frame);

        let title = label(mtm, &metrics.title, 14.0, true, "#FFFFFF", 0.92);
        place(&view, &title, metrics.pad, metrics.header_y, 260.0, 18.0);

        // The hint doubles as the status line: it says what is running.
        let hint_text = if RUNNING.with(Cell::get) {
            running_hint()
        } else {
            HINT_IDLE.to_string()
        };
        let hint = label(mtm, &hint_text, 10.5, false, "#FFFFFF", 0.40);
        HINT.with(|slot| *slot.borrow_mut() = Some(hint.clone()));
        hint.setAlignment(NSTextAlignment::Right);
        place(
            &view,
            &hint,
            metrics.width - metrics.pad - 240.0,
            metrics.header_y + 2.0,
            240.0,
            16.0,
        );

        let input_font = metrics.font + 2.5;
        let input = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            util::rect(
                metrics.pad + 10.0,
                metrics.input_y + (metrics.input_h - 20.0) / 2.0,
                metrics.content_width(),
                20.0,
            ),
        );
        input.setBezeled(false);
        input.setBordered(false);
        input.setDrawsBackground(false);
        input.setEditable(true);
        input.setSelectable(true);
        input.setFont(Some(&util::font(input_font)));
        input.setTextColor(Some(&util::color("#FFFFFF", 0.95)));
        input.setPlaceholderString(Some(&util::ns("timer 5m tea | notify done")));
        input.setFocusRingType(NSFocusRingType::None);
        unsafe { input.setTarget(Some(util::obj_ref(&**handler))) };
        unsafe { input.setAction(Some(sel!(onRun:))) };
        unsafe { input.setDelegate(Some(ProtocolObject::from_ref(handler))) };
        view.addSubview(&input);
        INPUT.with(|slot| *slot.borrow_mut() = Some(input));

        let (scroll, console) = make_console(mtm, metrics);
        place(
            &view,
            &scroll,
            metrics.pad + 4.0,
            metrics.out_y + 4.0,
            metrics.width - metrics.pad * 2.0 - 8.0,
            metrics.out_h - 8.0,
        );
        CONSOLE.with(|slot| *slot.borrow_mut() = Some(console));

        if metrics.chips {
            let caption = label(mtm, "Snippets", 11.0, true, "#FFFFFF", 0.55);
            place(
                &view,
                &caption,
                metrics.pad,
                metrics.chips_title_y,
                120.0,
                16.0,
            );
            let extra = label(
                mtm,
                "click one to run it, or type help",
                10.5,
                false,
                "#FFFFFF",
                0.36,
            );
            extra.setAlignment(NSTextAlignment::Right);
            place(
                &view,
                &extra,
                metrics.width - metrics.pad - 280.0,
                metrics.chips_title_y + 1.0,
                280.0,
                15.0,
            );

            let mut chips: Vec<Retained<Chip>> = Vec::new();
            for (index, preset) in script::PRESETS
                .iter()
                .take(metrics.chip_count())
                .enumerate()
            {
                let chip = Chip::make(mtm, index, preset);
                view.addSubview(&chip);
                chips.push(chip);
            }
            CHIPS.with(|slot| *slot.borrow_mut() = chips);
        }

        // Added last, so it floats over the console while typing.
        let suggestions = SuggestionList::make(mtm);
        view.addSubview(&suggestions);
        MENU.with(|slot| *slot.borrow_mut() = Some(suggestions));

        arrange();
        view
    }
}

/// Hand layout for the panel's furniture. The panel is fixed once built, so
/// this runs when it is made and whenever the view is resized.
fn arrange() {
    let metrics = layout();
    INPUT.with(|slot| {
        if let Some(input) = slot.borrow().as_ref() {
            input.setFrame(util::rect(
                metrics.pad + 10.0,
                metrics.input_y + (metrics.input_h - 20.0) / 2.0,
                metrics.content_width(),
                20.0,
            ));
        }
    });
    CONSOLE.with(|slot| {
        if let Some(console) = slot.borrow().as_ref() {
            console.setMaxSize(util::size(metrics.content_width(), f64::MAX));
        }
    });
    CHIPS.with(|chips| {
        let chips = chips.borrow();
        if chips.is_empty() {
            return;
        }
        let width = metrics.chip_width();
        for (index, chip) in chips.iter().enumerate() {
            let column = index % metrics.columns;
            let row = index / metrics.columns;
            let x = metrics.pad + column as f64 * (width + metrics.chip_gap);
            let y = metrics.chips_y + row as f64 * (metrics.chip_h + metrics.chip_gap);
            chip.setFrame(util::rect(x, y, width, metrics.chip_h));
            chip.layout_by_hand();
        }
    });
}

fn make_console(
    mtm: MainThreadMarker,
    metrics: &Layout,
) -> (Retained<NSScrollView>, Retained<NSTextView>) {
    let frame = util::rect(
        metrics.pad + 4.0,
        metrics.out_y + 4.0,
        metrics.width - metrics.pad * 2.0 - 8.0,
        metrics.out_h - 8.0,
    );
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(false);
    scroll.setAutohidesScrollers(true);
    scroll.setBorderType(NSBorderType::NoBorder);

    let console = NSTextView::initWithFrame(
        NSTextView::alloc(mtm),
        util::rect(0.0, 0.0, metrics.content_width(), metrics.out_h - 8.0),
    );
    console.setEditable(false);
    console.setSelectable(true);
    console.setRichText(false);
    console.setDrawsBackground(false);
    console.setFont(Some(&util::mono_font(metrics.font)));
    console.setTextColor(Some(&util::color("#FFFFFF", 0.86)));
    console.setTextContainerInset(util::size(2.0, 4.0));
    console.setVerticallyResizable(true);
    console.setHorizontallyResizable(false);
    console.setMinSize(util::size(0.0, 0.0));
    console.setMaxSize(util::size(metrics.content_width(), f64::MAX));
    unsafe {
        if let Some(container) = console.textContainer() {
            container.setWidthTracksTextView(true);
            container.setContainerSize(util::size(metrics.content_width(), f64::MAX));
        }
    }
    scroll.setDocumentView(Some(&console));
    (scroll, console)
}

fn label(
    mtm: MainThreadMarker,
    text: &str,
    size: f64,
    bold: bool,
    hex: &str,
    alpha: f64,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&util::ns(text), mtm);
    let font = if bold {
        util::bold_font(size)
    } else {
        util::font(size)
    };
    field.setFont(Some(&font));
    field.setTextColor(Some(&util::color(hex, alpha)));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field
}

fn place(parent: &NSView, view: &NSView, x: f64, y: f64, width: f64, height: f64) {
    view.setFrame(util::rect(x, y, width, height));
    parent.addSubview(view);
}

// MARK: - Suggestions

#[derive(Default)]
struct SuggestionIvars {
    items: RefCell<Vec<script::Suggestion>>,
    labels: RefCell<Vec<Retained<NSTextField>>>,
    selected: Cell<usize>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBCommandSuggestions"]
    #[ivars = SuggestionIvars]
    struct SuggestionList;

    impl SuggestionList {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            util::color("#0B0B10", 0.97).setFill();
            util::rounded(bounds, 10.0).fill();
            let outline = util::rounded(bounds, 10.0);
            outline.setLineWidth(1.0);
            util::color("#FFFFFF", 0.16).setStroke();
            outline.stroke();

            if self.ivars().items.borrow().is_empty() {
                return;
            }
            let selected = self.ivars().selected.get() as f64;
            util::color("#FFFFFF", 0.10).setFill();
            util::rounded(
                util::rect(
                    4.0,
                    4.0 + selected * SUGGESTION_ROW,
                    bounds.size.width - 8.0,
                    SUGGESTION_ROW - 2.0,
                ),
                7.0,
            )
            .fill();
        }
    }

    unsafe impl NSObjectProtocol for SuggestionList {}
);

impl SuggestionList {
    fn make(mtm: MainThreadMarker) -> Retained<Self> {
        let view: Retained<Self> =
            unsafe { msg_send![Self::alloc(mtm), initWithFrame: util::rect(0.0, 0.0, 0.0, 0.0)] };
        view.setHidden(true);
        view
    }

    /// Rebuilds the rows; an empty slice hides the popover.
    fn set_items(&self, items: &[script::Suggestion]) {
        let mtm = marker();
        for row in self.ivars().labels.borrow_mut().drain(..) {
            row.removeFromSuperview();
        }
        {
            let mut stored = self.ivars().items.borrow_mut();
            stored.clear();
            stored.extend_from_slice(items);
        }
        let width = (self.bounds().size.width - 28.0).max(0.0);
        {
            let mut labels = self.ivars().labels.borrow_mut();
            for (index, item) in items.iter().enumerate() {
                let text = format!("{:<12} {}", item.name, item.detail);
                let row = label(mtm, &text, 11.0, false, "#FFFFFF", 0.72);
                row.setFont(Some(&util::mono_font(11.0)));
                self.addSubview(&row);
                row.setFrame(util::rect(
                    14.0,
                    4.0 + index as f64 * SUGGESTION_ROW + 3.0,
                    width,
                    16.0,
                ));
                labels.push(row);
            }
        }
        self.select(0);
        self.setHidden(items.is_empty());
    }

    fn select(&self, index: usize) {
        self.ivars().selected.set(index);
        for (position, row) in self.ivars().labels.borrow().iter().enumerate() {
            let alpha = if position == index { 0.98 } else { 0.72 };
            row.setTextColor(Some(&util::color("#FFFFFF", alpha)));
        }
        self.setNeedsDisplay(true);
    }

    fn move_selection(&self, delta: isize) {
        let count = self.len();
        if count == 0 {
            return;
        }
        let current = self.ivars().selected.get() as isize;
        self.select((current + delta).rem_euclid(count as isize) as usize);
    }

    fn len(&self) -> usize {
        self.ivars().items.borrow().len()
    }

    fn chosen(&self) -> Option<String> {
        let items = self.ivars().items.borrow();
        items
            .get(self.ivars().selected.get())
            .map(|item| item.name.clone())
    }
}

// MARK: - Chips

#[derive(Default)]
struct ChipIvars {
    index: Cell<usize>,
    hovered: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[name = "TBCommandChip"]
    #[ivars = ChipIvars]
    struct Chip;

    impl Chip {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let hovered = self.ivars().hovered.get();
            util::color("#FFFFFF", if hovered { 0.15 } else { 0.06 }).setFill();
            util::rounded(bounds, 8.0).fill();

            let outline = util::rounded(bounds, 8.0);
            outline.setLineWidth(1.0);
            util::color("#FFFFFF", if hovered { 0.24 } else { 0.10 }).setStroke();
            outline.stroke();
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            self.layout_by_hand();
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            for area in self.trackingAreas().iter() {
                self.removeTrackingArea(&area);
            }
            let options = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    options,
                    Some(util::obj_ref(self)),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &objc2_app_kit::NSEvent) {
            self.ivars().hovered.set(true);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &objc2_app_kit::NSEvent) {
            self.ivars().hovered.set(false);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &objc2_app_kit::NSEvent) {
            activate_chip(self.ivars().index.get());
        }
    }

    unsafe impl NSObjectProtocol for Chip {}
);

impl Chip {
    fn make(mtm: MainThreadMarker, index: usize, preset: &Preset) -> Retained<Self> {
        let metrics = layout();
        let frame = util::rect(0.0, 0.0, metrics.chip_width(), metrics.chip_h);
        let view: Retained<Self> = unsafe { msg_send![Self::alloc(mtm), initWithFrame: frame] };
        view.ivars().index.set(index);

        let caption = label(mtm, preset.label, 11.0, false, "#FFFFFF", 0.86);
        caption.setAlignment(NSTextAlignment::Center);
        view.addSubview(&caption);
        view.layout_by_hand();
        view
    }

    /// Frames are set by hand here, so the label is placed by hand too rather
    /// than waiting for an `-layout` pass that a plain frame change may not
    /// trigger.
    fn layout_by_hand(&self) {
        let bounds = self.bounds();
        for sub in self.subviews().iter() {
            sub.setFrame(util::rect(
                8.0,
                (bounds.size.height - 15.0) / 2.0,
                (bounds.size.width - 16.0).max(0.0),
                15.0,
            ));
        }
    }
}

// MARK: - Actions

#[derive(Default)]
struct HandlerIvars;

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TBCommandHandler"]
    #[ivars = HandlerIvars]
    struct Handler;

    impl Handler {
        #[unsafe(method(onRun:))]
        fn on_run(&self, _sender: &AnyObject) {
            submit();
        }

        #[unsafe(method(controlTextDidChange:))]
        fn text_did_change(&self, _notification: &NSNotification) {
            refresh_suggestions();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn command_by_selector(
            &self,
            _control: &NSControl,
            _text_view: &NSTextView,
            command: Sel,
        ) -> objc2::runtime::Bool {
            use objc2::runtime::Bool;
            // The popover never holds an empty list without being hidden, so a
            // highlighted row and a visible popover are the same thing.
            let showing = chosen_suggestion().is_some();
            if command == sel!(moveDown:) {
                if !showing {
                    let has_history = !CMD_HISTORY.with(|history| history.borrow().is_empty())
                        || !script::history_entries().is_empty();
                    if has_history {
                        if CMD_HISTORY.with(|history| history.borrow().is_empty()) {
                            refresh_command_history();
                        }
                        history_newer();
                        return Bool::YES;
                    }
                    return Bool::NO;
                }
                move_selection(1);
                return Bool::YES;
            }
            if command == sel!(moveUp:) {
                if !showing {
                    if CMD_HISTORY.with(|history| history.borrow().is_empty()) {
                        refresh_command_history();
                    }
                    if !CMD_HISTORY.with(|history| history.borrow().is_empty()) {
                        history_older();
                        return Bool::YES;
                    }
                    return Bool::NO;
                }
                move_selection(-1);
                return Bool::YES;
            }
            if command == sel!(insertTab:) {
                return accept_suggestion().into();
            }
            if command == sel!(insertNewline:) || command == sel!(insertReturn:) {
                submit();
                return Bool::YES;
            }
            if command == sel!(cancelOperation:) && showing {
                // First Escape dismisses the popover; the next closes the panel.
                clear_suggestions();
                return Bool::YES;
            }
            if command == sel!(cancelOperation:) && RUNNING.with(Cell::get) {
                // Escape stops a line that is taking too long instead of
                // closing the panel, so its output is still readable.
                cancel_run();
                return Bool::YES;
            }
            Bool::NO
        }
    }

    unsafe impl NSObjectProtocol for Handler {}
    unsafe impl NSControlTextEditingDelegate for Handler {}
    unsafe impl NSTextFieldDelegate for Handler {}
);
