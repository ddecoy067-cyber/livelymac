//! Checks for the store and the models.  These need no macOS.
#![cfg(unix)]

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{json, Value};

use livelymac::library;
use livelymac::models::{public_host, WallpaperItem};
use livelymac::store::{default_support_dir_in, EngineHooks, LoginItem, Options, WallpaperStore};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("livelymac-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct FakeLogin {
    supported: bool,
    enabled: Cell<bool>,
}

impl FakeLogin {
    fn new(supported: bool, enabled: bool) -> Self {
        Self {
            supported,
            enabled: Cell::new(enabled),
        }
    }
}

impl LoginItem for FakeLogin {
    fn is_supported(&self) -> bool {
        self.supported
    }
    fn is_enabled(&self) -> bool {
        self.enabled.get()
    }
    fn set(&self, enabled: bool) -> bool {
        self.enabled.set(enabled);
        true
    }
}

struct FakeEngine {
    result: Cell<bool>,
    calls: RefCell<Vec<String>>,
    cleared: Cell<bool>,
    forgotten: RefCell<Vec<String>>,
}

impl FakeEngine {
    fn new(result: bool) -> Self {
        Self {
            result: Cell::new(result),
            calls: RefCell::new(Vec::new()),
            cleared: Cell::new(false),
            forgotten: RefCell::new(Vec::new()),
        }
    }
}

impl EngineHooks for FakeEngine {
    fn apply(&self, item: &WallpaperItem, _options: &Options) -> bool {
        self.calls.borrow_mut().push(item.id.clone());
        self.result.get()
    }
    fn clear(&self) {
        self.cleared.set(true);
    }
    fn forget(&self, item: &WallpaperItem) {
        self.forgotten.borrow_mut().push(item.id.clone());
    }
}

fn store(dir: &TempDir) -> WallpaperStore {
    WallpaperStore::new(Some(dir.path()), None)
}

#[test]
fn presets_are_loaded_and_saved() {
    let dir = TempDir::new();
    let store = store(&dir);
    assert_eq!(store.items.len(), 7);
    assert_eq!(store.active_item().unwrap().kind, "preset");
    let row: Value =
        serde_json::from_str(&fs::read_to_string(store.library_path()).unwrap()).unwrap();
    assert_eq!(row["activeID"], json!(store.active_id));
    assert_eq!(row["clickThrough"], json!(true));
}

#[test]
fn settings_round_trip() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    store.set_setting("fit", &json!("fit"));
    store.set_setting("mute_video", &json!(false));
    let again = WallpaperStore::new(Some(dir.path()), None);
    assert_eq!(again.fit, "fit");
    assert!(!again.mute_video);
    assert_eq!(again.active_id, store.active_id);
}

#[test]
fn span_and_fullscreen_settings_round_trip() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    store.set_setting("span", &json!(true));
    store.set_setting("pause_fullscreen", &json!(false));
    let again = WallpaperStore::new(Some(dir.path()), None);
    assert!(again.span);
    assert!(!again.pause_fullscreen);
}

#[test]
fn remove_only_deletes_the_copy() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    let media = dir.path().join("Wallpapers/pack/clip.mp4");
    fs::create_dir_all(media.parent().unwrap()).unwrap();
    fs::write(&media, b"").unwrap();
    let item = WallpaperItem::new("x", "video", media.to_string_lossy());
    store.items.push(item.clone());
    store.save();

    let outside = dir.path().join("keep.mp4");
    fs::write(&outside, b"").unwrap();
    store.remove_cached_files(&WallpaperItem::new("y", "video", outside.to_string_lossy()));
    assert!(outside.exists(), "a user file must never be deleted");

    store.remove_cached_files(&item);
    assert!(!media.parent().unwrap().exists());

    // A path with `..` that leaves Wallpapers must not be touched either.
    let keep = dir.path().join("Wallpapers").join("..").join("keep.mp4");
    store.remove_cached_files(&WallpaperItem::new("z", "video", keep.to_string_lossy()));
    assert!(outside.exists());
}

#[test]
fn web_address_is_checked() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "example.com",
        "https://",
        "http://example.com",
        "https://localhost:8080/",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://router.local/",
        "https://192.168.1.1/",
        "https://example.com:99999/",
        "https://example.com:0/",
        "https://example.com:abc/",
        "https://127.1/",
        "https://2130706433/",
        "https://10.1/",
        "https://user:pass@example.com/",
        "https://example.com/a b",
        "https://example.com\\@evil.com",
    ] {
        assert!(
            store.add_web_wallpaper(bad).is_err(),
            "{bad} must be refused"
        );
    }
    assert!(store.add_web_wallpaper("https://example.com/wall").is_ok());
    assert_eq!(store.active_item().unwrap().kind, "web");
    assert_eq!(store.active_item().unwrap().name, "example.com/wall");
}

#[test]
fn the_same_web_page_is_added_once() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    for _ in 0..2 {
        assert!(store.add_web_wallpaper("https://example.com/wall").is_ok());
    }
    let pages: Vec<_> = store.items.iter().filter(|row| row.is_remote()).collect();
    assert_eq!(pages.len(), 1);
    assert_eq!(store.active_id.as_deref(), Some(pages[0].id.as_str()));
}

#[test]
fn two_pages_on_one_site_are_two_cards() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    assert!(store.add_web_wallpaper("https://example.com/one").is_ok());
    assert!(store.add_web_wallpaper("https://example.com/two").is_ok());
    let mut pages: Vec<_> = store
        .items
        .iter()
        .filter(|row| row.is_remote())
        .map(|row| row.name.clone())
        .collect();
    pages.sort();
    assert_eq!(pages, ["example.com/one", "example.com/two"]);
}

#[test]
fn remove_shows_the_neighbour() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    for name in ["one", "two", "three"] {
        store.items.push(WallpaperItem::new(
            name,
            "video",
            format!("/tmp/{name}.mp4"),
        ));
    }
    let len = store.items.len();
    let (b, c) = (store.items[len - 2].clone(), store.items[len - 1].clone());
    store.active_id = Some(b.id.clone());
    store.remove(&b);
    assert_eq!(store.active_id.as_deref(), Some(c.id.as_str()));
}

#[test]
fn a_broken_item_keeps_the_old_one() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    let good = store.active_id.clone();
    store
        .items
        .push(WallpaperItem::new("bad", "video", "/nope.mp4"));
    store.engine = Some(Rc::new(FakeEngine::new(false)));
    let bad = store.items.last().unwrap().clone();
    assert!(!store.activate(&bad));
    assert_eq!(store.active_id, good);
}

#[test]
fn a_good_item_becomes_active() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    store.engine = Some(Rc::new(FakeEngine::new(true)));
    let row = store.items.last().unwrap().clone();
    assert!(store.activate(&row));
    assert_eq!(store.active_id.as_deref(), Some(row.id.as_str()));
}

#[test]
fn a_second_click_asks_the_engine_again() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    let engine = Rc::new(FakeEngine::new(true));
    store.engine = Some(engine.clone());
    let row = store.items.last().unwrap().clone();
    store.active_id = Some(row.id.clone());
    engine.calls.borrow_mut().clear();
    assert!(store.activate(&row));
    assert_eq!(*engine.calls.borrow(), vec![row.id.clone()]);
}

#[test]
fn a_broken_library_file_does_not_stop_the_app() {
    let dir = TempDir::new();
    fs::write(dir.path().join("library.json"), "[]").unwrap();
    let store = store(&dir);
    assert_eq!(store.items.len(), 7);
    assert_eq!(store.active_item().unwrap().kind, "preset");
}

#[test]
fn a_corrupt_library_file_is_kept() {
    let dir = TempDir::new();
    fs::write(dir.path().join("library.json"), "{not json").unwrap();
    let store = store(&dir);
    assert_eq!(store.items.len(), 7);
    assert!(dir.path().join("library.json.corrupt").exists());
}

#[test]
fn bad_items_are_skipped() {
    let dir = TempDir::new();
    fs::write(
        dir.path().join("library.json"),
        json!({"items": [
            "not a row",
            {"name": "x", "kind": "video", "source": ""},
            {"name": "good", "kind": "video", "source": "/tmp/a.mp4", "id": "A"},
        ]})
        .to_string(),
    )
    .unwrap();
    let store = store(&dir);
    let sources: Vec<_> = store
        .items
        .iter()
        .filter(|row| !row.is_built_in)
        .map(|row| row.source.clone())
        .collect();
    assert_eq!(sources, ["/tmp/a.mp4"]);
}

#[test]
fn a_wrong_active_id_falls_back() {
    let dir = TempDir::new();
    fs::write(
        dir.path().join("library.json"),
        json!({"items": [], "activeID": "MISSING"}).to_string(),
    )
    .unwrap();
    let store = store(&dir);
    assert!(store.active_id.is_some());
}

#[test]
fn a_missing_active_file_falls_back_to_a_preset() {
    let dir = TempDir::new();
    fs::write(
        dir.path().join("library.json"),
        json!({"activeID": "G", "items": [
            {"name": "Gone", "kind": "video", "source": "/nope/gone.mp4", "id": "G"},
        ]})
        .to_string(),
    )
    .unwrap();
    let store = store(&dir);
    assert_eq!(store.active_item().unwrap().kind, "preset");
    // It stays in the library, so the user can see it and remove it.
    assert!(store.items.iter().any(|row| row.id == "G"));
}

#[test]
fn an_active_file_that_is_there_stays() {
    let dir = TempDir::new();
    let media = dir.path().join("clip.mp4");
    fs::write(&media, b"video").unwrap();
    fs::write(
        dir.path().join("library.json"),
        json!({"activeID": "C", "items": [
            {"name": "Clip", "kind": "video", "source": media, "id": "C"},
        ]})
        .to_string(),
    )
    .unwrap();
    let store = store(&dir);
    assert_eq!(store.active_id.as_deref(), Some("C"));
}

#[test]
fn duplicate_ids_become_two_cards() {
    let dir = TempDir::new();
    let first = dir.path().join("a.mp4");
    let second = dir.path().join("b.mp4");
    fs::write(&first, b"video").unwrap();
    fs::write(&second, b"video").unwrap();
    fs::write(
        dir.path().join("library.json"),
        json!({"activeID": "SAME", "items": [
            {"name": "a", "kind": "video", "source": first, "id": "SAME"},
            {"name": "b", "kind": "video", "source": second, "id": "SAME"},
        ]})
        .to_string(),
    )
    .unwrap();
    let mut store = store(&dir);
    let rows: Vec<_> = store
        .items
        .iter()
        .filter(|row| !row.is_built_in)
        .cloned()
        .collect();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].id, rows[1].id);
    assert_eq!(store.active_id.as_deref(), Some(rows[0].id.as_str()));

    store.remove(&rows[0]);
    let left: Vec<_> = store
        .items
        .iter()
        .filter(|row| !row.is_built_in)
        .map(|row| row.name.clone())
        .collect();
    assert_eq!(left, [rows[1].name.clone()]);
}

#[test]
fn unsupported_login_disables_the_switch() {
    let dir = TempDir::new();
    let login: Rc<dyn LoginItem> = Rc::new(FakeLogin::new(false, false));
    let store = WallpaperStore::new(Some(dir.path()), Some(login));
    assert!(store.login_unavailable);
    assert!(!store.launch_at_login);
}

#[test]
fn supported_login_reads_the_system() {
    let dir = TempDir::new();
    let login: Rc<dyn LoginItem> = Rc::new(FakeLogin::new(true, true));
    let store = WallpaperStore::new(Some(dir.path()), Some(login));
    assert!(!store.login_unavailable);
    assert!(store.launch_at_login);
}

#[test]
fn a_missing_login_item_turns_the_switch_off() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    store.set_setting("launch_at_login", &json!(true));
    assert!(!store.launch_at_login);
    assert!(store.login_unavailable);
}

#[test]
fn a_file_that_cannot_be_shown_is_not_added() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    store.engine = Some(Rc::new(FakeEngine::new(false)));
    let path = dir.path().join("clip.mp4");
    fs::write(&path, b"not a video").unwrap();
    let before: Vec<_> = store.items.iter().map(|row| row.id.clone()).collect();
    let active = store.active_id.clone();
    assert!(store.import_file(&path.to_string_lossy()).is_err());
    let after: Vec<_> = store.items.iter().map(|row| row.id.clone()).collect();
    assert_eq!(after, before);
    assert_eq!(store.active_id, active);
    let copies = dir.path().join("Wallpapers");
    if copies.is_dir() {
        assert_eq!(fs::read_dir(copies).unwrap().count(), 0);
    }
}

#[test]
fn a_web_page_that_cannot_be_shown_is_not_added() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    store.engine = Some(Rc::new(FakeEngine::new(false)));
    let active = store.active_id.clone();
    assert!(store.add_web_wallpaper("https://example.com").is_err());
    assert_eq!(store.active_id, active);
    assert!(!store.items.iter().any(|row| row.is_remote()));
}

#[test]
fn removing_an_unknown_item_does_not_fail() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    let row = WallpaperItem::new("gone", "video", "/tmp/gone.mp4");
    store.items.push(row.clone());
    store.remove(&row);
    store.remove(&row);
    assert!(store.active_item().is_some());
}

#[test]
fn the_store_copies_a_file() {
    let dir = TempDir::new();
    let support = dir.path().join("support");
    let path = dir.path().join("photo.png");
    fs::write(&path, b"data").unwrap();
    let mut store = WallpaperStore::new(Some(&support), None);
    let item = store.import_file(&path.to_string_lossy()).unwrap();
    assert!(item
        .source
        .starts_with(&support.join("Wallpapers").to_string_lossy().into_owned()));
    assert_eq!(item.kind, "image");
    assert_eq!(store.active_id.as_deref(), Some(item.id.as_str()));
}

#[test]
fn the_store_refuses_a_bad_file() {
    let dir = TempDir::new();
    let support = dir.path().join("support");
    let path = dir.path().join("notes.txt");
    fs::write(&path, b"data").unwrap();
    let mut store = WallpaperStore::new(Some(&support), None);
    assert!(store.import_file(&path.to_string_lossy()).is_err());
}

#[test]
fn an_import_that_cannot_be_shown_is_not_kept() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    store.engine = Some(Rc::new(FakeEngine::new(false)));
    let before: Vec<_> = store.items.iter().map(|row| row.id.clone()).collect();
    let kept = store.add_imported(vec![WallpaperItem::new("bad", "video", "/nope.mp4")]);
    let after: Vec<_> = store.items.iter().map(|row| row.id.clone()).collect();
    assert_eq!(after, before);
    assert_eq!(kept, 0);
}

#[test]
fn the_count_is_the_items_that_stay() {
    let dir = TempDir::new();
    let mut store = store(&dir);
    store.engine = Some(Rc::new(FakeEngine::new(true)));
    let kept = store.add_imported(vec![
        WallpaperItem::new("one", "video", "/tmp/one.mp4"),
        WallpaperItem::new("two", "video", "/tmp/two.mp4"),
    ]);
    assert_eq!(kept, 2);
    assert_eq!(store.active_item().unwrap().name, "one");
}

#[test]
fn the_data_folder_keeps_an_old_install() {
    let home = TempDir::new();
    let folder = default_support_dir_in(home.path(), None);
    assert_eq!(
        folder,
        home.path().join("Library/Application Support/LiveMac"),
        "the new folder is used"
    );
    let old = home.path().join("Library/Application Support/LivelyMac");
    fs::create_dir_all(&old).unwrap();
    assert_eq!(default_support_dir_in(home.path(), None), old);
    assert_eq!(
        default_support_dir_in(home.path(), Some("/tmp/override")),
        PathBuf::from("/tmp/override")
    );
}

#[test]
fn catalogue_links_are_https_on_known_hosts() {
    let hosts = [
        "livelywallpaper.net",
        "wallpaperengine.space",
        "wallpaperengine.io",
        "steamcommunity.com",
        "steampowered.com",
    ];
    for row in library::CATALOGUES {
        let urls = std::iter::once(row.browse).chain(row.links.iter().map(|(_, url)| *url));
        for url in urls {
            let parsed = url::Url::parse(url).unwrap();
            assert_eq!(parsed.scheme(), "https", "{url}");
            let host = parsed.host_str().unwrap();
            assert!(
                hosts
                    .iter()
                    .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}"))),
                "{url}"
            );
        }
    }
}

#[test]
fn public_host_rules() {
    assert!(public_host("example.com"));
    assert!(!public_host("localhost"));
}
