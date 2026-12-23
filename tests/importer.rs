//! Checks for the pack importer and its safety rules.  No macOS needed.
#![cfg(unix)]

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use livelymac::library::{self, Limits};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("livelymac-import-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn support(&self) -> PathBuf {
        let support = self.path().join("support");
        fs::create_dir_all(&support).unwrap();
        support
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn make_zip(dir: &TempDir, name: &str, files: &[(&str, &[u8])]) -> String {
    let path = dir.path().join(name);
    let mut writer = ZipWriter::new(File::create(&path).unwrap());
    for (entry, data) in files {
        let options = SimpleFileOptions::default();
        writer.start_file(*entry, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
    path.to_string_lossy().into_owned()
}

fn paths(items: &[String]) -> Vec<String> {
    items.to_vec()
}

fn run(dir: &TempDir, path: &str) -> (Vec<livelymac::models::WallpaperItem>, Vec<String>) {
    library::import_contents(&paths(&[path.to_string()]), &dir.support())
}

#[test]
fn good_pack_is_installed() {
    let dir = TempDir::new();
    let path = make_zip(
        &dir,
        "good.zip",
        &[
            (
                "pack/project.json",
                b"{\"title\": \"Sea\", \"file\": \"sea.mp4\"}",
            ),
            ("pack/sea.mp4", b"video"),
        ],
    );
    let (items, notes) = run(&dir, &path);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "Sea");
    assert_eq!(items[0].kind, "video");
    assert!(Path::new(&items[0].source).exists());
    assert!(items[0].source.starts_with(
        &dir.support()
            .join("Wallpapers")
            .to_string_lossy()
            .into_owned()
    ));
}

#[test]
fn path_traversal_zip_is_refused() {
    let dir = TempDir::new();
    let path = make_zip(&dir, "bad.zip", &[("../evil.mp4", b"x")]);
    let (items, notes) = run(&dir, &path);
    assert!(items.is_empty());
    assert!(notes[0].contains("unsafe path"), "{notes:?}");
}

#[test]
fn zip_with_link_is_refused() {
    let dir = TempDir::new();
    let path = dir.path().join("link.zip");
    let mut writer = ZipWriter::new(File::create(&path).unwrap());
    let options = SimpleFileOptions::default().unix_permissions(0o120777);
    writer.start_file("pack/link", options).unwrap();
    writer.write_all(b"/etc/passwd").unwrap();
    writer.finish().unwrap();

    let (items, notes) = run(&dir, &path.to_string_lossy());
    assert!(items.is_empty());
    assert!(notes[0].contains("link"), "{notes:?}");
}

#[test]
fn manifest_cannot_leave_the_pack() {
    let dir = TempDir::new();
    let path = make_zip(
        &dir,
        "escape.zip",
        &[
            (
                "pack/project.json",
                b"{\"title\": \"Bad\", \"file\": \"../../../etc/passwd\"}",
            ),
            ("pack/ok.png", b"png"),
        ],
    );
    let (items, notes) = run(&dir, &path);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, "image");
}

#[test]
fn folder_pack_does_not_follow_links() {
    let dir = TempDir::new();
    let outside = dir.path().join("secret.mp4");
    fs::write(&outside, b"private").unwrap();
    let pack = dir.path().join("pack");
    fs::create_dir_all(pack.join("assets")).unwrap();
    fs::write(pack.join("clip.mp4"), b"video").unwrap();
    symlink(&outside, pack.join("assets/secret.mp4")).unwrap();

    let (items, notes) = run(&dir, &pack.to_string_lossy());
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(items.len(), 1);
    let copied = Path::new(&items[0].source).parent().unwrap();
    assert!(!copied.join("assets/secret.mp4").exists());
}

#[test]
fn folder_pack_skips_linked_folder() {
    let dir = TempDir::new();
    let outside = dir.path().join("private");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("id_rsa"), b"key").unwrap();
    let pack = dir.path().join("pack2");
    fs::create_dir_all(&pack).unwrap();
    fs::write(pack.join("clip.mp4"), b"video").unwrap();
    symlink(&outside, pack.join("assets")).unwrap();

    let (items, notes) = run(&dir, &pack.to_string_lossy());
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(items.len(), 1);
    let copied = Path::new(&items[0].source).parent().unwrap();
    assert!(!copied.join("assets").exists());
}

#[test]
fn folder_size_cap() {
    let dir = TempDir::new();
    let pack = dir.path().join("big");
    fs::create_dir_all(&pack).unwrap();
    fs::write(pack.join("a.mp4"), b"more than three bytes").unwrap();
    let limits = Limits {
        max_pack_bytes: 3,
        max_pack_files: library::MAX_PACK_FILES,
    };
    let (items, notes) = library::import_contents_with_limits(
        &paths(&[pack.to_string_lossy().into_owned()]),
        &dir.support(),
        limits,
    );
    assert!(items.is_empty());
    assert!(notes[0].contains("4 GB"), "{notes:?}");
    let leftovers = dir.support().join("Wallpapers");
    if leftovers.is_dir() {
        assert_eq!(
            fs::read_dir(leftovers).unwrap().count(),
            0,
            "a refused pack leaves no copy"
        );
    }
}

#[test]
fn zip_ratio_is_refused() {
    let dir = TempDir::new();
    let path = dir.path().join("bomb.zip");
    let mut writer = ZipWriter::new(File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    writer.start_file("pack/a.mp4", options).unwrap();
    writer.write_all(&vec![0u8; 1024 * 1024]).unwrap();
    writer.finish().unwrap();
    let (items, notes) = run(&dir, &path.to_string_lossy());
    assert!(items.is_empty());
    assert!(notes[0].contains("expands too much"), "{notes:?}");
}

#[test]
fn zip_size_cap() {
    let dir = TempDir::new();
    let path = make_zip(&dir, "big.zip", &[("pack/a.mp4", b"xxxxxxxxxx")]);
    let limits = Limits {
        max_pack_bytes: 1,
        max_pack_files: library::MAX_PACK_FILES,
    };
    let (items, notes) =
        library::import_contents_with_limits(&paths(&[path]), &dir.support(), limits);
    assert!(items.is_empty());
    assert!(notes[0].contains("4 GB"), "{notes:?}");
}

#[test]
fn confined_paths() {
    let dir = TempDir::new();
    assert!(library::confined("../x.mp4", dir.path()).is_none());
    assert!(library::confined("/etc/passwd", dir.path()).is_none());
    assert!(library::confined("inside.mp4", dir.path()).is_some());
}

#[test]
fn missing_media_gives_a_note() {
    let dir = TempDir::new();
    let folder = dir.path().join("empty");
    fs::create_dir_all(&folder).unwrap();
    let (items, notes) = run(&dir, &folder.to_string_lossy());
    assert!(items.is_empty());
    assert!(notes[0].contains("No video"), "{notes:?}");
}

#[test]
fn one_pack_in_a_zip_takes_the_zip_name() {
    let dir = TempDir::new();
    let path = make_zip(&dir, "Sea Wallpaper.zip", &[("pack/clip.mp4", b"video")]);
    let (items, notes) = run(&dir, &path);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "Sea Wallpaper");
}

#[test]
fn two_packs_in_a_zip_keep_their_folder_names() {
    let dir = TempDir::new();
    let path = make_zip(
        &dir,
        "Two.zip",
        &[
            (
                "pack/Sun/project.json",
                b"{\"title\": \"Sun\", \"file\": \"sun.mp4\"}",
            ),
            ("pack/Sun/sun.mp4", b"video"),
            (
                "pack/Moon/project.json",
                b"{\"title\": \"Moon\", \"file\": \"moon.mp4\"}",
            ),
            ("pack/Moon/moon.mp4", b"video"),
        ],
    );
    let (items, notes) = run(&dir, &path);
    assert!(notes.is_empty(), "{notes:?}");
    let mut names: Vec<_> = items.iter().map(|row| row.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["Moon", "Sun"]);
}

#[test]
fn a_media_file_in_a_subfolder_keeps_the_pack_files() {
    let dir = TempDir::new();
    let path = make_zip(
        &dir,
        "nested.zip",
        &[
            (
                "pack/project.json",
                b"{\"title\": \"Nested\", \"file\": \"sub/page.html\"}",
            ),
            ("pack/sub/page.html", b"<html></html>"),
            ("pack/assets/style.css", b"body{}"),
        ],
    );
    let (items, notes) = run(&dir, &path);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(items.len(), 1);
    assert!(items[0].source.ends_with("sub/page.html"));
    let pack = Path::new(&items[0].source)
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    assert!(pack.join("assets/style.css").exists());
}

#[test]
fn a_page_in_a_pack_can_read_the_pack_root() {
    let dir = TempDir::new();
    let pack = dir.path().join("pack");
    fs::create_dir_all(pack.join("sub")).unwrap();
    fs::write(pack.join("project.json"), "{}").unwrap();
    let page = pack.join("sub/page.html");
    fs::write(&page, b"").unwrap();
    assert_eq!(
        library::read_root(&page.to_string_lossy()),
        pack.to_string_lossy()
    );

    let loose = dir.path().join("loose");
    fs::create_dir_all(&loose).unwrap();
    let page2 = loose.join("page.html");
    fs::write(&page2, b"").unwrap();
    assert_eq!(
        library::read_root(&page2.to_string_lossy()),
        loose.to_string_lossy()
    );
}

#[test]
fn the_highest_manifest_is_the_root() {
    let dir = TempDir::new();
    let pack = dir.path().join("pack");
    fs::create_dir_all(pack.join("sub")).unwrap();
    for folder in [&pack, &pack.join("sub")] {
        fs::write(folder.join("project.json"), "{}").unwrap();
    }
    let page = pack.join("sub/page.html");
    fs::write(&page, b"").unwrap();
    assert_eq!(
        library::read_root(&page.to_string_lossy()),
        pack.to_string_lossy()
    );
}

#[test]
fn a_chosen_file_is_copied() {
    let dir = TempDir::new();
    let file = dir.path().join("clip.mp4");
    fs::write(&file, b"data").unwrap();
    let (items, notes) = run(&dir, &file.to_string_lossy());
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(items.len(), 1);
    assert!(items[0].source.starts_with(
        &dir.support()
            .join("Wallpapers")
            .to_string_lossy()
            .into_owned()
    ));
    assert_eq!(items[0].kind, "video");
}

#[test]
fn a_folder_with_too_many_files_is_refused() {
    let dir = TempDir::new();
    let pack = dir.path().join("many");
    fs::create_dir_all(&pack).unwrap();
    for name in ["a.mp4", "b.txt", "c.txt"] {
        fs::write(pack.join(name), b"x").unwrap();
    }
    let limits = Limits {
        max_pack_bytes: library::MAX_PACK_BYTES,
        max_pack_files: 2,
    };
    let (items, notes) = library::import_contents_with_limits(
        &paths(&[pack.to_string_lossy().into_owned()]),
        &dir.support(),
        limits,
    );
    assert!(items.is_empty());
    assert!(notes[0].contains("too many files"), "{notes:?}");
    let leftovers = dir.support().join("Wallpapers");
    if leftovers.is_dir() {
        assert_eq!(fs::read_dir(leftovers).unwrap().count(), 0);
    }
}

#[test]
fn a_pipe_is_not_imported() {
    let dir = TempDir::new();
    let pack = dir.path().join("pack");
    fs::create_dir_all(&pack).unwrap();
    let pipe = pack.join("pipe.mp4");
    let c_path = std::ffi::CString::new(pipe.to_string_lossy().as_bytes()).unwrap();
    // SAFETY: the path is a valid C string in an existing folder.
    let made = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) } == 0;
    if !made {
        return; // the system does not make pipes
    }
    let (items, notes) = run(&dir, &pack.to_string_lossy());
    assert!(items.is_empty());
    assert!(notes[0].contains("No video"), "{notes:?}");
}

#[test]
fn a_dot_folder_media_file_is_not_chosen() {
    let dir = TempDir::new();
    let path = make_zip(
        &dir,
        "dots.zip",
        &[
            ("pack/project.json", b"{\"file\": \".hidden/clip.mp4\"}"),
            ("pack/.hidden/clip.mp4", b"video"),
            ("pack/poster.png", b"png"),
        ],
    );
    let (items, notes) = run(&dir, &path);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, "image");
    assert!(items[0].source.ends_with("poster.png"));
}

#[test]
fn supported_kinds() {
    assert!(library::supported("a.mp4"));
    assert!(library::supported("a.webm"));
    assert!(library::supported("a.GIF"));
    assert!(!library::supported("a.pkg"));
    assert!(!library::supported("a.txt"));
}
