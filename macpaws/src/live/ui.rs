//! The library window: a web view for the interface, Rust for the actions.
//!
//! The page is local.  It talks to Rust through one script message handler and
//! receives fresh state back.  No network page runs in this window.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::UNIX_EPOCH;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSAutoresizingMaskOptions,
    NSBackingStoreType, NSMenu, NSMenuItem, NSOpenPanel, NSWindow, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSJSONSerialization, NSJSONWritingOptions, NSNotification, NSObject, NSObjectProtocol,
    NSOperationQueue, NSPoint, NSRect, NSSize, NSTimer, NSURL,
};
use objc2_web_kit::{
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKWebView,
    WKWebViewConfiguration,
};

use super::engine::WallpaperEngine;
use super::library;
use super::lockscreen;
use super::login::LoginItem;
use super::mac::{as_any, ns, url_from_path, url_from_string};
use super::models::{WallpaperItem, FIT_LABELS, PRESETS};
use super::sessions::{encode_jpeg, small_image, video_thumbnail};
use super::store::{EngineHooks, Options, WallpaperStore};

const ALLOWED_LINK_HOSTS: &[&str] = &[
    "livelywallpaper.net",
    "wallpaperengine.space",
    "wallpaperengine.io",
    "steamcommunity.com",
    "steampowered.com",
];

const THUMB_CACHE_MAX: usize = 64;

fn ui_dir() -> Option<PathBuf> {
    if let Ok(resources) = std::env::var("LIVEMAC_RESOURCES") {
        let folder = Path::new(&resources).join("ui");
        if folder.join("index.html").is_file() {
            return Some(folder);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for parent in exe.ancestors().skip(1).take(6) {
            for candidate in [
                parent.join("App").join("ui"),
                parent.join("Resources").join("ui"),
            ] {
                if candidate.join("index.html").is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    let folder = PathBuf::from("App/ui");
    if folder.join("index.html").is_file() {
        return Some(folder);
    }
    None
}

fn thumb_key_of(
    item: &WallpaperItem,
    cache: Option<&mut HashMap<String, Option<String>>>,
) -> Option<String> {
    if item.kind == "preset" || item.is_remote() {
        return None;
    }
    let mut cache = cache;
    if let Some(cache) = cache.as_deref() {
        if let Some(value) = cache.get(&item.id) {
            return value.clone();
        }
    }
    let key = std::fs::metadata(&item.source).ok().and_then(|meta| {
        let time = meta
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some(format!("{}|{}|{}", item.source, time, meta.len()))
    });
    if let Some(cache) = cache.as_deref_mut() {
        cache.insert(item.id.clone(), key.clone());
    }
    key
}

struct UiShared {
    store: Rc<RefCell<WallpaperStore>>,
    me: Weak<RefCell<UiShared>>,
    window: Option<Retained<NSWindow>>,
    web: Option<Retained<WKWebView>>,
    bridge: Option<Retained<Bridge>>,
    page_root: String,
    page_ready: bool,
    pending_toast: Option<String>,
    thumbs: HashMap<String, String>,
    sent_thumbs: HashSet<String>,
    failed_thumbs: HashSet<String>,
    importing: bool,
    installing_saver: bool,
    pump_scheduled: bool,
    import_rx: Option<Receiver<(Vec<WallpaperItem>, Vec<String>)>>,
    saver_rx: Option<Receiver<Result<(), String>>>,
    tick_timer: Option<Retained<NSTimer>>,
}

impl UiShared {
    fn new(store: Rc<RefCell<WallpaperStore>>, me: Weak<RefCell<UiShared>>) -> Self {
        Self {
            store,
            me,
            window: None,
            web: None,
            bridge: None,
            page_root: String::new(),
            page_ready: false,
            pending_toast: None,
            thumbs: HashMap::new(),
            sent_thumbs: HashSet::new(),
            failed_thumbs: HashSet::new(),
            importing: false,
            installing_saver: false,
            pump_scheduled: false,
            import_rx: None,
            saver_rx: None,
            tick_timer: None,
        }
    }

    // ---------------------------------------------------------- window
    fn show(&mut self) {
        if let Some(window) = &self.window {
            window.makeKeyAndOrderFront(None);
        }
        let mtm = MainThreadMarker::new().expect("main thread");
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        self.send_state();
    }

    fn reload_page(&mut self) {
        // Nothing is listening until the new page is ready, so send every
        // preview again.  This also recovers the ones a crash lost.
        self.page_ready = false;
        self.sent_thumbs.clear();
        self.failed_thumbs.clear();
        if let Some(web) = &self.web {
            unsafe { web.reload() };
        }
    }

    fn page_loaded(&mut self) {
        // A fresh page holds no previews, so send them again.
        if !self.page_ready {
            self.sent_thumbs.clear();
        }
        self.page_ready = true;
        if let Some(text) = self.pending_toast.take() {
            self.toast(&text);
        }
        self.send_state();
    }

    fn allow_navigation(&self, url: &NSURL) -> bool {
        if !url.isFileURL() {
            return false;
        }
        let Some(path) = url.path() else { return false };
        let path = path.to_string();
        let Ok(real) = std::fs::canonicalize(&path) else {
            return false;
        };
        let Ok(root) = std::fs::canonicalize(&self.page_root) else {
            return false;
        };
        real == root || real.starts_with(&root)
    }

    fn allow_navigation_for_action(&self, action: &WKNavigationAction) -> bool {
        let request = unsafe { action.request() };
        match request.URL() {
            Some(url) => self.allow_navigation(&url),
            None => false,
        }
    }

    // ---------------------------------------------------------- messages
    fn handle(&mut self, body: serde_json::Value, mtm: MainThreadMarker) {
        let command = body
            .get("cmd")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        match command {
            "ready" => self.page_loaded(),
            "activate" => {
                let id = body.get("id").and_then(serde_json::Value::as_str);
                if let Some(item) = self.find(id) {
                    if !self.store.borrow_mut().activate(&item) {
                        self.toast(&format!(
                            "Could not show \"{}\". Check the address or the file.",
                            item.name
                        ));
                    }
                }
                self.send_state();
            }
            "remove" => {
                let id = body.get("id").and_then(serde_json::Value::as_str);
                if let Some(item) = self.find(id) {
                    self.store.borrow_mut().remove(&item);
                }
                self.send_state();
            }
            "setting" => {
                if let Some(name) = body.get("name").and_then(serde_json::Value::as_str) {
                    let value = body
                        .get("value")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    self.store.borrow_mut().set_setting(name, &value);
                }
                self.send_state();
            }
            "pause" => {
                let paused = self.store.borrow().paused;
                self.store
                    .borrow_mut()
                    .set_setting("paused", &serde_json::json!(!paused));
                self.send_state();
            }
            "next" => {
                self.store.borrow_mut().cycle_next();
                self.send_state();
            }
            "addFile" => self.add_file(mtm),
            "addWeb" => {
                let url = body
                    .get("url")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let result = self.store.borrow_mut().add_web_wallpaper(url);
                if let Err(error) = result {
                    self.toast(&error.0);
                }
                self.send_state();
            }
            "importPack" => {
                let mode = body
                    .get("mode")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("both");
                self.import_pack(mode, mtm);
            }
            "openLink" => {
                let url = body
                    .get("url")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                self.open_link(url);
            }
            "installSaver" => self.install_saver(mtm),
            "quit" => {
                NSApplication::sharedApplication(mtm).terminate(None);
            }
            _ => {}
        }
    }

    fn find(&self, id: Option<&str>) -> Option<WallpaperItem> {
        let id = id?;
        self.store
            .borrow()
            .items
            .iter()
            .find(|row| row.id == id)
            .cloned()
    }

    // ---------------------------------------------------------- actions
    fn add_file(&mut self, mtm: MainThreadMarker) {
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setAllowsMultipleSelection(false);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        if panel.runModal() != 1 {
            return;
        }
        let urls = panel.URLs();
        let Some(url) = urls.to_vec().into_iter().next() else {
            return;
        };
        let Some(path) = url.path().map(|value| value.to_string()) else {
            return;
        };
        let result = self.store.borrow_mut().import_file(&path);
        match result {
            Ok(_) => self.send_state(),
            Err(error) => self.toast(&error.0),
        }
    }

    fn import_pack(&mut self, mode: &str, mtm: MainThreadMarker) {
        // Ask first: the user must not pick files that this run cannot copy.
        if self.importing {
            self.toast("An install is already running. Wait for it to finish.");
            return;
        }
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setAllowsMultipleSelection(true);
        panel.setCanChooseFiles(mode != "folders");
        panel.setCanChooseDirectories(mode != "files");
        let message = if mode == "files" {
            "Choose a Lively .zip pack."
        } else if mode == "folders" {
            "Choose a Wallpaper Engine project folder."
        } else {
            "Choose a Lively .zip pack, or a Wallpaper Engine project folder."
        };
        panel.setMessage(Some(&ns(message)));
        if panel.runModal() != 1 {
            return;
        }
        let paths: Vec<String> = panel
            .URLs()
            .to_vec()
            .into_iter()
            .filter_map(|url| url.path().map(|value| value.to_string()))
            .collect();
        if paths.is_empty() {
            return;
        }
        // The copy can take a long time.  Do it off the main thread, or the
        // window does not draw and looks frozen.
        self.importing = true;
        self.toast("Installing… A large pack can take a while.");
        let support = self
            .store
            .borrow()
            .support_dir
            .to_string_lossy()
            .into_owned();
        let (tx, rx) = mpsc::channel();
        self.import_rx = Some(rx);
        thread::spawn(move || {
            let result = library::import_contents(&paths, Path::new(&support));
            let _ = tx.send(result);
        });
        self.ensure_tick();
    }

    fn finish_import(&mut self, items: Vec<WallpaperItem>, notes: Vec<String>) {
        self.importing = false;
        // Count what stayed: the store drops an item it cannot show.
        let count = if items.is_empty() {
            0
        } else {
            self.store.borrow_mut().add_imported(items.clone())
        };
        let done = format!(
            "Installed {} wallpaper{}.",
            count,
            if count == 1 { "" } else { "s" }
        );
        if !notes.is_empty() && count > 0 {
            // Say what worked and what did not, in one message.
            self.toast(&format!("{done}\n\n{}", notes.join("\n\n")));
        } else if !notes.is_empty() {
            self.toast(&notes.join("\n\n"));
        } else if items.is_empty() {
            self.toast("No wallpaper was found. Choose a Lively .zip or a project folder.");
        } else if count == 0 {
            self.toast("The wallpaper could not be shown. Check that it plays.");
        } else {
            self.toast(&done);
        }
        self.send_state();
    }

    fn install_saver(&mut self, _mtm: MainThreadMarker) {
        // Copy the saver off the main thread: codesign can take a while.
        if self.installing_saver {
            self.toast("The screen saver is already being installed.");
            return;
        }
        self.installing_saver = true;
        self.toast("Installing the screen saver…");
        let support = self
            .store
            .borrow()
            .support_dir
            .to_string_lossy()
            .into_owned();
        let (tx, rx) = mpsc::channel();
        self.saver_rx = Some(rx);
        thread::spawn(move || {
            let result = lockscreen::install(Path::new(&support));
            let _ = tx.send(result);
        });
        self.ensure_tick();
    }

    fn finish_saver(&mut self, result: Result<(), String>) {
        self.installing_saver = false;
        match result {
            Ok(()) => self.toast("The screen saver is installed. Choose it in System Settings."),
            Err(error) => self.toast(&error),
        }
        // The button text depends on the new state.
        self.send_state();
    }

    fn ensure_tick(&mut self) {
        if self.tick_timer.is_some() {
            return;
        }
        let Some(me) = self.me.upgrade() else { return };
        let block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
            if let Ok(mut state) = me.try_borrow_mut() {
                state.poll_workers();
            }
        });
        let timer =
            unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.05, true, &block) };
        self.tick_timer = Some(timer);
    }

    fn poll_workers(&mut self) {
        if let Some(rx) = self.import_rx.take() {
            match rx.try_recv() {
                Ok((items, notes)) => self.finish_import(items, notes),
                Err(TryRecvError::Empty) => self.import_rx = Some(rx),
                Err(TryRecvError::Disconnected) => {}
            }
        }
        if let Some(rx) = self.saver_rx.take() {
            match rx.try_recv() {
                Ok(result) => self.finish_saver(result),
                Err(TryRecvError::Empty) => self.saver_rx = Some(rx),
                Err(TryRecvError::Disconnected) => {}
            }
        }
        if self.import_rx.is_none() && self.saver_rx.is_none() {
            if let Some(timer) = self.tick_timer.take() {
                timer.invalidate();
            }
        }
    }

    fn open_link(&self, raw: &str) {
        // A backslash or a space can make a browser read another host.
        if raw.chars().any(char::is_whitespace) || raw.contains('\\') {
            return;
        }
        let Ok(parts) = url::Url::parse(raw) else {
            return;
        };
        if !parts.username().is_empty() || parts.password().is_some() {
            return;
        }
        if parts.scheme() != "https" {
            return;
        }
        let Some(host) = parts.host_str().map(str::to_ascii_lowercase) else {
            return;
        };
        let allowed = ALLOWED_LINK_HOSTS
            .iter()
            .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")));
        if !allowed {
            return;
        }
        if let Some(url) = url_from_string(raw) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    // ---------------------------------------------------------- page
    fn evaluate(&self, script: &str) {
        if let Some(web) = &self.web {
            unsafe { web.evaluateJavaScript_completionHandler(&ns(script), None) };
        }
    }

    fn toast(&mut self, text: &str) {
        if !self.page_ready {
            // The page is not listening yet.  Show every message when it is
            // ready, not only the last one.
            self.pending_toast = Some(match self.pending_toast.take() {
                Some(previous) => format!("{previous}\n\n{text}"),
                None => text.to_string(),
            });
            return;
        }
        if let Ok(text) = serde_json::to_string(text) {
            self.evaluate(&format!("window.lively.toast({text})"));
        }
    }

    fn send_state(&mut self) {
        if !self.page_ready {
            return; // the page asks for the state when it is ready
        }
        let payload = match serde_json::to_string(&self.state()) {
            Ok(payload) => payload,
            Err(_) => return,
        };
        self.evaluate(&format!(
            "window.lively && window.lively.receive({payload})"
        ));
        self.pump_thumbs();
    }

    fn pump_thumbs(&mut self) {
        if self.pump_scheduled {
            return;
        }
        let items = self.store.borrow().items.clone();
        let mut cache: HashMap<String, Option<String>> = HashMap::new();
        let need = items
            .iter()
            .any(|item| match thumb_key_of(item, Some(&mut cache)) {
                Some(key) => !self.sent_thumbs.contains(&key) && !self.failed_thumbs.contains(&key),
                None => false,
            });
        if !need {
            return;
        }
        self.pump_scheduled = true;
        let Some(me) = self.me.upgrade() else { return };
        let block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
            if let Ok(mut state) = me.try_borrow_mut() {
                state.pump_scheduled = false;
                state.send_state();
            }
        });
        unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.0, false, &block);
        }
    }

    fn state(&mut self) -> serde_json::Value {
        self.prune_thumbs();
        let new_thumbs = self.new_thumbnails();
        let items = self.store.borrow().items.clone();
        let mut cache: HashMap<String, Option<String>> = HashMap::new();
        let rows: Vec<serde_json::Value> = items
            .iter()
            .map(|item| {
                let key = thumb_key_of(item, Some(&mut cache));
                let missing = key.is_none() && item.kind != "preset" && !item.is_remote();
                serde_json::json!({
                    "id": item.id,
                    "name": item.name,
                    "kind": item.kind,
                    "source": item.source,
                    "isBuiltIn": item.is_built_in,
                    "thumbKey": key,
                    // The page marks a card whose file went away.
                    "missing": missing,
                })
            })
            .collect();
        let store = self.store.borrow();
        let presets: Vec<serde_json::Value> = PRESETS
            .iter()
            .map(|row| {
                let colors: Vec<String> = row
                    .colors
                    .iter()
                    .map(|value| format!("#{value:06X}"))
                    .collect();
                serde_json::json!({
                    "id": row.id,
                    "colors": colors,
                    "symbol": row.symbol,
                })
            })
            .collect();
        let catalogues: Vec<serde_json::Value> = library::CATALOGUES
            .iter()
            .map(|row| {
                let links: Vec<serde_json::Value> = row
                    .links
                    .iter()
                    .map(|(title, url)| serde_json::json!({"title": title, "url": url}))
                    .collect();
                serde_json::json!({
                    "id": row.id,
                    "name": row.name,
                    "summary": row.summary,
                    "browse": row.browse,
                    "links": links,
                })
            })
            .collect();
        let fits: Vec<serde_json::Value> = FIT_LABELS
            .iter()
            .map(|(id, label)| serde_json::json!({"id": id, "label": label}))
            .collect();
        serde_json::json!({
            "items": rows,
            "thumbs": new_thumbs,
            "activeID": store.active_id,
            "paused": store.paused,
            "clickThrough": store.click_through,
            "muteVideo": store.mute_video,
            "fit": store.fit,
            "fits": fits,
            "span": store.span,
            "pauseFullscreen": store.pause_fullscreen,
            "launchAtLogin": store.launch_at_login,
            "loginUnavailable": store.login_unavailable,
            "presets": presets,
            "catalogues": catalogues,
            "saverInstalled": lockscreen::is_installed(),
        })
    }

    // ---------------------------------------------------------- thumbnails
    /// Forget previews of files that left the library, so memory stays small.
    fn prune_thumbs(&mut self) {
        let items = self.store.borrow().items.clone();
        let mut cache: HashMap<String, Option<String>> = HashMap::new();
        let live: HashSet<String> = items
            .iter()
            .filter_map(|item| thumb_key_of(item, Some(&mut cache)))
            .collect();
        if self.thumbs.keys().any(|key| !live.contains(key)) {
            self.thumbs.retain(|key, _| live.contains(key));
        }
        self.sent_thumbs.retain(|key| live.contains(key));
        self.failed_thumbs.retain(|key| live.contains(key));
    }

    fn thumbnail_for(&mut self, item: &WallpaperItem, key: &str) -> Option<String> {
        if !self.thumbs.contains_key(key) {
            let data = self.make_thumbnail(item);
            match data {
                Some(value) => {
                    self.thumbs.insert(key.to_string(), value);
                }
                None => {
                    return None;
                }
            }
            // Bound the cache, so many wallpapers cannot fill the memory.
            while self.thumbs.len() > THUMB_CACHE_MAX {
                if let Some(oldest) = self.thumbs.keys().next().cloned() {
                    self.thumbs.remove(&oldest);
                } else {
                    break;
                }
            }
        }
        self.thumbs.get(key).cloned()
    }

    /// Only the previews that the page has not seen yet.
    ///
    /// One preview per call, and this call runs on the main thread.  A video
    /// preview decodes a frame, so a batch of them would freeze the window.
    fn new_thumbnails(&mut self) -> HashMap<String, String> {
        let mut rows: HashMap<String, String> = HashMap::new();
        let items = self.store.borrow().items.clone();
        let mut cache: HashMap<String, Option<String>> = HashMap::new();
        for item in &items {
            if !rows.is_empty() {
                break;
            }
            let Some(key) = thumb_key_of(item, Some(&mut cache)) else {
                continue;
            };
            if self.sent_thumbs.contains(&key) || self.failed_thumbs.contains(&key) {
                continue;
            }
            match self.thumbnail_for(item, &key) {
                Some(data) => {
                    rows.insert(key.clone(), data);
                    self.sent_thumbs.insert(key.clone());
                    // The page now holds this preview.  Drop it here to save memory.
                    self.thumbs.remove(&key);
                }
                None => {
                    // Do not decode a broken file again on every state change.
                    self.failed_thumbs.insert(key);
                }
            }
        }
        rows
    }

    fn make_thumbnail(&self, item: &WallpaperItem) -> Option<String> {
        if item.is_remote() {
            return None;
        }
        if item.kind == "image" {
            let image = small_image(&item.source)?;
            return encode_jpeg(&image, 0.72);
        }
        if item.kind == "video" {
            return video_thumbnail(&item.source);
        }
        None
    }
}

// ---------------------------------------------------------------- bridge
struct BridgeIvars {
    state: Rc<RefCell<UiShared>>,
}

define_class!(
    // SAFETY:
    // - The superclass NSObject does not have any subclassing requirements.
    // - `Bridge` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = BridgeIvars]
    struct Bridge;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for Bridge {}

    // SAFETY: `WKScriptMessageHandler` has no safety requirements.
    unsafe impl WKScriptMessageHandler for Bridge {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive_message(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            let body = unsafe { message.body() };
            let Ok(data) = (unsafe {
                NSJSONSerialization::dataWithJSONObject_options_error(
                    &body,
                    NSJSONWritingOptions(0),
                )
            }) else {
                return;
            };
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(&data.to_vec()) else {
                return;
            };
            if value.is_object() {
                let state = self.ivars().state.clone();
                state.borrow_mut().handle(value, self.mtm());
            }
        }
    }

    // SAFETY: `WKNavigationDelegate` has no safety requirements.
    unsafe impl WKNavigationDelegate for Bridge {
        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish_navigation(&self, _web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let state = self.ivars().state.clone();
            state.borrow_mut().page_loaded();
        }

        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy(
            &self,
            _web_view: &WKWebView,
            navigation_action: &WKNavigationAction,
            decision_handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // Keep the library page local.  A remote page would receive the
            // message handler and could send commands.
            let allowed = self
                .ivars()
                .state
                .borrow()
                .allow_navigation_for_action(navigation_action);
            decision_handler.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _web_view: &WKWebView) {
            // A crashed page would leave an empty window.  Load it again.
            let state = self.ivars().state.clone();
            state.borrow_mut().reload_page();
        }
    }
);

impl Bridge {
    fn new(mtm: MainThreadMarker, state: Rc<RefCell<UiShared>>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(BridgeIvars { state });
        unsafe { msg_send![super(this), init] }
    }
}

// ---------------------------------------------------------------- app
struct EngineHook {
    engine: Rc<RefCell<WallpaperEngine>>,
    mtm: MainThreadMarker,
}

impl EngineHooks for EngineHook {
    fn apply(&self, item: &WallpaperItem, options: &Options) -> bool {
        self.engine.borrow_mut().apply(item, options, self.mtm)
    }
    fn clear(&self) {
        self.engine.borrow_mut().clear();
    }
}

#[derive(Default)]
struct AppDelegateIvars {
    state: RefCell<Option<Rc<RefCell<UiShared>>>>,
}

define_class!(
    // SAFETY:
    // - The superclass NSObject does not have any subclassing requirements.
    // - `AppDelegate` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = AppDelegateIvars]
    struct AppDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AppDelegate {}

    // SAFETY: `NSApplicationDelegate` has no safety requirements.
    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            let mtm = self.mtm();
            if let Err(error) = start_app(mtm) {
                eprintln!("LiveMac: {error}");
            }
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window_closed(&self, _application: &NSApplication) -> bool {
            false
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(
            &self,
            _application: &NSApplication,
            _visible: bool,
        ) -> bool {
            // A click on the Dock icon brings the closed library window back.
            let state = self.ivars().state.borrow().clone();
            if let Some(state) = state {
                state.borrow_mut().show();
            }
            true
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn supports_secure_restorable_state(&self, _application: &NSApplication) -> bool {
            true
        }
    }

    impl AppDelegate {
        #[unsafe(method(showLibrary:))]
        fn show_library(&self, _sender: Option<&AnyObject>) {
            self.with_state(|state| state.show());
        }

        #[unsafe(method(nextWallpaper:))]
        fn next_wallpaper(&self, _sender: Option<&AnyObject>) {
            self.with_state(|state| {
                state.store.borrow_mut().cycle_next();
                state.send_state();
            });
        }

        #[unsafe(method(togglePause:))]
        fn toggle_pause(&self, _sender: Option<&AnyObject>) {
            self.with_state(|state| {
                let paused = state.store.borrow().paused;
                state
                    .store
                    .borrow_mut()
                    .set_setting("paused", &serde_json::json!(!paused));
                state.send_state();
            });
        }
    }
);

impl AppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(AppDelegateIvars::default());
        unsafe { msg_send![super(this), init] }
    }

    fn with_state(&self, action: impl FnOnce(&mut UiShared)) {
        let state = self.ivars().state.borrow().clone();
        if let Some(state) = state {
            action(&mut state.borrow_mut());
        }
    }
}

thread_local! {
    static LIVE_STATE: std::cell::RefCell<Option<Rc<RefCell<UiShared>>>> =
        std::cell::RefCell::new(None);
}

fn start_app(mtm: MainThreadMarker) -> Result<(), String> {
    let engine = Rc::new(RefCell::new(WallpaperEngine::new()));
    let store = Rc::new(RefCell::new(WallpaperStore::new(
        None,
        Some(Rc::new(LoginItem)),
    )));
    let shared = Rc::new_cyclic(|weak| RefCell::new(UiShared::new(store.clone(), weak.clone())));
    store.borrow_mut().engine = Some(Rc::new(EngineHook {
        engine: engine.clone(),
        mtm,
    }));
    build_library_window(&shared, mtm)?;
    WallpaperEngine::start(&engine, mtm);
    LIVE_STATE.with(|slot| *slot.borrow_mut() = Some(shared.clone()));
    shared.borrow_mut().show();
    store.borrow().apply();
    Ok(())
}

pub fn start(mtm: MainThreadMarker) -> Result<(), String> {
    let is_none = LIVE_STATE.with(|slot| slot.borrow().is_none());
    if is_none {
        start_app(mtm)?;
    }
    let shared = LIVE_STATE.with(|slot| slot.borrow().clone());
    if let Some(shared) = shared {
        shared.borrow_mut().show();
    }
    Ok(())
}

fn build_library_window(
    shared: &Rc<RefCell<UiShared>>,
    mtm: MainThreadMarker,
) -> Result<(), String> {
    let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
    let bridge = Bridge::new(mtm, shared.clone());
    let controller = unsafe { configuration.userContentController() };
    unsafe {
        controller.addScriptMessageHandler_name(ProtocolObject::from_ref(&*bridge), &ns("lively"));
    }

    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1040.0, 760.0)),
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&ns("LiveMac"));

    let web = unsafe {
        WKWebView::initWithFrame_configuration(
            WKWebView::alloc(mtm),
            window.contentLayoutRect(),
            &configuration,
        )
    };
    unsafe {
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*bridge)));
    }
    web.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    window.setContentView(Some(&web));
    window.center();
    // The page needs room: two columns of cards and room for the footer.
    window.setContentMinSize(NSSize::new(720.0, 520.0));
    // The window comes back at the size the user left it.
    window.setFrameAutosaveName(&ns("LivelyLibraryWindow"));
    window.makeKeyAndOrderFront(None);

    let folder = ui_dir().ok_or_else(|| "the library page (App/ui) was not found".to_string())?;
    let page = folder.join("index.html");
    let page_root = folder.to_string_lossy().into_owned();
    let url = url_from_path(&page.to_string_lossy());
    let parent = url
        .URLByDeletingLastPathComponent()
        .ok_or_else(|| "the library page has no folder".to_string())?;
    unsafe {
        web.loadFileURL_allowingReadAccessToURL(&url, &parent);
    }

    let mut state = shared.borrow_mut();
    state.window = Some(window);
    state.web = Some(web);
    state.bridge = Some(bridge);
    state.page_root = page_root;
    Ok(())
}

fn build_menu(delegate: &AppDelegate, mtm: MainThreadMarker) {
    let application = NSApplication::sharedApplication(mtm);
    let bar = NSMenu::new(mtm);
    let target: &AnyObject = unsafe { as_any(&**delegate) };

    let app_row = NSMenuItem::new(mtm);
    bar.addItem(&app_row);
    let app_menu = NSMenu::new(mtm);
    app_row.setSubmenu(Some(&app_menu));
    item(
        &app_menu,
        mtm,
        "About LiveMac",
        sel!(orderFrontStandardAboutPanel:),
        "",
        None,
    );
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    item(&app_menu, mtm, "Hide LiveMac", sel!(hide:), "h", None);
    item(&app_menu, mtm, "Quit LiveMac", sel!(terminate:), "q", None);

    // Without an Edit menu, Cmd+V does not paste into the web address field.
    let edit_row = NSMenuItem::new(mtm);
    bar.addItem(&edit_row);
    let edit_menu = NSMenu::new(mtm);
    edit_row.setSubmenu(Some(&edit_menu));
    item(&edit_menu, mtm, "Undo", sel!(undo:), "z", None);
    item(&edit_menu, mtm, "Redo", sel!(redo:), "Z", None);
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    item(&edit_menu, mtm, "Cut", sel!(cut:), "x", None);
    item(&edit_menu, mtm, "Copy", sel!(copy:), "c", None);
    item(&edit_menu, mtm, "Paste", sel!(paste:), "v", None);
    item(&edit_menu, mtm, "Select All", sel!(selectAll:), "a", None);

    let wallpaper_row = NSMenuItem::new(mtm);
    bar.addItem(&wallpaper_row);
    let wallpaper_menu = NSMenu::new(mtm);
    wallpaper_row.setSubmenu(Some(&wallpaper_menu));
    item(
        &wallpaper_menu,
        mtm,
        "Show Library",
        sel!(showLibrary:),
        "l",
        Some(target),
    );
    item(
        &wallpaper_menu,
        mtm,
        "Next Wallpaper",
        sel!(nextWallpaper:),
        "]",
        Some(target),
    );
    item(
        &wallpaper_menu,
        mtm,
        "Pause or Resume",
        sel!(togglePause:),
        "p",
        Some(target),
    );

    let window_row = NSMenuItem::new(mtm);
    bar.addItem(&window_row);
    let window_menu = NSMenu::new(mtm);
    window_row.setSubmenu(Some(&window_menu));
    item(
        &window_menu,
        mtm,
        "Minimize",
        sel!(performMiniaturize:),
        "m",
        None,
    );
    item(&window_menu, mtm, "Close", sel!(performClose:), "w", None);
    application.setWindowsMenu(Some(&window_menu));
    application.setMainMenu(Some(&bar));
}

fn item(
    menu: &NSMenu,
    mtm: MainThreadMarker,
    title: &str,
    action: objc2::runtime::Sel,
    key: &str,
    target: Option<&AnyObject>,
) {
    let row = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &ns(title),
            Some(action),
            &ns(key),
        )
    };
    if let Some(target) = target {
        unsafe { row.setTarget(Some(target)) };
    }
    menu.addItem(&row);
}

pub fn run() -> i32 {
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("LiveMac: no main thread");
        return 1;
    };
    let application = NSApplication::sharedApplication(mtm);
    application.setActivationPolicy(NSApplicationActivationPolicy::Regular);

    let delegate = AppDelegate::new(mtm);
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    build_menu(&delegate, mtm);

    application.run();
    let _ = NSOperationQueue::mainQueue();
    0
}
