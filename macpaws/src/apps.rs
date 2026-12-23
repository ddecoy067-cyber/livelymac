//! Watching what is open, and opening things.

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSImage, NSWorkspace,
};
use objc2_foundation::{ns_string, NSArray, NSString};

thread_local! {
    // The bar rebuilds whenever an app launches or quits, so looking an icon
    // or a bundle up again each time would hit the disk for nothing.
    static ICONS: RefCell<HashMap<String, Retained<NSImage>>> = RefCell::new(HashMap::new());
    static BUNDLE_IDS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

const CACHE_LIMIT: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub pid: i32,
    pub name: String,
    pub bundle_id: Option<String>,
    pub path: Option<String>,
}

impl RunningApp {
    /// Stable key for keeping button order while apps come and go.
    pub fn key(&self) -> String {
        match &self.bundle_id {
            Some(id) => id.clone(),
            None => format!("pid-{}", self.pid),
        }
    }
}

pub fn own_bundle_id() -> Option<String> {
    use objc2_foundation::NSBundle;
    NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|value| value.to_string())
}

pub fn running_apps(excluding: Option<&str>) -> Vec<RunningApp> {
    let workspace = NSWorkspace::sharedWorkspace();
    let apps = workspace.runningApplications();
    let mut result = Vec::new();
    for app in apps.iter() {
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular || app.isTerminated() {
            continue;
        }
        let Some(name) = app.localizedName() else {
            continue;
        };
        let bundle_id = app.bundleIdentifier().map(|value| value.to_string());
        if let (Some(skip), Some(id)) = (excluding, bundle_id.as_deref()) {
            if skip == id {
                continue;
            }
        }
        let path = app
            .bundleURL()
            .and_then(|url| url.path())
            .map(|value| value.to_string());
        result.push(RunningApp {
            pid: app.processIdentifier(),
            name: name.to_string(),
            bundle_id,
            path,
        });
    }
    result.sort_by_cached_key(|app| app.name.to_lowercase());
    result.dedup_by(|a, b| a.key() == b.key());
    result
}

pub fn activate(pid: i32) {
    if let Some(app) = running_application(pid) {
        app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
}

pub fn pid_for_bundle_id(bundle_id: &str) -> Option<i32> {
    let apps = objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(
        &NSString::from_str(bundle_id),
    );
    apps.iter().next().map(|app| app.processIdentifier())
}

fn running_application(pid: i32) -> Option<Retained<objc2_app_kit::NSRunningApplication>> {
    let workspace = NSWorkspace::sharedWorkspace();
    let apps = workspace.runningApplications();
    for app in apps.iter() {
        if app.processIdentifier() == pid {
            return Some(app.clone());
        }
    }
    None
}

pub fn terminate(pid: i32) {
    if let Some(app) = running_application(pid) {
        app.terminate();
    }
}

pub fn app_path_for_bundle_id(bundle_id: &str) -> Option<String> {
    let workspace = NSWorkspace::sharedWorkspace();
    let id = NSString::from_str(bundle_id);
    workspace
        .URLForApplicationWithBundleIdentifier(&id)
        .and_then(|url| url.path())
        .map(|value| value.to_string())
}

pub fn bundle_id_for_path(path: &str) -> Option<String> {
    use objc2_foundation::NSBundle;
    if let Some(cached) = BUNDLE_IDS.with(|cache| cache.borrow().get(path).cloned()) {
        return Some(cached);
    }
    let bundle = NSBundle::bundleWithPath(&NSString::from_str(path))?;
    let id = bundle.bundleIdentifier()?.to_string();
    BUNDLE_IDS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(path.to_string(), id.clone());
    });
    Some(id)
}

pub fn bundle_display_name(path: &str) -> Option<String> {
    use objc2_foundation::NSBundle;
    let bundle = NSBundle::bundleWithPath(&NSString::from_str(path))?;
    let info = bundle.infoDictionary()?;
    for key in ["CFBundleDisplayName", "CFBundleName"] {
        if let Some(value) = info.objectForKey(&NSString::from_str(key)) {
            if let Ok(text) = value.downcast::<NSString>() {
                return Some(text.to_string());
            }
        }
    }
    None
}

pub fn icon_for_path(path: &str) -> Option<Retained<NSImage>> {
    if let Some(cached) = ICONS.with(|cache| cache.borrow().get(path).cloned()) {
        return Some(cached);
    }
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
    ICONS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(path.to_string(), icon.clone());
    });
    Some(icon)
}

pub fn open_path(path: &str) {
    let workspace = NSWorkspace::sharedWorkspace();
    let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(path));
    workspace.openURL(&url);
}

pub fn open_application(path: &str) {
    let workspace = NSWorkspace::sharedWorkspace();
    let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(path));
    let configuration = objc2_app_kit::NSWorkspaceOpenConfiguration::new();
    configuration.setActivates(true);
    workspace.openApplicationAtURL_configuration_completionHandler(&url, &configuration, None);
}

pub fn reveal_paths(paths: &[String]) {
    let workspace = NSWorkspace::sharedWorkspace();
    let urls: Vec<Retained<objc2_foundation::NSURL>> = paths
        .iter()
        .map(|path| objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(path)))
        .collect();
    let array = NSArray::from_retained_slice(&urls);
    workspace.activateFileViewerSelectingURLs(&array);
}

/// Turns a path into a friendly title, using the bundle name for apps.
pub fn title_for(kind: crate::config::ItemKind, value: &str) -> String {
    match kind {
        crate::config::ItemKind::Url => {
            let trimmed = value.trim();
            trimmed
                .split("://")
                .nth(1)
                .and_then(|rest| rest.split('/').next())
                .filter(|host| !host.is_empty())
                .unwrap_or(trimmed)
                .to_string()
        }
        crate::config::ItemKind::App => bundle_display_name(value).unwrap_or_else(|| {
            std::path::Path::new(value)
                .file_stem()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| value.to_string())
        }),
        _ => std::path::Path::new(value)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| value.to_string()),
    }
}

/// Ask the workspace to tell us when apps come and go. Activations arrive on
/// the same notifications but change nothing on the bar, so the callback only
/// fires when the set of running apps is different, as the Swift watcher did.
pub fn observe_changes(on_change: impl Fn() + 'static) {
    use block2::RcBlock;
    use objc2_foundation::{NSNotification, NSOperationQueue};
    use std::ptr::NonNull;
    use std::rc::Rc;

    let last: Rc<RefCell<Vec<(i32, String)>>> = Rc::new(RefCell::new(Vec::new()));
    let on_change: Rc<dyn Fn()> = Rc::new(on_change);
    let callback: Rc<dyn Fn()> = Rc::new(move || {
        let signature: Vec<(i32, String)> = running_apps(None)
            .into_iter()
            .map(|app| (app.pid, app.name))
            .collect();
        if *last.borrow() == signature {
            return;
        }
        *last.borrow_mut() = signature;
        on_change();
    });
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    for name in [
        ns_string!("NSWorkspaceDidLaunchApplicationNotification"),
        ns_string!("NSWorkspaceDidTerminateApplicationNotification"),
        ns_string!("NSWorkspaceDidActivateApplicationNotification"),
    ] {
        let callback = callback.clone();
        let handler = RcBlock::new(move |_note: NonNull<NSNotification>| callback());
        let queue = NSOperationQueue::mainQueue();
        unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                Some(&queue),
                &handler,
            );
        }
    }
}
