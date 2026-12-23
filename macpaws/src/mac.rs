//! The macOS app shell: NSApplication, the menu bar, and the user's keys.
//!
//! Everything visual lives in `bar`, `cmdbar` and `settings`; this file only
//! turns the app on, builds the menus, and routes the shortcuts the user bound
//! with `bind` to the command panel.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use core::ptr::NonNull;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSEventModifierFlags,
    NSMenu, NSMenuItem,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSTimer};

use crate::shortcuts as chords;
use crate::util;
use crate::{apps, bar, cmdbar, dock, docks, settings, store};

const ACTIONS: &str = "Actions";

thread_local! {
    static DELEGATE: RefCell<Option<Retained<AppDelegate>>> = const { RefCell::new(None) };
    static SHORTCUT_HANDLER: RefCell<Option<Retained<ShortcutHandler>>> =
        const { RefCell::new(None) };
}

static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--restore-dock") {
        crate::dock::restore();
        println!("dock restored");
        return;
    }
    if args.first().map(String::as_str) == Some("--diagnostics") {
        println!("{}", crate::script::run("diagnostics"));
        return;
    }
    let mtm = MainThreadMarker::new().expect("MacPaws must start on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let delegate = AppDelegate::new(mtm);
    DELEGATE.with(|slot| *slot.borrow_mut() = Some(delegate.clone()));
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

    build_menu(mtm);
    // Put the Dock back if a previous run died without cleaning up, before
    // anything else touches it. `restore` is a no-op when none was borrowed.
    dock::restore();
    install_shortcuts();
    watch_quit_signals();
    app.run();
}

// MARK: - Quit signals

/// SIGINT and SIGTERM quit the way the menu's Quit does, so `will_terminate`
/// still puts the Dock back. Only SIGKILL skips that, and it leaves the backup
/// on disk for the next launch.
///
/// No libdispatch: a worker thread blocks in `sigwait` and sets a flag, and
/// the main thread's timer turns that flag into an AppKit `terminate` call.
fn watch_quit_signals() {
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;

    // Block these signals in the main thread; worker threads inherit this mask.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, SIGINT);
        libc::sigaddset(&mut set, SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        libc::signal(SIGINT, libc::SIG_IGN);
        libc::signal(SIGTERM, libc::SIG_IGN);
    }

    // Worker thread: wait for a signal, then ask the main thread to quit.
    std::thread::spawn(move || {
        let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
        unsafe {
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, SIGINT);
            libc::sigaddset(&mut set, SIGTERM);
        }
        let mut sig: i32 = 0;
        if unsafe { libc::sigwait(&set, &mut sig) } == 0 {
            QUIT_REQUESTED.store(true, Ordering::SeqCst);
        }
    });

    // Main-thread timer: turn the flag into an AppKit quit.
    if MainThreadMarker::new().is_some() {
        let block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
            if QUIT_REQUESTED.load(Ordering::SeqCst) {
                if let Some(mtm) = MainThreadMarker::new() {
                    NSApplication::sharedApplication(mtm).terminate(None);
                }
            }
        });
        // The run loop retains the scheduled timer, so no handle is needed.
        let _timer =
            unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.25, true, &block) };
    }
}

// MARK: - Delegate

#[derive(Default)]
struct DelegateIvars;

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TBAppDelegate"]
    #[ivars = DelegateIvars]
    struct AppDelegate;

    impl AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            bar::start(mtm);
            docks::reload();
            dock::apply(store::current().dock);
            apps::observe_changes(bar::refresh);
            install_shortcuts();
            if !store::current().intro_shown {
                settings::show();
            }
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            settings::close();
            store::flush();
            dock::restore();
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn after_last_window(&self, _sender: &NSApplication) -> bool {
            // The bar lives on after its windows close.
            false
        }

        #[unsafe(method(showCommands:))]
        fn show_commands(&self, _sender: Option<&AnyObject>) {
            cmdbar::toggle();
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            settings::show();
        }

        #[unsafe(method(openLiveMac:))]
        fn open_live_mac(&self, _sender: Option<&AnyObject>) {
            let Some(mtm) = MainThreadMarker::new() else { return; };
            if let Err(err) = livelymac::ui::start(mtm) {
                eprintln!("LiveMac: {err}");
            }
        }

        #[unsafe(method(showTheBar:))]
        fn show_the_bar(&self, _sender: Option<&AnyObject>) {
            bar::show();
        }

        #[unsafe(method(hideTheBar:))]
        fn hide_the_bar(&self, _sender: Option<&AnyObject>) {
            bar::hide();
        }

        #[unsafe(method(commandHelp:))]
        fn command_help(&self, _sender: Option<&AnyObject>) {
            cmdbar::run_line("help");
        }

        #[unsafe(method(showAbout:))]
        fn show_about(&self, _sender: Option<&AnyObject>) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let app = NSApplication::sharedApplication(mtm);
            // The plain panel, so no options dictionary has to be built.
            let _: () = unsafe { msg_send![&*app, orderFrontStandardAboutPanel] };
        }

        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: Option<&AnyObject>) {
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).terminate(None);
            }
        }
    }

    unsafe impl NSObjectProtocol for AppDelegate {}
);

unsafe impl NSApplicationDelegate for AppDelegate {}

impl AppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

fn delegate() -> Option<Retained<AppDelegate>> {
    DELEGATE.with(|slot| slot.borrow().clone())
}

// MARK: - Shortcut menu

#[derive(Default)]
struct ShotIvars;

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TBShortcutHandler"]
    #[ivars = ShotIvars]
    struct ShortcutHandler;

    impl ShortcutHandler {
        #[unsafe(method(toggleDock:))]
        fn toggle_dock(&self, sender: &AnyObject) {
            let tag: isize = unsafe { msg_send![sender, tag] };
            if tag >= 0 {
                docks::toggle(tag as usize);
            }
        }

        #[unsafe(method(runShortcut:))]
        fn run_shortcut(&self, sender: &AnyObject) {
            let tag: isize = unsafe { msg_send![sender, tag] };
            let command = store::with_config(|config| {
                config
                    .shortcuts
                    .get(tag.max(0) as usize)
                    .map(|shot| shot.command.clone())
            });
            if let Some(command) = command {
                if !command.trim().is_empty() {
                    cmdbar::run_line(&command);
                }
            }
        }

        #[unsafe(method(editKeys:))]
        fn edit_keys(&self, _sender: &AnyObject) {
            settings::show();
        }
    }

    unsafe impl NSObjectProtocol for ShortcutHandler {}
);

impl ShortcutHandler {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

fn shortcut_handler(mtm: MainThreadMarker) -> Retained<ShortcutHandler> {
    SHORTCUT_HANDLER.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.get_or_insert_with(|| ShortcutHandler::new(mtm))
            .clone()
    })
}

/// Rebuilds the Actions menu from the config. Called at launch, and again by
/// `bind`/`unbind` so a new key works the moment it is typed.
pub fn install_shortcuts() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(main_menu) = app.mainMenu() else {
        return;
    };

    let mut index = 0;
    while index < main_menu.numberOfItems() {
        let ours = main_menu
            .itemAtIndex(index)
            .map(|item| item.title().to_string() == ACTIONS)
            .unwrap_or(false);
        if ours {
            main_menu.removeItemAtIndex(index);
        } else {
            index += 1;
        }
    }

    let root = menu_item(mtm, ACTIONS, None, "");
    let submenu = NSMenu::new(mtm);
    let handler = shortcut_handler(mtm);
    let list = store::current().shortcuts;

    for (position, shot) in list.iter().enumerate() {
        let Ok(chord) = chords::parse(&shot.keys) else {
            continue;
        };
        if shot.command.trim().is_empty() {
            continue;
        }
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &util::ns(&shot.menu_title()),
                Some(sel!(runShortcut:)),
                &util::ns(&chord.equivalent()),
            )
        };
        item.setKeyEquivalentModifierMask(modifier_mask(chord));
        item.setTag(position as isize);
        unsafe { item.setTarget(Some(util::obj_ref(&*handler))) };
        submenu.addItem(&item);
    }

    if list.is_empty() {
        let hint = menu_item(mtm, "No keys yet — type `bind` in the panel", None, "");
        hint.setEnabled(false);
        submenu.addItem(&hint);
    }

    // One entry per extra dock that has a key of its own.
    for (index, dock) in store::current().docks.iter().enumerate() {
        if dock.shortcut.trim().is_empty() {
            continue;
        }
        let Ok(chord) = chords::parse(&dock.shortcut) else {
            continue;
        };
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &util::ns(&format!("Dock: {}", dock.name)),
                Some(sel!(toggleDock:)),
                &util::ns(&chord.equivalent()),
            )
        };
        item.setKeyEquivalentModifierMask(modifier_mask(chord));
        item.setTag(index as isize);
        unsafe { item.setTarget(Some(util::obj_ref(&*handler))) };
        submenu.addItem(&item);
    }
    submenu.addItem(&NSMenuItem::separatorItem(mtm));
    let edit = menu_item(mtm, "Edit keys…", Some(sel!(editKeys:)), "");
    unsafe { edit.setTarget(Some(util::obj_ref(&*handler))) };
    submenu.addItem(&edit);

    root.setSubmenu(Some(&submenu));
    main_menu.addItem(&root);
}

fn modifier_mask(chord: chords::Chord) -> NSEventModifierFlags {
    let mut mask = NSEventModifierFlags::empty();
    if chord.command {
        mask |= NSEventModifierFlags::Command;
    }
    if chord.shift {
        mask |= NSEventModifierFlags::Shift;
    }
    if chord.option {
        mask |= NSEventModifierFlags::Option;
    }
    if chord.control {
        mask |= NSEventModifierFlags::Control;
    }
    mask
}

// MARK: - Menu

fn build_menu(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    let main = NSMenu::new(mtm);

    // MacPaws
    let app_item = menu_item(mtm, "MacPaws", None, "");
    let app_menu = NSMenu::new(mtm);
    let about = menu_item(mtm, "About MacPaws", Some(sel!(showAbout:)), "");
    let settings_item = menu_item(mtm, "Settings…", Some(sel!(openSettings:)), ",");
    let hide = menu_item(mtm, "Hide MacPaws", Some(sel!(hide:)), "h");
    let quit = menu_item(mtm, "Quit MacPaws", Some(sel!(quitApp:)), "q");
    for item in [&about, &settings_item, &quit] {
        target_delegate(item);
    }
    for item in [&about, &settings_item, &hide, &quit] {
        app_menu.addItem(item);
        if item == &settings_item {
            app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
    }
    app_item.setSubmenu(Some(&app_menu));
    main.addItem(&app_item);

    // Edit: the command panel is a text field, so these must exist.
    let edit_item = menu_item(mtm, "Edit", None, "");
    let edit_menu = NSMenu::new(mtm);
    for (title, action, key) in [
        ("Undo", sel!(undo:), "z"),
        ("Redo", sel!(redo:), "Z"),
        ("Cut", sel!(cut:), "x"),
        ("Copy", sel!(copy:), "c"),
        ("Paste", sel!(paste:), "v"),
        ("Select All", sel!(selectAll:), "a"),
    ] {
        edit_menu.addItem(&menu_item(mtm, title, Some(action), key));
    }
    edit_item.setSubmenu(Some(&edit_menu));
    main.addItem(&edit_item);

    // Window
    let window_item = menu_item(mtm, "Window", None, "");
    let window_menu = NSMenu::new(mtm);
    window_menu.addItem(&menu_item(
        mtm,
        "Minimize",
        Some(sel!(performMiniaturize:)),
        "m",
    ));
    window_menu.addItem(&menu_item(mtm, "Zoom", Some(sel!(performZoom:)), ""));
    window_item.setSubmenu(Some(&window_menu));
    main.addItem(&window_item);

    // Task Bar
    let commands_item = menu_item(mtm, "Task Bar", None, "");
    let commands_menu = NSMenu::new(mtm);
    let panel = menu_item(mtm, "Command Panel…", Some(sel!(showCommands:)), "k");
    let help = menu_item(mtm, "Command Help", Some(sel!(commandHelp:)), "/");
    let show = menu_item(mtm, "Show the Bar", Some(sel!(showTheBar:)), "");
    let hide_bar = menu_item(mtm, "Hide the Bar", Some(sel!(hideTheBar:)), "");
    let settings_again = menu_item(mtm, "Settings…", Some(sel!(openSettings:)), ",");
    let live_mac = menu_item(mtm, "LiveMac Library", Some(sel!(openLiveMac:)), "");
    for item in [&panel, &help, &show, &hide_bar, &settings_again, &live_mac] {
        target_delegate(item);
    }
    help.setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    for item in [&panel, &help, &show, &hide_bar, &live_mac] {
        commands_menu.addItem(item);
    }
    commands_menu.addItem(&NSMenuItem::separatorItem(mtm));
    commands_menu.addItem(&settings_again);
    commands_item.setSubmenu(Some(&commands_menu));
    main.addItem(&commands_item);

    app.setMainMenu(Some(&main));
}

fn target_delegate(item: &NSMenuItem) {
    if let Some(delegate) = delegate() {
        unsafe { item.setTarget(Some(util::obj_ref(&*delegate))) };
    }
}

fn menu_item(
    mtm: MainThreadMarker,
    title: &str,
    action: Option<Sel>,
    key: &str,
) -> Retained<NSMenuItem> {
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &util::ns(title),
            action,
            &util::ns(key),
        )
    }
}
