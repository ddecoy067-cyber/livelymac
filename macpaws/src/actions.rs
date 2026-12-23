//! Opening pinned items and choosing files with AppKit panels.

use objc2::rc::Retained;
use objc2::MainThreadOnly;
use objc2_app_kit::{NSAlert, NSModalResponseOK, NSOpenPanel};
use objc2_foundation::{MainThreadMarker, NSArray, NSString};

use crate::apps;
use crate::config::{Item, ItemAction, ItemKind};
use crate::util;

pub fn run(item: &Item) {
    match item.kind {
        ItemKind::Url => store_open_url(&item.value),
        ItemKind::Folder => apps::open_path(&item.value),
        ItemKind::File => {
            if item.action == ItemAction::Reveal {
                apps::reveal_paths(std::slice::from_ref(&item.value));
            } else {
                apps::open_path(&item.value);
            }
        }
        ItemKind::App => open_app(item),
    }
}

fn store_open_url(value: &str) {
    use objc2_foundation::{NSString, NSURL};
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(value)) {
        workspace.openURL(&url);
    }
}

fn open_app(item: &Item) {
    let path = item.value.clone();
    if let Some(bundle_id) = apps::bundle_id_for_path(&path) {
        if let Some(pid) = apps::pid_for_bundle_id(&bundle_id) {
            apps::activate(pid);
            return;
        }
    }
    apps::open_application(&path);
}

pub fn reveal(item: &Item) {
    if item.value.is_empty() {
        return;
    }
    apps::reveal_paths(std::slice::from_ref(&item.value));
}

pub fn pick_file(title: &str, directories: bool, start: Option<&str>) -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setTitle(Some(&util::ns(title)));
    panel.setCanChooseFiles(!directories);
    panel.setCanChooseDirectories(directories);
    panel.setAllowsMultipleSelection(false);
    if let Some(dir) = start {
        use objc2_foundation::NSURL;
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&util::ns(dir))));
    }
    if panel.runModal() == NSModalResponseOK {
        panel
            .URL()
            .and_then(|url| url.path())
            .map(|path| path.to_string())
    } else {
        None
    }
}

/// An open panel limited to the given file extensions.
#[allow(deprecated)]
pub fn pick_media(title: &str, extensions: &[&str]) -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setTitle(Some(&util::ns(title)));
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    let types: Vec<Retained<NSString>> = extensions.iter().map(|ext| util::ns(ext)).collect();
    panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&types)));
    if panel.runModal() == NSModalResponseOK {
        panel
            .URL()
            .and_then(|url| url.path())
            .map(|path| path.to_string())
    } else {
        None
    }
}

pub fn ask_for_link() -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&util::ns("Add a link"));
    alert.setInformativeText(&util::ns("Paste a website address to pin to the bar."));

    let field = objc2_app_kit::NSTextField::initWithFrame(
        objc2_app_kit::NSTextField::alloc(mtm),
        util::rect(0.0, 0.0, 320.0, 24.0),
    );
    field.setStringValue(&util::ns("https://"));
    alert.setAccessoryView(Some(&field));
    alert.addButtonWithTitle(&util::ns("Add"));
    alert.addButtonWithTitle(&util::ns("Cancel"));
    if alert.runModal() == 1000 {
        let value = field.stringValue().to_string();
        let trimmed = value.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    } else {
        None
    }
}
