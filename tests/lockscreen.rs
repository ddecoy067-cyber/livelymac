//! Checks for the screen saver installer.  No macOS needed.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};

use livelymac::lockscreen;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("livelymac-saver-{}", uuid::Uuid::new_v4()));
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

struct Fixture {
    dir: TempDir,
    home: PathBuf,
    support: PathBuf,
    resources: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new();
        let home = dir.path().join("home");
        let support = home.join("Support");
        fs::create_dir_all(&support).unwrap();
        fs::write(
            support.join("library.json"),
            "{\"items\": [], \"activeID\": null}",
        )
        .unwrap();

        let resources = dir.path().join("Resources");
        let source = resources.join(lockscreen::SAVER_NAME);
        fs::create_dir_all(source.join("Contents/Resources")).unwrap();
        write_plist(&source, lockscreen::SAVER_ID);

        Self {
            dir,
            home,
            support,
            resources,
        }
    }

    fn target(&self) -> PathBuf {
        lockscreen::saver_folder_in(&self.home)
    }

    fn install(&self) -> Result<(), String> {
        lockscreen::install_with(&self.support, &self.home, Some(&self.resources))
    }
}

fn write_plist(folder: &Path, identifier: &str) {
    fs::create_dir_all(folder.join("Contents")).unwrap();
    let mut dict = plist::Dictionary::new();
    dict.insert(
        "CFBundleIdentifier".to_string(),
        plist::Value::String(identifier.to_string()),
    );
    plist::to_file_xml(
        folder.join("Contents/Info.plist"),
        &plist::Value::Dictionary(dict),
    )
    .unwrap();
}

#[test]
fn install_copies_the_saver_and_the_library() {
    let fixture = Fixture::new();
    assert!(fixture.install().is_ok());
    assert!(lockscreen::is_installed_in(&fixture.target()));
    assert!(fixture
        .target()
        .join("Contents/Resources/library.json")
        .exists());
}

#[test]
fn a_second_install_updates_it() {
    let fixture = Fixture::new();
    assert!(fixture.install().is_ok());
    assert!(fixture.install().is_ok());
    assert!(lockscreen::is_installed_in(&fixture.target()));
}

#[test]
fn a_foreign_saver_is_not_overwritten() {
    let fixture = Fixture::new();
    write_plist(&fixture.target(), "com.example.other");
    assert!(fixture.install().is_err());
    assert_eq!(
        lockscreen::identifier(&fixture.target()).as_deref(),
        Some("com.example.other")
    );
}

#[test]
fn a_missing_bundle_gives_a_message() {
    let fixture = Fixture::new();
    fs::remove_dir_all(fixture.resources.join(lockscreen::SAVER_NAME)).unwrap();
    let error = fixture.install().unwrap_err();
    assert!(error.contains("Run Scripts/build.sh"), "{error}");
}

#[test]
fn a_broken_leftover_is_replaced() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.target()).unwrap();
    assert!(
        fixture.install().is_ok(),
        "a broken leftover must not block"
    );
    assert!(lockscreen::is_installed_in(&fixture.target()));
}

#[test]
fn a_plain_file_with_our_name_is_refused() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.target().parent().unwrap()).unwrap();
    fs::write(fixture.target(), b"").unwrap();
    assert!(fixture.install().is_err());
    assert!(!lockscreen::is_installed_in(&fixture.target()));
}

#[test]
fn a_linked_saver_folder_is_refused() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.target().parent().unwrap()).unwrap();
    let other = fixture.dir.path().join("other");
    fs::create_dir_all(&other).unwrap();
    std::os::unix::fs::symlink(&other, fixture.target()).unwrap();
    assert!(fixture.install().is_err());
}

#[test]
fn another_apps_saver_is_refused() {
    let fixture = Fixture::new();
    write_plist(&fixture.target(), "com.other.saver");
    assert!(fixture.install().is_err());
    assert_eq!(
        lockscreen::identifier(&fixture.target()).as_deref(),
        Some("com.other.saver")
    );
}
