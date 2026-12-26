//! One run: read a wallpaper sample, find the letters in its pictures, make a
//! font, and publish the result as a subset.
//!
//! The first stop is the cache, then GitHub.  A machine that already has the
//! subset downloads it instead of tracing the letters again.  Only when the
//! subset is missing does this crate build it, and then it publishes it so the
//! next person can download it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::font::Font;
use crate::image::{self, Picture};
use crate::scrape::{self, ScrapeReport, ScrapedAsset};
use crate::shapes::{self, Part, ACCEPT};
use crate::subsets::{
    self, cache_root, cached_subset, is_key, key_for_source, sha256_hex, ExtractionPicture,
    ExtractionReport, FontReport, FoundLetter, IndexEntry, SubsetFile, SubsetManifest as Manifest,
    FORMAT_VERSION,
};
use crate::trace;
use crate::TOOL_VERSION;

const MAX_ASSET_BYTES: u64 = 25 * 1024 * 1024;
const MAX_UPLOAD_BYTES: u64 = 90 * 1024 * 1024;

/// What the caller asks for.
#[derive(Clone, Debug)]
pub struct MakeRequest {
    pub sample: PathBuf,
    pub text: String,
    pub images: Vec<PathBuf>,
    pub site: Option<String>,
    pub page: Option<PathBuf>,
    pub family: String,
    pub out: PathBuf,
    pub max_side: usize,
    pub site_limit: usize,
    pub install: bool,
    /// Use this key instead of the computed one.
    pub key: Option<String>,
    /// Do not use a cached or downloaded subset; build again.
    pub refresh: bool,
}

impl MakeRequest {
    pub fn new(
        sample: impl Into<PathBuf>,
        text: impl Into<String>,
        out: impl Into<PathBuf>,
    ) -> Self {
        Self {
            sample: sample.into(),
            text: text.into(),
            images: Vec::new(),
            site: None,
            page: None,
            family: "LiveMac Letters".into(),
            out: out.into(),
            max_side: 1400,
            site_limit: 12,
            install: false,
            key: None,
            refresh: false,
        }
    }
}

/// What one run produced.
#[derive(Clone, Debug)]
pub struct MakeReport {
    pub key: String,
    pub family: String,
    pub font_path: PathBuf,
    pub subset_dir: PathBuf,
    /// True when the subset came from the cache or from GitHub.
    pub from_cache: bool,
    pub published: Option<String>,
    pub publish_error: Option<String>,
    pub download_error: Option<String>,
    pub install_path: Option<PathBuf>,
    pub install_error: Option<String>,
    pub manifest: Manifest,
}

/// The stable key for one request.  A site address is the strongest part, so
/// two people who use the same wallpaper page share one subset.
pub fn source_key(req: &MakeRequest) -> String {
    if let Some(key) = &req.key {
        if is_key(key.trim()) {
            return key.trim().to_ascii_lowercase();
        }
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(site) = &req.site {
        parts.push(format!("site:{}", site.trim()));
    }
    // Files are hashed in small chunks, so a large picture never sits in memory
    // just to make the key.
    if let Some(page) = &req.page {
        if let Ok(digest) = subsets::sha256_file(page) {
            parts.push(format!("page:{digest}"));
        }
    }
    parts.push(format!("text:{}", req.text));
    parts.push(format!("family:{}", req.family));
    if let Ok(digest) = subsets::sha256_file(&req.sample) {
        parts.push(format!("sample:{digest}"));
    }
    for path in &req.images {
        if path.is_file() {
            if let Ok(digest) = subsets::sha256_file(path) {
                parts.push(format!(
                    "image:{}:{digest}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
        } else if path.is_dir() {
            let mut names = Vec::new();
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    let entry_path = entry.path();
                    if entry_path.is_file() && is_picture_path(&entry_path) {
                        if let Ok(digest) = subsets::sha256_file(&entry_path) {
                            names.push(format!("{}:{digest}", entry.file_name().to_string_lossy()));
                        }
                    }
                }
            }
            names.sort();
            // The key depends on the pictures, not on where the folder is.
            parts.push(format!("folder:{}", names.join(",")));
        }
    }
    key_for_source(&parts.join("|"))
}

fn is_picture_path(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
    )
}

fn clean_family(family: &str) -> String {
    let clean: String = family
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    if clean.is_empty() {
        "TracedLetters".into()
    } else {
        clean
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values[values.len() / 2]
}

fn install_font(font_path: &Path) -> Result<PathBuf, String> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map(PathBuf::from)
        .map_err(|_| "HOME is not set, so the font cannot be installed".to_string())?;
    let folder = home.join("Library/Fonts");
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("cannot make {}: {error}", folder.display()))?;
    let name = font_path
        .file_name()
        .ok_or_else(|| "the font has no file name".to_string())?;
    let target = folder.join(name);
    std::fs::copy(font_path, &target)
        .map_err(|error| format!("cannot copy the font to {}: {error}", target.display()))?;
    Ok(target)
}

fn load_manifest(dir: &Path) -> Result<Manifest, String> {
    let bytes = std::fs::read(dir.join("manifest.json"))
        .map_err(|error| format!("cannot read the subset manifest: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("bad subset manifest: {error}"))
}

/// Run a full "make a font from a wallpaper" request.
pub fn run(req: &MakeRequest) -> Result<MakeReport, String> {
    if req.text.trim().is_empty() {
        return Err("--text is needed with --sample, so the tool knows each letter".into());
    }
    if req.images.is_empty() && req.site.is_none() {
        return Err("add --images or --site: the pictures to read letters from".into());
    }
    if req.page.is_some() && req.site.is_none() {
        return Err("--page needs --site with the address of the page".into());
    }
    let key = source_key(req);
    let root = cache_root();
    let store = subsets::GitHubStore::from_env();
    let mut download_error = None;
    let mut publish_error = None;

    if !req.refresh {
        if let Some(dir) = cached_subset(&root, &key) {
            return cached_report(&key, &dir, req);
        }
        // Ask the shared store.  A missing subset is not an error; it just
        // means this machine must build it.
        match subsets::download_subset(&key, &store, &root) {
            Ok(dir) => return cached_report(&key, &dir, req),
            Err(error) => {
                // "not on the store" is the normal case for a new subset.
                if store.has_token() && !error.contains("is not on") {
                    download_error = Some(error);
                }
            }
        }
    }

    let report = extract(req, &key)?;
    let subset_dir = report.subset_dir.clone();
    let manifest = report.manifest.clone();
    let mut published = None;
    if store.has_token() {
        match subsets::publish_subset(&subset_dir, &manifest, &store) {
            Ok(sha) => published = Some(sha),
            Err(error) => publish_error = Some(error),
        }
    }
    // Keep a local copy either way, so the next run and the font widget see it.
    let _ = subsets::cache_subset_dir(&subset_dir, &manifest, &root);
    let mut final_report = report;
    final_report.published = published;
    final_report.publish_error = publish_error;
    final_report.download_error = download_error;
    Ok(final_report)
}

fn cached_report(key: &str, dir: &Path, req: &MakeRequest) -> Result<MakeReport, String> {
    let manifest = load_manifest(dir)?;
    let font_name = manifest
        .font
        .as_ref()
        .map(|font| font.file.clone())
        .unwrap_or_else(|| "font.ttf".into());
    if !subsets::safe_relative(&font_name) {
        return Err(format!("unsafe font path in subset: {font_name}"));
    }
    let font_path = dir.join(&font_name);
    let mut install_path = None;
    let mut install_error = None;
    if req.install {
        match install_font(&font_path) {
            Ok(path) => install_path = Some(path),
            Err(error) => install_error = Some(error),
        }
    }
    Ok(MakeReport {
        key: key.to_string(),
        family: manifest.family.clone(),
        font_path,
        subset_dir: dir.to_path_buf(),
        from_cache: true,
        published: None,
        publish_error: None,
        download_error: None,
        install_path,
        install_error,
        manifest,
    })
}

struct SourcePicture {
    name: String,
    path: PathBuf,
}

fn local_pictures(req: &MakeRequest) -> Vec<SourcePicture> {
    let mut files: Vec<PathBuf> = Vec::new();
    for path in &req.images {
        if path.is_dir() {
            let mut rows: Vec<PathBuf> = std::fs::read_dir(path)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|entry| entry.is_file() && is_picture_path(entry))
                        .collect()
                })
                .unwrap_or_default();
            rows.sort();
            files.extend(rows);
        } else if path.is_file() {
            files.push(path.clone());
        }
    }
    files
        .into_iter()
        .map(|path| SourcePicture {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            path,
        })
        .collect()
}

/// Trace the letters and write the subset folder.
fn extract(req: &MakeRequest, key: &str) -> Result<MakeReport, String> {
    let sample = image::load_image(&req.sample, req.max_side)
        .map_err(|error| format!("the sample picture cannot be read: {error}"))?;
    let (mut known, tallest) = shapes::learn(&sample, &req.text)?;
    let scale = 700.0 / tallest.max(1) as f64;
    let base = known.values().map(|part| part.y1).max().unwrap_or(0) + 1;
    for part in known.values_mut() {
        part.baseline = base;
    }
    let sample_count = req
        .text
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .count()
        .max(1);

    // Scrape the page first, so its images are part of the same run.
    std::fs::create_dir_all(&req.out)
        .map_err(|error| format!("cannot make {}: {error}", req.out.display()))?;
    let scrape_dir = req.out.join("scrape");
    let mut scrape_report: Option<ScrapeReport> = None;
    let mut scrape_error: Option<String> = None;
    if let Some(site) = &req.site {
        match scrape::scrape(site, &scrape_dir, req.page.as_deref(), req.site_limit) {
            Ok(report) => scrape_report = Some(report),
            Err(error) => scrape_error = Some(error),
        }
    }

    let mut pictures: Vec<SourcePicture> = local_pictures(req);
    if let Some(report) = &scrape_report {
        for asset in &report.assets {
            if asset.kind == "image" {
                pictures.push(SourcePicture {
                    name: asset.file.clone(),
                    path: scrape_dir.join(&asset.file),
                });
            }
        }
    }

    let mut per_letter: BTreeMap<char, (f64, Part, String)> = BTreeMap::new();
    let mut picture_rows: Vec<ExtractionPicture> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for picture in &pictures {
        let image = match image::load_image(&picture.path, req.max_side) {
            Ok(image) => image,
            Err(error) => {
                eprintln!("skip {}: {error}", picture.name);
                continue;
            }
        };
        let width = image.width as u32;
        let height = image.height as u32;
        let (_parts, lines) = shapes::find_text(&image, sample_count);
        let mut rows: Vec<FoundLetter> = Vec::new();
        let mut line_count = 0usize;
        for line in lines {
            let mut line = line;
            line_count += 1;
            let line_base = line.iter().map(|part| part.y1).max().unwrap_or(0) + 1;
            for part in &mut line {
                part.baseline = line_base;
            }
            for part in &mut line {
                let mut best: Option<(char, f64)> = None;
                for (ch, sample_part) in known.iter_mut() {
                    let score = shapes::distance(part, sample_part);
                    if best.map(|(_, old)| score < old).unwrap_or(true) {
                        best = Some((*ch, score));
                    }
                }
                let Some((ch, score)) = best else {
                    continue;
                };
                if score > ACCEPT {
                    continue;
                }
                let confidence = ((1.0 - score) * 1000.0).round() / 1000.0;
                rows.push(FoundLetter {
                    letter: ch.to_string(),
                    confidence,
                });
                let better = per_letter
                    .get(&ch)
                    .map(|(old, _, _)| score < *old)
                    .unwrap_or(true);
                if better {
                    per_letter.insert(ch, (score, part.clone(), picture.name.clone()));
                }
            }
        }
        picture_rows.push(ExtractionPicture {
            picture: picture.name.clone(),
            width,
            height,
            has_text: line_count > 0,
            lines: line_count,
            letters: rows,
        });
    }
    for row in &picture_rows {
        let letters: String = row
            .letters
            .iter()
            .map(|entry| entry.letter.as_str())
            .collect();
        eprintln!(
            "{:<44} {}  {}",
            row.picture.chars().take(44).collect::<String>(),
            if row.has_text { "text" } else { "no text" },
            if letters.is_empty() {
                "-".to_string()
            } else {
                letters
            }
        );
    }
    if let Some(error) = &scrape_error {
        notes.push(format!("The page was skipped: {error}"));
    }
    if per_letter.is_empty() {
        return Err("no letters found.  Nothing to build.".into());
    }

    let letters: BTreeMap<char, Part> = per_letter
        .iter()
        .map(|(ch, (_score, part, _name))| (*ch, part.clone()))
        .collect();
    let sources: BTreeMap<char, String> = per_letter
        .iter()
        .map(|(ch, (_score, _part, name))| (*ch, name.clone()))
        .collect();
    let x_parts: Vec<f64> = letters
        .iter()
        .filter(|(ch, _)| ch.is_lowercase())
        .map(|(_, part)| part.height() as f64)
        .collect();
    let x_height = if x_parts.is_empty() {
        480
    } else {
        (median(x_parts) * scale).round() as i32
    };
    let (font_bytes, info) = trace::build_traced_font(
        &letters,
        &req.family,
        scale,
        780,
        -220,
        x_height.min(560),
        &sources,
    )?;

    // Every generated file lives in its own subset folder.
    let subset_dir = req.out.join("subsets").join(key);
    if subset_dir.exists() {
        std::fs::remove_dir_all(&subset_dir)
            .map_err(|error| format!("cannot clear {}: {error}", subset_dir.display()))?;
    }
    std::fs::create_dir_all(&subset_dir)
        .map_err(|error| format!("cannot make {}: {error}", subset_dir.display()))?;
    let font_file = format!("{}-Regular.ttf", clean_family(&req.family));
    std::fs::write(subset_dir.join(&font_file), &font_bytes)
        .map_err(|error| format!("cannot write the font: {error}"))?;

    let font =
        Font::from_bytes(&font_bytes).map_err(|error| format!("read back failed: {error}"))?;
    let missing: Vec<String> = letters
        .keys()
        .filter(|ch| !font.cmap.contains_key(&(**ch as u32)))
        .map(|ch| ch.to_string())
        .collect();
    let read_back = json!({
        "family": font.family,
        "glyphs": font.num_glyphs,
        "missing": missing,
    });

    // The preview is a strip of the traced letters, drawn from their pixels.
    let preview = render_preview(&letters)?;
    std::fs::write(subset_dir.join("preview.png"), &preview)
        .map_err(|error| format!("cannot write the preview: {error}"))?;
    let mut previews = vec!["preview.png".to_string()];

    // Attach the pictures that gave the winning letters.
    let mut used_sources: Vec<String> = Vec::new();
    for name in sources.values() {
        if !used_sources.contains(name) {
            used_sources.push(name.clone());
        }
    }
    for (index, name) in used_sources.iter().take(6).enumerate() {
        let Some(picture) = pictures.iter().find(|picture| &picture.name == name) else {
            continue;
        };
        let Ok(loaded) = image::load_image(&picture.path, req.max_side) else {
            continue;
        };
        let safe: String = name
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                    ch
                } else {
                    '_'
                }
            })
            .collect();
        let relative = format!("images/{:02}-{}", index + 1, safe.trim_start_matches('.'));
        let target = subset_dir.join(&relative);
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(png) = image::encode_png(&loaded) {
            if std::fs::write(&target, png).is_ok() {
                previews.push(relative);
            }
        }
    }

    // Attach the scraped assets (the main video and the subsets).
    let mut kept_subsets: Vec<ScrapedAsset> = Vec::new();
    let mut kept_main: Option<ScrapedAsset> = None;
    let mut kept_text_images: Vec<String> = Vec::new();
    if let Some(report) = &scrape_report {
        let mut total = 0u64;
        for asset in &report.assets {
            let source_path = scrape_dir.join(&asset.file);
            let Ok(metadata) = std::fs::metadata(&source_path) else {
                continue;
            };
            if metadata.len() > MAX_ASSET_BYTES || total + metadata.len() > MAX_UPLOAD_BYTES {
                if asset.role == "main-video" {
                    notes.push(format!(
                        "The main video was too large to attach: {}",
                        asset.url
                    ));
                }
                continue;
            }
            let target = subset_dir.join(&asset.file);
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::copy(&source_path, &target).is_err() {
                continue;
            }
            total += metadata.len();
            if asset.kind == "image" && asset.has_text {
                kept_text_images.push(asset.file.clone());
            }
            if asset.role == "main-video" {
                kept_main = Some(asset.clone());
            } else {
                kept_subsets.push(asset.clone());
            }
        }
        // The main video also counts toward the image list in the README.
        if let Some(main) = &kept_main {
            if !previews.contains(&main.file) {
                previews.push(main.file.clone());
            }
        }
    }

    let json_info = serde_json::to_string_pretty(&json!({
        "info": info,
        "readBack": read_back,
        "pictures": picture_rows,
        "sources": sources,
        "key": key,
    }))
    .map_err(|error| format!("cannot save the report: {error}"))?;
    std::fs::write(subset_dir.join("letters.json"), format!("{json_info}\n"))
        .map_err(|error| format!("cannot write letters.json: {error}"))?;
    let css = format!(
        "@font-face {{\n  font-family: \"{}\";\n  src: url(\"{}\") format(\"truetype\");\n  font-weight: 400;\n  font-display: swap;\n}}\n",
        req.family, font_file
    );
    std::fs::write(subset_dir.join("letters.css"), css)
        .map_err(|error| format!("cannot write letters.css: {error}"))?;

    let sources_text: BTreeMap<String, String> = sources
        .iter()
        .map(|(ch, name)| (ch.to_string(), name.clone()))
        .collect();
    let letters_text: String = {
        let mut chars: Vec<char> = per_letter.keys().copied().collect();
        chars.sort_unstable();
        chars.into_iter().collect()
    };
    let title = scrape_report
        .as_ref()
        .map(|report| report.title.clone())
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| {
            req.sample
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        });
    let source_text = match (&req.site, &scrape_report) {
        (Some(site), _) => site.clone(),
        (None, _) => format!(
            "local:{}",
            req.sample.file_name().unwrap_or_default().to_string_lossy()
        ),
    };
    let mut manifest = Manifest {
        format: FORMAT_VERSION,
        key: key.to_string(),
        title: if title.is_empty() {
            "Font subset".into()
        } else {
            title
        },
        source: source_text,
        generated_at: subsets::now(),
        tool: TOOL_VERSION.into(),
        family: req.family.clone(),
        characters: info.characters.clone(),
        letters: letters_text.clone(),
        font: Some(FontReport {
            file: font_file.clone(),
            family: font.family.clone(),
            style: font.style.clone(),
            glyphs: font.num_glyphs as usize,
            characters: info.characters.clone(),
            sha256: sha256_hex(&font_bytes),
            read_back: read_back.clone(),
        }),
        extraction: Some(ExtractionReport {
            sample: req
                .sample
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            text: req.text.clone(),
            sample_letters: known.len(),
            pictures: picture_rows,
            letters: letters_text,
            sources: sources_text,
        }),
        main_video: kept_main,
        subsets: kept_subsets,
        text_images: kept_text_images,
        previews,
        files: Vec::new(),
        license: "A font traced from pictures.  Use it only on pictures you have the right to use."
            .into(),
        notes: notes.join("\n"),
    };
    manifest = Manifest::build_files(&subset_dir, manifest)?;
    subsets::write_subset_files(&subset_dir, &manifest)?;

    let font_path = subset_dir.join(&font_file);
    let mut install_path = None;
    let mut install_error = None;
    if req.install {
        match install_font(&font_path) {
            Ok(path) => install_path = Some(path),
            Err(error) => install_error = Some(error),
        }
    }
    Ok(MakeReport {
        key: key.to_string(),
        family: req.family.clone(),
        font_path,
        subset_dir,
        from_cache: false,
        published: None,
        publish_error: None,
        download_error: None,
        install_path,
        install_error,
        manifest,
    })
}

/// Draw the learned letters as one white strip of black pixels.
fn render_preview(letters: &BTreeMap<char, Part>) -> Result<Vec<u8>, String> {
    const CELL_H: usize = 96;
    const GAP: usize = 12;
    const MARGIN: usize = 16;
    struct Cell<'a> {
        part: &'a Part,
        width: usize,
    }
    let mut cells: Vec<Cell> = Vec::new();
    for (_ch, part) in letters {
        let width = ((part.width() as f64 * CELL_H as f64 / part.height().max(1) as f64).round()
            as usize)
            .clamp(8, 160);
        cells.push(Cell { part, width });
    }
    if cells.is_empty() {
        return Err("there are no letters to draw".into());
    }
    let total_width =
        MARGIN * 2 + cells.iter().map(|cell| cell.width).sum::<usize>() + GAP * (cells.len() - 1);
    let total_height = MARGIN * 2 + CELL_H;
    if total_width > 8000 {
        return Err("the preview strip is too wide".into());
    }
    let mut gray = vec![255u8; total_width * total_height];
    let mut left = MARGIN;
    // Draw each ink point straight into the strip, one step per point, instead
    // of testing every strip pixel against a set of points.
    for cell in &cells {
        let part = cell.part;
        let source_w = part.width().max(1) as f64;
        let source_h = part.height().max(1) as f64;
        for &(sx, sy) in &part.points {
            let px = (((sx - part.x0) as f64 * cell.width as f64 / source_w).floor() as isize)
                .clamp(0, cell.width as isize - 1) as usize;
            let py = (((sy - part.y0) as f64 * CELL_H as f64 / source_h).floor() as isize)
                .clamp(0, CELL_H as isize - 1) as usize;
            gray[(MARGIN + py) * total_width + left + px] = 0;
        }
        left += cell.width + GAP;
    }
    image::encode_png(&Picture {
        width: total_width,
        height: total_height,
        gray,
    })
    .map_err(|error| format!("cannot draw the preview: {error}"))
}

/// A small helper for tests and callers: does this request already have a
/// finished subset locally?
pub fn has_local_subset(req: &MakeRequest) -> bool {
    cached_subset(&cache_root(), &source_key(req)).is_some()
}

/// Add or replace the index row for a finished subset in a custom cache.
pub fn remember(root: &Path, manifest: &Manifest) -> Result<(), String> {
    subsets::update_index(
        root,
        IndexEntry {
            key: manifest.key.clone(),
            title: manifest.title.clone(),
            family: manifest.family.clone(),
            source: manifest.source.clone(),
            updated_at: subsets::now(),
        },
    )
}

/// The files a manifest says a subset has, for a quick sanity check.
pub fn manifest_files(manifest: &Manifest) -> Vec<SubsetFile> {
    manifest.files.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::tests::line_of;
    use std::sync::Arc;

    fn sample_png(dir: &Path, text: &str) -> PathBuf {
        let picture = line_of(text, 6, 10);
        let png = image::encode_png(&picture).expect("png");
        let path = dir.join("sample.png");
        std::fs::write(&path, png).expect("write");
        path
    }

    #[test]
    fn the_key_is_stable_for_the_same_request() {
        let dir = std::env::temp_dir().join(format!("fontkit-key-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let sample = sample_png(&dir, "ABC");
        let mut req = MakeRequest::new(&sample, "ABC", dir.join("out"));
        req.family = "Sky".into();
        let first = source_key(&req);
        assert!(is_key(&first));
        assert_eq!(first, source_key(&req));
        req.family = "Moon".into();
        assert_ne!(first, source_key(&req));
        req.family = "Sky".into();
        req.key = Some("0123456789abcdefabcd".into());
        assert_eq!(source_key(&req), "0123456789abcdefabcd");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_local_run_makes_a_font_and_a_manifest() {
        let dir = std::env::temp_dir().join(format!("fontkit-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let sample = sample_png(&dir, "ABC");
        let pictures = dir.join("pictures");
        std::fs::create_dir_all(&pictures).expect("dir");
        let other = line_of("ABC", 6, 10);
        std::fs::write(
            pictures.join("second.png"),
            image::encode_png(&other).expect("png"),
        )
        .expect("write");
        // An empty text-less picture must not stop the run.
        let blank = Picture {
            width: 80,
            height: 80,
            gray: vec![255; 6400],
        };
        std::fs::write(
            pictures.join("blank.png"),
            image::encode_png(&blank).expect("png"),
        )
        .expect("write");

        let mut req = MakeRequest::new(&sample, "ABC", dir.join("out"));
        req.images = vec![pictures.clone()];
        req.family = "Test Traced".into();
        req.refresh = true;
        // Use a private cache folder so the test never touches the user's.
        let cache = dir.join("cache");
        std::env::set_var("LIVEMAC_SUBSET_CACHE", &cache);
        std::env::remove_var("LIVEMAC_GH_TOKEN");
        std::env::remove_var("GITHUB_TOKEN");
        std::env::remove_var("GH_TOKEN");
        let report = run(&req).expect("run");
        assert!(!report.from_cache);
        assert!(report.font_path.is_file());
        assert!(report.subset_dir.join("manifest.json").is_file());
        assert!(report.subset_dir.join("README.md").is_file());
        assert!(report.subset_dir.join("preview.png").is_file());
        assert!(report.subset_dir.join("images").is_dir());
        let manifest = report.manifest.clone();
        assert_eq!(manifest.family, "Test Traced");
        assert_eq!(manifest.letters, "ABC");
        assert_eq!(manifest.source, "local:sample.png");
        assert_eq!(
            manifest.font.as_ref().map(|f| f.family.as_str()),
            Some("Test Traced")
        );
        assert!(manifest.files.iter().any(|f| f.path == "preview.png"));
        assert!(manifest
            .files
            .iter()
            .any(|f| f.path.ends_with("Regular.ttf")));
        // A second run takes the local cache instead of tracing again.
        req.refresh = false;
        let second = run(&req).expect("second run");
        assert!(second.from_cache);
        assert!(second.font_path.is_file());
        assert_eq!(second.font_path.file_name(), report.font_path.file_name());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_key_follows_the_picture_content() {
        let dir = std::env::temp_dir().join(format!("fontkit-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let sample = sample_png(&dir, "ABC");
        let pictures = dir.join("pictures");
        std::fs::create_dir_all(&pictures).expect("dir");
        let picture = pictures.join("one.png");
        std::fs::write(
            &picture,
            image::encode_png(&line_of("ABC", 6, 10)).expect("png"),
        )
        .expect("write");
        let mut req = MakeRequest::new(&sample, "ABC", dir.join("out"));
        req.images = vec![pictures.clone()];
        let first = source_key(&req);
        let mut changed = line_of("ABC", 6, 10);
        changed.gray[0] = 0;
        std::fs::write(&picture, image::encode_png(&changed).expect("png")).expect("write");
        let second = source_key(&req);
        assert_ne!(first, second);
        // The same pictures in a folder with another name give the same key.
        let other = dir.join("elsewhere");
        std::fs::create_dir_all(&other).expect("dir");
        std::fs::copy(&picture, other.join("one.png")).expect("copy");
        let mut moved = MakeRequest::new(&sample, "ABC", dir.join("out"));
        moved.images = vec![other];
        assert_eq!(source_key(&moved), second);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_manifest_font_path_cannot_leave_the_subset_folder() {
        let dir = std::env::temp_dir().join(format!("fontkit-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let subset = dir.join("subset");
        let key = "0123456789abcdefabcd";
        let manifest = Manifest {
            format: FORMAT_VERSION,
            key: key.into(),
            title: "Path Test".into(),
            source: "local:sample.png".into(),
            generated_at: 0,
            tool: TOOL_VERSION.into(),
            family: "Path Test".into(),
            characters: "".into(),
            letters: "".into(),
            font: Some(FontReport {
                file: "../outside.ttf".into(),
                family: "Path Test".into(),
                style: "Regular".into(),
                glyphs: 0,
                characters: "".into(),
                sha256: "".into(),
                read_back: json!(null),
            }),
            extraction: None,
            main_video: None,
            subsets: Vec::new(),
            text_images: Vec::new(),
            previews: Vec::new(),
            files: Vec::new(),
            license: "".into(),
            notes: "".into(),
        };
        subsets::write_subset_files(&subset, &manifest).expect("write");
        let req = MakeRequest::new(dir.join("sample.png"), "ABC", dir.join("out"));
        assert!(cached_report(key, &subset, &req).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_text_and_missing_inputs_are_errors() {
        let dir = std::env::temp_dir();
        let mut req = MakeRequest::new(dir.join("missing.png"), " ", dir.join("out"));
        assert!(run(&req).is_err());
        req.text = "ABC".into();
        req.images = Vec::new();
        assert!(run(&req).is_err());
        let _ = Arc::new(());
    }
}
