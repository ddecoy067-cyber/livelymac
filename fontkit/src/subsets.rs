//! Store finished extracts on GitHub, and download them again instead of
//! rebuilding the same font.
//!
//! Each extract lives in `subsets/<key>/` on a branch of the repo:
//!
//! * `manifest.json` holds all the facts: source, main video, subsets, font,
//!   letters, files and hashes.
//! * `README.md` is the "post": the same facts in text with the images shown.
//! * `font.ttf`, `preview.png`, `assets/` and `images/` are the files.
//!
//! A client checks its cache first, then GitHub.  If the subset is there, it
//! downloads it.  Only when it is missing does the client build the font and
//! publish the result.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::scrape::ScrapedAsset;

pub const DEFAULT_REPO: &str = "ddecoy067-cyber/livelymac";
pub const DEFAULT_BRANCH: &str = "subsets";
pub const FORMAT_VERSION: u32 = 1;

fn hex(digest: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for &byte in digest {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0F) as usize] as char);
    }
    out
}

/// SHA-256 of some bytes, as lower-case hex.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex(&hasher.finalize())
}

/// SHA-256 of a file, read in small chunks so a large file never fills memory.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Size and SHA-256 of a file, in one streaming pass.
fn file_size_and_sha256(path: &Path) -> Result<(u64, String), String> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok((size, hex(&hasher.finalize())))
}

/// A short, stable key for one source.  Twenty hex characters are enough to
/// name a folder and avoid a collision in practice.
pub fn key_for_source(source: &str) -> String {
    sha256_hex(source.as_bytes())[..20].to_string()
}

/// True when a string looks like a subset key.
pub fn is_key(key: &str) -> bool {
    key.len() == 20 && key.chars().all(|ch| ch.is_ascii_hexdigit())
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .unwrap_or(0)
}

fn format_time(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rem = seconds % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// True when a path is a plain relative path inside the subset folder.
pub fn safe_relative(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    let parsed = Path::new(path);
    parsed
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        && parsed.file_name().is_some()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubsetFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FoundLetter {
    pub letter: String,
    pub confidence: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExtractionPicture {
    pub picture: String,
    pub width: u32,
    pub height: u32,
    pub has_text: bool,
    pub lines: usize,
    pub letters: Vec<FoundLetter>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExtractionReport {
    pub sample: String,
    pub text: String,
    pub sample_letters: usize,
    pub pictures: Vec<ExtractionPicture>,
    pub letters: String,
    pub sources: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FontReport {
    pub file: String,
    pub family: String,
    pub style: String,
    pub glyphs: usize,
    pub characters: String,
    pub sha256: String,
    pub read_back: serde_json::Value,
}

/// Everything known about one extract.  This is the file that makes a subset
/// useful to another client without rebuilding it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SubsetManifest {
    pub format: u32,
    pub key: String,
    pub title: String,
    pub source: String,
    pub generated_at: u64,
    pub tool: String,
    pub family: String,
    pub characters: String,
    pub letters: String,
    pub font: Option<FontReport>,
    pub extraction: Option<ExtractionReport>,
    pub main_video: Option<ScrapedAsset>,
    pub subsets: Vec<ScrapedAsset>,
    pub text_images: Vec<String>,
    pub previews: Vec<String>,
    pub files: Vec<SubsetFile>,
    pub license: String,
    pub notes: String,
}

impl SubsetManifest {
    pub fn build_files(out_dir: &Path, mut manifest: Self) -> Result<Self, String> {
        let mut paths: Vec<String> = Vec::new();
        for file in &manifest.files {
            if !paths.contains(&file.path) {
                paths.push(file.path.clone());
            }
        }
        // Add every file that exists in the folder, so nothing is left behind.
        fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) -> Result<(), String> {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return Ok(());
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    walk(&path, base, out)?;
                } else if let Ok(relative) = path.strip_prefix(base) {
                    let relative = relative.to_string_lossy().replace('\\', "/");
                    if relative == "manifest.json" || relative == "README.md" {
                        continue;
                    }
                    if safe_relative(&relative) && !out.contains(&relative) {
                        out.push(relative);
                    }
                }
            }
            Ok(())
        }
        walk(out_dir, out_dir, &mut paths)?;
        paths.sort();
        let mut files = Vec::new();
        for relative in paths {
            if !safe_relative(&relative) {
                return Err(format!("unsafe file path in subset: {relative}"));
            }
            let (bytes, sha256) = file_size_and_sha256(&out_dir.join(&relative))?;
            files.push(SubsetFile {
                path: relative,
                bytes,
                sha256,
            });
        }
        manifest.files = files;
        Ok(manifest)
    }
}

/// A title for the commit and the README.
pub fn commit_message(manifest: &SubsetManifest) -> String {
    let main = manifest
        .main_video
        .as_ref()
        .map(|video| format!("{} ({})", video.file, video.reason))
        .unwrap_or_else(|| "none".into());
    let images = manifest
        .previews
        .iter()
        .chain(manifest.text_images.iter())
        .cloned()
        .collect::<Vec<_>>();
    let mut lines = vec![format!(
        "Add font subset {}: {}",
        manifest.key, manifest.family
    )];
    lines.push(String::new());
    lines.push(format!("Source: {}", manifest.source));
    lines.push(format!("Title: {}", manifest.title));
    lines.push(format!("Main video: {main}"));
    lines.push(format!("Subsets: {}", manifest.subsets.len()));
    lines.push(format!(
        "Font: {} ({} glyphs, characters: {})",
        manifest.family,
        manifest.font.as_ref().map(|f| f.glyphs).unwrap_or(0),
        manifest.characters
    ));
    if let Some(extraction) = &manifest.extraction {
        lines.push(format!(
            "Letters: {} from {} picture(s); sample text: {}",
            extraction.letters,
            extraction.pictures.len(),
            extraction.text
        ));
    }
    lines.push(format!(
        "Images: {}",
        if images.is_empty() {
            "none".into()
        } else {
            images.join(", ")
        }
    ));
    lines.push(format!(
        "Files: {}",
        manifest
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    lines.push(String::new());
    lines.push(format!(
        "Key: {}. Tool: {}. Generated: {}.",
        manifest.key,
        manifest.tool,
        format_time(manifest.generated_at)
    ));
    lines.join("\n")
}

/// The "post": all the facts, with the images shown inline.
pub fn render_readme(manifest: &SubsetManifest) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", manifest.title));
    out.push_str(&format!(
        "A font traced from a live wallpaper by LiveMac, **{}**.\n\n",
        manifest.family
    ));
    out.push_str(&format!("- **Key**: `{}`\n", manifest.key));
    out.push_str(&format!("- **Source**: {}\n", manifest.source));
    out.push_str(&format!("- **Family**: {}\n", manifest.family));
    out.push_str(&format!("- **Characters**: {}\n", manifest.characters));
    out.push_str(&format!(
        "- **Generated**: {}\n",
        format_time(manifest.generated_at)
    ));
    out.push_str(&format!("- **Tool**: {}\n", manifest.tool));
    out.push_str(&format!("- **License note**: {}\n\n", manifest.license));

    if !manifest.previews.is_empty() {
        out.push_str("## Preview\n\n");
        for preview in &manifest.previews {
            if preview.ends_with(".png")
                || preview.ends_with(".jpg")
                || preview.ends_with(".jpeg")
                || preview.ends_with(".webp")
                || preview.ends_with(".gif")
            {
                out.push_str(&format!("![{preview}]({preview})\n\n"));
            }
        }
    }

    if let Some(font) = &manifest.font {
        out.push_str("## Font\n\n");
        out.push_str(&format!("- File: [`{}`]({})\n", font.file, font.file));
        out.push_str(&format!("- Family: {}\n", font.family));
        out.push_str(&format!("- Style: {}\n", font.style));
        out.push_str(&format!("- Glyphs: {}\n", font.glyphs));
        out.push_str(&format!("- SHA-256: `{}`\n\n", font.sha256));
    }

    if let Some(extraction) = &manifest.extraction {
        out.push_str("## Letters\n\n");
        out.push_str(&format!("- Sample: `{}`\n", extraction.sample));
        out.push_str(&format!("- Sample text: `{}`\n", extraction.text));
        out.push_str(&format!("- Letters kept: `{}`\n\n", extraction.letters));
        out.push_str(
            "| Picture | Size | Text | Lines | Letters |\n| --- | --- | --- | --- | --- |\n",
        );
        for picture in &extraction.pictures {
            let letters: String = picture
                .letters
                .iter()
                .map(|row| row.letter.as_str())
                .collect();
            out.push_str(&format!(
                "| {} | {}x{} | {} | {} | {} |\n",
                picture.picture,
                picture.width,
                picture.height,
                if picture.has_text { "yes" } else { "no" },
                picture.lines,
                if letters.is_empty() {
                    "-".to_string()
                } else {
                    letters
                }
            ));
        }
        out.push('\n');
    }

    out.push_str("## Main video and subsets\n\n");
    if let Some(video) = &manifest.main_video {
        out.push_str(&format!(
            "**Main video**: [`{}`]({}) — {} bytes, score {}, reason: {}.\n\n",
            video.file, video.file, video.bytes, video.score, video.reason
        ));
    } else {
        out.push_str("**Main video**: none found.\n\n");
    }
    if !manifest.subsets.is_empty() {
        out.push_str(
            "| File | Role | Kind | Bytes | Size | Text |\n| --- | --- | --- | --- | --- | --- |\n",
        );
        for asset in &manifest.subsets {
            let size = match (asset.width, asset.height) {
                (Some(w), Some(h)) => format!("{w}x{h}"),
                _ => "-".into(),
            };
            out.push_str(&format!(
                "| [{}]({}) | {} | {} | {} | {} | {} |\n",
                asset.file,
                asset.file,
                asset.role,
                asset.kind,
                asset.bytes,
                size,
                if asset.has_text { "yes" } else { "no" }
            ));
        }
        out.push('\n');
    }
    for asset in &manifest.subsets {
        if asset.kind == "image"
            && (asset.file.ends_with(".png")
                || asset.file.ends_with(".jpg")
                || asset.file.ends_with(".jpeg")
                || asset.file.ends_with(".webp")
                || asset.file.ends_with(".gif"))
        {
            out.push_str(&format!("![{}]({})\n\n", asset.file, asset.file));
        }
    }

    out.push_str("## Files\n\n");
    for file in &manifest.files {
        out.push_str(&format!(
            "- [`{}`]({}) — {} bytes, SHA-256 `{}`\n",
            file.path, file.path, file.bytes, file.sha256
        ));
    }
    out.push('\n');
    if !manifest.notes.is_empty() {
        out.push_str("## Notes\n\n");
        out.push_str(&manifest.notes);
        out.push('\n');
    }
    out
}

/// Write `manifest.json` and `README.md` into a subset folder.
pub fn write_subset_files(out_dir: &Path, manifest: &SubsetManifest) -> Result<(), String> {
    std::fs::create_dir_all(out_dir)
        .map_err(|error| format!("cannot make {}: {error}", out_dir.display()))?;
    let manifest_text = serde_json::to_string_pretty(manifest)
        .map_err(|error| format!("cannot save the manifest: {error}"))?;
    std::fs::write(out_dir.join("manifest.json"), format!("{manifest_text}\n"))
        .map_err(|error| format!("cannot write manifest.json: {error}"))?;
    std::fs::write(out_dir.join("README.md"), render_readme(manifest))
        .map_err(|error| format!("cannot write README.md: {error}"))?;
    Ok(())
}

/// A place that keeps subset folders.  GitHub is the real one; the tests use
/// a small in-memory store.
pub trait RemoteStore: Send + Sync {
    fn get(&self, path: &str) -> Result<Option<Vec<u8>>, String>;
    fn list(&self, dir: &str) -> Result<Vec<String>, String>;
    fn put_files(&self, files: &[(String, Vec<u8>)], message: &str) -> Result<String, String>;
    fn name(&self) -> String;
}

/// GitHub over the REST API.  It commits all files of one subset in one
/// commit with the Git Data API, so the history shows one post per extract.
pub struct GitHubStore {
    pub owner: String,
    pub repo: String,
    pub branch: String,
    token: Option<String>,
    pub api: String,
    // One agent keeps the TLS setup and connections across all GitHub calls.
    client: ureq::Agent,
}

impl GitHubStore {
    pub fn new(owner: &str, repo: &str, branch: &str, token: Option<String>) -> Self {
        Self {
            owner: owner.to_string(),
            repo: repo.to_string(),
            branch: branch.to_string(),
            token,
            api: "https://api.github.com".into(),
            client: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(30))
                .build(),
        }
    }

    /// Read the repo and branch from the environment.
    ///
    /// `LIVEMAC_GH_REPO` = `owner/repo`, `LIVEMAC_SUBSET_BRANCH` = branch, and
    /// the token from `LIVEMAC_GH_TOKEN`, `GITHUB_TOKEN` or `GH_TOKEN`.
    pub fn from_env() -> Self {
        let repo_text = std::env::var("LIVEMAC_GH_REPO").unwrap_or_else(|_| DEFAULT_REPO.into());
        let (owner, repo) = repo_text
            .split_once('/')
            .map(|(owner, repo)| (owner.to_string(), repo.to_string()))
            .unwrap_or_else(|| ("ddecoy067-cyber".into(), "livelymac".into()));
        let branch = std::env::var("LIVEMAC_SUBSET_BRANCH")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_BRANCH.into());
        let token = ["LIVEMAC_GH_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"]
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.trim().is_empty());
        Self::new(&owner, &repo, &branch, token)
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    fn request(&self, method: &str, url: &str) -> ureq::Request {
        let mut request = match method {
            "POST" => self.client.post(url),
            "PATCH" => self.client.patch(url),
            "PUT" => self.client.put(url),
            "DELETE" => self.client.delete(url),
            _ => self.client.get(url),
        };
        request = request
            .set("User-Agent", "livelymac-fontkit")
            .set("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = &self.token {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        request
    }

    fn api(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, (u16, String)> {
        let url = if path.starts_with("http") {
            path.to_string()
        } else {
            format!("{}{}", self.api, path)
        };
        let request = self
            .request(method, &url)
            .set("Accept", "application/vnd.github+json");
        let result = match body {
            Some(value) => request
                .set("Content-Type", "application/json")
                .send_string(&value.to_string()),
            None => request.call(),
        };
        match result {
            Ok(response) => {
                let text = response
                    .into_string()
                    .map_err(|error| (0u16, error.to_string()))?;
                if text.trim().is_empty() {
                    Ok(serde_json::Value::Null)
                } else {
                    serde_json::from_str(&text).map_err(|error| (0u16, error.to_string()))
                }
            }
            Err(ureq::Error::Status(code, response)) => {
                let text = response.into_string().unwrap_or_default();
                Err((code, text))
            }
            Err(error) => Err((0, error.to_string())),
        }
    }

    fn default_branch_sha(&self) -> Result<String, String> {
        let repo = self
            .api("GET", &format!("/repos/{}/{}", self.owner, self.repo), None)
            .map_err(|(code, text)| format!("cannot read repo: HTTP {code} {text}"))?;
        let branch = repo
            .get("default_branch")
            .and_then(|value| value.as_str())
            .unwrap_or("main");
        let reference = self
            .api(
                "GET",
                &format!("/repos/{}/{}/git/ref/heads/{branch}", self.owner, self.repo),
                None,
            )
            .map_err(|(code, text)| {
                format!("cannot read the default branch: HTTP {code} {text}")
            })?;
        reference
            .get("object")
            .and_then(|value| value.get("sha"))
            .and_then(|value| value.as_str())
            .map(str::to_string)
            .ok_or_else(|| "the branch has no commit".into())
    }

    fn branch_sha(&self) -> Result<String, String> {
        match self.api(
            "GET",
            &format!(
                "/repos/{}/{}/git/ref/heads/{}",
                self.owner, self.repo, self.branch
            ),
            None,
        ) {
            Ok(reference) => reference
                .get("object")
                .and_then(|value| value.get("sha"))
                .and_then(|value| value.as_str())
                .map(str::to_string)
                .ok_or_else(|| "the branch has no commit".into()),
            Err((404, _)) => {
                let sha = self.default_branch_sha()?;
                self.api(
                    "POST",
                    &format!("/repos/{}/{}/git/refs", self.owner, self.repo),
                    Some(&serde_json::json!({
                        "ref": format!("refs/heads/{}", self.branch),
                        "sha": sha,
                    })),
                )
                .map_err(|(code, text)| {
                    format!("cannot make branch {}: HTTP {code} {text}", self.branch)
                })?;
                Ok(sha)
            }
            Err((code, text)) => Err(format!(
                "cannot read branch {}: HTTP {code} {text}",
                self.branch
            )),
        }
    }

    fn commit_once(
        &self,
        files: &[(String, Vec<u8>)],
        message: &str,
    ) -> Result<String, (u16, String)> {
        let parent = self.branch_sha().map_err(|error| (0u16, error))?;
        let commit = self
            .api(
                "GET",
                &format!("/repos/{}/{}/git/commits/{parent}", self.owner, self.repo),
                None,
            )
            .map_err(|(code, text)| (code, text))?;
        let base_tree = commit
            .get("tree")
            .and_then(|value| value.get("sha"))
            .and_then(|value| value.as_str())
            .ok_or_else(|| (0u16, "the parent commit has no tree".to_string()))?
            .to_string();

        let mut entries = Vec::new();
        for (path, data) in files {
            let encoded = base64::engine::general_purpose::STANDARD.encode(data);
            let blob = self
                .api(
                    "POST",
                    &format!("/repos/{}/{}/git/blobs", self.owner, self.repo),
                    Some(&serde_json::json!({"content": encoded, "encoding": "base64"})),
                )
                .map_err(|(code, text)| (code, text))?;
            let sha = blob
                .get("sha")
                .and_then(|value| value.as_str())
                .ok_or_else(|| (0u16, "the blob was not stored".to_string()))?
                .to_string();
            entries.push(serde_json::json!({
                "path": path,
                "mode": "100644",
                "type": "blob",
                "sha": sha,
            }));
        }
        let tree = self
            .api(
                "POST",
                &format!("/repos/{}/{}/git/trees", self.owner, self.repo),
                Some(&serde_json::json!({"base_tree": base_tree, "tree": entries})),
            )
            .map_err(|(code, text)| (code, text))?;
        let tree_sha = tree
            .get("sha")
            .and_then(|value| value.as_str())
            .ok_or_else(|| (0u16, "the tree was not stored".to_string()))?;
        let new_commit = self
            .api(
                "POST",
                &format!("/repos/{}/{}/git/commits", self.owner, self.repo),
                Some(&serde_json::json!({
                    "message": message,
                    "tree": tree_sha,
                    "parents": [parent],
                })),
            )
            .map_err(|(code, text)| (code, text))?;
        let sha = new_commit
            .get("sha")
            .and_then(|value| value.as_str())
            .ok_or_else(|| (0u16, "the commit was not made".to_string()))?
            .to_string();
        self.api(
            "PATCH",
            &format!(
                "/repos/{}/{}/git/refs/heads/{}",
                self.owner, self.repo, self.branch
            ),
            Some(&serde_json::json!({"sha": sha, "force": false})),
        )
        .map_err(|(code, text)| (code, text))?;
        Ok(sha)
    }
}

impl RemoteStore for GitHubStore {
    fn get(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let url = format!(
            "{}/repos/{}/{}/contents/{}?ref={}",
            self.api, self.owner, self.repo, path, self.branch
        );
        let request = self
            .request("GET", &url)
            .set("Accept", "application/vnd.github.raw+json");
        match request.call() {
            Ok(response) => {
                let mut data = Vec::new();
                response
                    .into_reader()
                    .take(64 * 1024 * 1024 + 1)
                    .read_to_end(&mut data)
                    .map_err(|error| format!("cannot read {path}: {error}"))?;
                if data.len() > 64 * 1024 * 1024 {
                    return Err(format!("{path} is larger than 64 MB"));
                }
                Ok(Some(data))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(ureq::Error::Status(code, _)) => Err(format!("GitHub said HTTP {code} for {path}")),
            Err(error) => Err(format!("cannot reach GitHub for {path}: {error}")),
        }
    }

    fn list(&self, dir: &str) -> Result<Vec<String>, String> {
        let url = format!(
            "{}/repos/{}/{}/contents/{}?ref={}",
            self.api, self.owner, self.repo, dir, self.branch
        );
        let request = self
            .request("GET", &url)
            .set("Accept", "application/vnd.github+json");
        match request.call() {
            Ok(response) => {
                let text = response
                    .into_string()
                    .map_err(|error| format!("cannot read the folder {dir}: {error}"))?;
                let rows: serde_json::Value = serde_json::from_str(&text)
                    .map_err(|error| format!("bad folder answer: {error}"))?;
                Ok(rows
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter(|item| item.get("type").and_then(|v| v.as_str()) == Some("dir"))
                            .filter_map(|item| {
                                item.get("name")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string)
                            })
                            .collect()
                    })
                    .unwrap_or_default())
            }
            Err(ureq::Error::Status(404, _)) => Ok(Vec::new()),
            Err(ureq::Error::Status(code, _)) => Err(format!("GitHub said HTTP {code} for {dir}")),
            Err(error) => Err(format!("cannot reach GitHub for {dir}: {error}")),
        }
    }

    fn put_files(&self, files: &[(String, Vec<u8>)], message: &str) -> Result<String, String> {
        let mut last = String::new();
        for attempt in 0..3 {
            match self.commit_once(files, message) {
                Ok(sha) => return Ok(sha),
                Err((code, text)) => {
                    last = format!("HTTP {code} {}", text.chars().take(300).collect::<String>());
                    if attempt < 2 {
                        std::thread::sleep(Duration::from_millis(250 * (attempt as u64 + 1)));
                    }
                }
            }
        }
        Err(format!("GitHub commit failed: {last}"))
    }

    fn name(&self) -> String {
        format!("{}/{}@{}", self.owner, self.repo, self.branch)
    }
}

fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// Where downloaded subsets and their index live.
pub fn cache_root() -> PathBuf {
    if let Ok(path) = std::env::var("LIVEMAC_SUBSET_CACHE") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    #[cfg(target_os = "macos")]
    {
        home_dir().join("Library/Caches/LiveMac/subsets")
    }
    #[cfg(not(target_os = "macos"))]
    {
        home_dir().join(".cache/livemac/subsets")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct IndexEntry {
    pub key: String,
    pub title: String,
    pub family: String,
    pub source: String,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct LocalIndex {
    pub subsets: Vec<IndexEntry>,
}

pub fn read_index(root: &Path) -> LocalIndex {
    let path = root.join("index.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return LocalIndex::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn write_index(root: &Path, index: &LocalIndex) -> Result<(), String> {
    std::fs::create_dir_all(root)
        .map_err(|error| format!("cannot make {}: {error}", root.display()))?;
    let text = serde_json::to_string_pretty(index)
        .map_err(|error| format!("cannot save the index: {error}"))?;
    let temp = root.join(format!(".index-{}.json", std::process::id()));
    std::fs::write(&temp, format!("{text}\n"))
        .map_err(|error| format!("cannot write the index: {error}"))?;
    std::fs::rename(&temp, root.join("index.json"))
        .map_err(|error| format!("cannot replace the index: {error}"))?;
    Ok(())
}

pub fn update_index(root: &Path, entry: IndexEntry) -> Result<(), String> {
    let mut index = read_index(root);
    index.subsets.retain(|row| row.key != entry.key);
    index.subsets.push(entry);
    write_index(root, &index)
}

pub fn cached_subset(root: &Path, key: &str) -> Option<PathBuf> {
    if !is_key(key) {
        return None;
    }
    let target = root.join(key);
    if target.join("manifest.json").is_file() {
        Some(target)
    } else {
        None
    }
}

/// Copy a finished subset folder into the local cache and add it to the index.
pub fn cache_subset_dir(
    source_dir: &Path,
    manifest: &SubsetManifest,
    root: &Path,
) -> Result<PathBuf, String> {
    if !is_key(&manifest.key) {
        return Err("the subset key is not valid".into());
    }
    std::fs::create_dir_all(root)
        .map_err(|error| format!("cannot make {}: {error}", root.display()))?;
    let target = root.join(&manifest.key);
    if !target.join("manifest.json").is_file() {
        let temp = root.join(format!(
            ".tmp-{}-{}-{}",
            manifest.key,
            std::process::id(),
            now()
        ));
        let _ = std::fs::remove_dir_all(&temp);
        copy_tree(source_dir, &temp)?;
        match std::fs::rename(&temp, &target) {
            Ok(()) => {}
            Err(_) if target.join("manifest.json").is_file() => {
                let _ = std::fs::remove_dir_all(&temp);
            }
            Err(error) => {
                let _ = std::fs::remove_dir_all(&temp);
                return Err(format!("cannot store the subset: {error}"));
            }
        }
    }
    update_index(
        root,
        IndexEntry {
            key: manifest.key.clone(),
            title: manifest.title.clone(),
            family: manifest.family.clone(),
            source: manifest.source.clone(),
            updated_at: now(),
        },
    )?;
    Ok(target)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to)
        .map_err(|error| format!("cannot make {}: {error}", to.display()))?;
    let entries = std::fs::read_dir(from)
        .map_err(|error| format!("cannot read {}: {error}", from.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if name_text.starts_with('.') {
            continue;
        }
        let source = entry.path();
        let target = to.join(&name);
        if source.is_dir() {
            copy_tree(&source, &target)?;
        } else {
            std::fs::copy(&source, &target)
                .map_err(|error| format!("cannot copy {}: {error}", source.display()))?;
        }
    }
    Ok(())
}

/// Download one subset from the remote store into the cache.  It is a cache
/// hit if the folder is already there.
pub fn download_subset(key: &str, store: &dyn RemoteStore, root: &Path) -> Result<PathBuf, String> {
    if !is_key(key) {
        return Err("the subset key is not valid".into());
    }
    if let Some(found) = cached_subset(root, key) {
        return Ok(found);
    }
    let prefix = format!("subsets/{key}");
    let manifest_bytes = store
        .get(&format!("{prefix}/manifest.json"))?
        .ok_or_else(|| format!("subset {key} is not on {}", store.name()))?;
    let manifest: SubsetManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| format!("subset {key} has a bad manifest: {error}"))?;
    if manifest.key != key {
        return Err(format!("subset {key} names another key: {}", manifest.key));
    }
    if manifest.format > FORMAT_VERSION {
        return Err(format!(
            "subset {key} needs a newer tool (format {})",
            manifest.format
        ));
    }
    std::fs::create_dir_all(root)
        .map_err(|error| format!("cannot make {}: {error}", root.display()))?;
    let temp = root.join(format!(".tmp-{key}-{}-{}", std::process::id(), now()));
    let _ = std::fs::remove_dir_all(&temp);
    let result = (|| -> Result<(), String> {
        std::fs::create_dir_all(&temp)
            .map_err(|error| format!("cannot make the cache folder: {error}"))?;
        std::fs::write(temp.join("manifest.json"), &manifest_bytes)
            .map_err(|error| format!("cannot write the manifest: {error}"))?;
        // The README is the post; it is not in the hash list, so it is optional.
        if let Ok(Some(readme)) = store.get(&format!("{prefix}/README.md")) {
            std::fs::write(temp.join("README.md"), readme)
                .map_err(|error| format!("cannot write the README: {error}"))?;
        }
        for file in &manifest.files {
            if !safe_relative(&file.path) {
                return Err(format!("unsafe file path in subset: {}", file.path));
            }
            let data = store
                .get(&format!("{prefix}/{}", file.path))?
                .ok_or_else(|| format!("subset {key} is missing {}", file.path))?;
            if data.len() as u64 != file.bytes || sha256_hex(&data) != file.sha256 {
                return Err(format!(
                    "subset {key}: {} does not match its hash",
                    file.path
                ));
            }
            let target = temp.join(&file.path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("cannot make {}: {error}", parent.display()))?;
            }
            std::fs::write(&target, &data)
                .map_err(|error| format!("cannot write {}: {error}", target.display()))?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(error);
    }
    let target = root.join(key);
    if !target.join("manifest.json").is_file() {
        match std::fs::rename(&temp, &target) {
            Ok(()) => {}
            Err(_) if target.join("manifest.json").is_file() => {
                let _ = std::fs::remove_dir_all(&temp);
            }
            Err(error) => {
                let _ = std::fs::remove_dir_all(&temp);
                return Err(format!("cannot store the subset: {error}"));
            }
        }
    } else {
        let _ = std::fs::remove_dir_all(&temp);
    }
    update_index(
        root,
        IndexEntry {
            key: manifest.key.clone(),
            title: manifest.title.clone(),
            family: manifest.family.clone(),
            source: manifest.source.clone(),
            updated_at: now(),
        },
    )?;
    Ok(target)
}

/// Download every subset that the remote has and the cache does not.
pub fn fetch_all(store: &dyn RemoteStore, root: &Path) -> Vec<(String, Result<PathBuf, String>)> {
    let mut found = Vec::new();
    let keys = match store.list("subsets") {
        Ok(keys) => keys,
        Err(error) => return vec![("list".into(), Err(error))],
    };
    for key in keys {
        if !is_key(&key) {
            continue;
        }
        // `download_subset` already adds the index row for a new subset.
        let result = download_subset(&key, store, root);
        found.push((key, result));
    }
    found
}

/// Publish the files of a finished subset folder in one commit.
pub fn publish_subset(
    out_dir: &Path,
    manifest: &SubsetManifest,
    store: &dyn RemoteStore,
) -> Result<String, String> {
    if !is_key(&manifest.key) {
        return Err("the subset key is not valid".into());
    }
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let prefix = format!("subsets/{}", manifest.key);
    let manifest_bytes = std::fs::read(out_dir.join("manifest.json"))
        .map_err(|error| format!("cannot read manifest.json: {error}"))?;
    let readme_bytes = std::fs::read(out_dir.join("README.md"))
        .map_err(|error| format!("cannot read README.md: {error}"))?;
    files.push((format!("{prefix}/manifest.json"), manifest_bytes));
    files.push((format!("{prefix}/README.md"), readme_bytes));
    for file in &manifest.files {
        if !safe_relative(&file.path) {
            return Err(format!("unsafe file path in subset: {}", file.path));
        }
        let data = std::fs::read(out_dir.join(&file.path))
            .map_err(|error| format!("cannot read {}: {error}", file.path))?;
        // Never publish a file that does not match what the manifest promises.
        if data.len() as u64 != file.bytes || sha256_hex(&data) != file.sha256 {
            return Err(format!(
                "the subset file {} does not match its hash",
                file.path
            ));
        }
        files.push((format!("{prefix}/{}", file.path), data));
    }
    let message = commit_message(manifest);
    store.put_files(&files, &message)
}

/// Merge local previews: the files listed in `previews` are kept beside the
/// manifest, and their names are returned.
pub fn list_previews(out_dir: &Path, names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|name| safe_relative(name) && out_dir.join(name).is_file())
        .cloned()
        .collect()
}

/// The font family of the newest subset in the cache.  A plain text value for
/// a bar widget: it never needs a network read.
pub fn latest_family(root: &Path) -> Option<String> {
    let index = read_index(root);
    if let Some(entry) = index.subsets.last() {
        if !entry.family.trim().is_empty() {
            return Some(entry.family.clone());
        }
    }
    let mut rows: Vec<(u64, String)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !is_key(&name) {
                continue;
            }
            let path = entry.path().join("manifest.json");
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_slice::<SubsetManifest>(&bytes) else {
                continue;
            };
            rows.push((manifest.generated_at, manifest.family));
        }
    }
    rows.sort_by_key(|(at, _)| *at);
    rows.pop().map(|(_, family)| family)
}

/// The text a "font" bar widget shows.  An empty `source` or `latest` means
/// the newest subset; a key means that subset; anything else is a family name.
pub fn widget_text_with(source: &str, root: &Path) -> String {
    let source = source.trim();
    let index = read_index(root);
    if source.is_empty() || source.eq_ignore_ascii_case("latest") {
        return latest_family(root).unwrap_or_else(|| "No font".into());
    }
    if let Some(entry) = index.subsets.iter().rev().find(|entry| entry.key == source) {
        if !entry.family.trim().is_empty() {
            return entry.family.clone();
        }
    }
    if let Some(entry) = index
        .subsets
        .iter()
        .rev()
        .find(|entry| entry.family.eq_ignore_ascii_case(source))
    {
        return entry.family.clone();
    }
    let key = key_for_source(source);
    if let Some(family) = [source.to_string(), key]
        .iter()
        .filter_map(|key| cached_subset(root, key))
        .filter_map(|dir| std::fs::read(dir.join("manifest.json")).ok())
        .filter_map(|bytes| serde_json::from_slice::<SubsetManifest>(&bytes).ok())
        .map(|manifest| manifest.family)
        .next()
    {
        return family;
    }
    if source.len() <= 40 && !source.contains('/') && !source.contains('.') {
        // It can be a family name that was not cached yet.  Show it as typed.
        return source.to_string();
    }
    "No font".into()
}

/// The text a "font" bar widget shows, using the default cache folder.
pub fn widget_text(source: &str) -> String {
    widget_text_with(source, &cache_root())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct MemoryStore {
        files: Mutex<BTreeMap<String, Vec<u8>>>,
        messages: Mutex<Vec<String>>,
        commits: Mutex<u32>,
    }

    impl RemoteStore for Arc<MemoryStore> {
        fn get(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.files.lock().unwrap().get(path).cloned())
        }

        fn list(&self, dir: &str) -> Result<Vec<String>, String> {
            let prefix = format!("{dir}/");
            let files = self.files.lock().unwrap();
            let mut names = Vec::new();
            for path in files.keys() {
                if let Some(rest) = path.strip_prefix(&prefix) {
                    if let Some((name, _)) = rest.split_once('/') {
                        if !names.contains(&name.to_string()) {
                            names.push(name.to_string());
                        }
                    }
                }
            }
            Ok(names)
        }

        fn put_files(&self, files: &[(String, Vec<u8>)], message: &str) -> Result<String, String> {
            let mut store = self.files.lock().unwrap();
            for (path, data) in files {
                store.insert(path.clone(), data.clone());
            }
            self.messages.lock().unwrap().push(message.to_string());
            let mut commits = self.commits.lock().unwrap();
            *commits += 1;
            Ok(format!("commit-{}", *commits))
        }

        fn name(&self) -> String {
            "memory".into()
        }
    }

    fn manifest(key: &str, family: &str) -> SubsetManifest {
        SubsetManifest {
            format: FORMAT_VERSION,
            key: key.into(),
            title: "Sky Test".into(),
            source: "https://example.com/wallpaper".into(),
            generated_at: 1_700_000_000,
            tool: "fontkit test".into(),
            family: family.into(),
            characters: " AB".into(),
            letters: "AB".into(),
            font: Some(FontReport {
                file: "font.ttf".into(),
                family: family.into(),
                style: "Regular".into(),
                glyphs: 4,
                characters: "AB".into(),
                sha256: sha256_hex(b"font-bytes"),
                read_back: serde_json::json!({"family": family}),
            }),
            extraction: None,
            main_video: None,
            subsets: Vec::new(),
            text_images: Vec::new(),
            previews: vec!["preview.png".into()],
            files: Vec::new(),
            license: "Use only pictures you have the right to use.".into(),
            notes: String::new(),
        }
    }

    fn make_folder(dir: &Path, key: &str, family: &str) -> SubsetManifest {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("font.ttf"), b"font-bytes").unwrap();
        std::fs::write(dir.join("preview.png"), b"preview-bytes").unwrap();
        let mut row = manifest(key, family);
        row.files = vec![
            SubsetFile {
                path: "font.ttf".into(),
                bytes: 10,
                sha256: sha256_hex(b"font-bytes"),
            },
            SubsetFile {
                path: "preview.png".into(),
                bytes: 13,
                sha256: sha256_hex(b"preview-bytes"),
            },
        ];
        row = SubsetManifest::build_files(dir, row).unwrap();
        write_subset_files(dir, &row).unwrap();
        row
    }

    #[test]
    fn the_key_is_stable_and_safe() {
        let key = key_for_source("https://example.com/a");
        assert!(is_key(&key));
        assert_eq!(key, key_for_source("https://example.com/a"));
        assert_ne!(key, key_for_source("https://example.com/b"));
        assert!(!is_key("../etc"));
        assert!(safe_relative("assets/a.png"));
        assert!(!safe_relative("../a.png"));
        assert!(!safe_relative("/etc/passwd"));
        assert!(!safe_relative("a\\b"));
    }

    #[test]
    fn readme_and_commit_message_hold_the_facts() {
        let row = manifest(&key_for_source("x"), "Sky Letters");
        let readme = render_readme(&row);
        assert!(readme.contains("Sky Letters"));
        assert!(readme.contains("preview.png"));
        assert!(readme.contains("![preview.png](preview.png)"));
        assert!(readme.contains("https://example.com/wallpaper"));
        let message = commit_message(&row);
        assert!(message.contains("Sky Letters"));
        assert!(message.contains("preview.png"));
        assert!(message.contains(&row.key));
    }

    #[test]
    fn publish_then_download_on_another_machine() {
        let dir = std::env::temp_dir().join(format!("fontkit-subset-{}", std::process::id()));
        let key = key_for_source("https://example.com/wallpaper");
        let row = make_folder(&dir, &key, "Sky Letters");
        let remote = Arc::new(MemoryStore::default());
        // The trait is implemented for Arc<MemoryStore>, so pass it directly.
        let sha = publish_subset(&dir, &row, &Arc::clone(&remote)).expect("publish");
        assert!(sha.starts_with("commit-"));
        let message = remote.messages.lock().unwrap()[0].clone();
        assert!(message.contains("Sky Letters"));
        assert!(message.contains("preview.png"));

        // Another machine has an empty cache and downloads instead of building.
        let cache = std::env::temp_dir().join(format!("fontkit-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let found = download_subset(&key, &Arc::clone(&remote), &cache).expect("download");
        assert!(found.join("font.ttf").is_file());
        assert!(found.join("manifest.json").is_file());
        let readme = std::fs::read_to_string(found.join("README.md")).unwrap();
        assert!(readme.contains("Sky Letters"));
        // A second call is a cache hit and does not ask the remote again.
        assert_eq!(cached_subset(&cache, &key), Some(found.clone()));
        let listed = remote.list("subsets").unwrap();
        assert!(listed.contains(&key));
        let all = fetch_all(&Arc::clone(&remote), &cache);
        assert_eq!(all.len(), 1);
        assert!(all[0].1.is_ok());
        assert_eq!(widget_text_with("latest", &cache), "Sky Letters");
        assert_eq!(widget_text_with(&key, &cache), "Sky Letters");
        let _ = std::fs::remove_dir_all(&cache);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tampered_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("fontkit-tamper-{}", std::process::id()));
        let key = key_for_source("https://example.com/tamper");
        let row = make_folder(&dir, &key, "Tamper");
        let remote = Arc::new(MemoryStore::default());
        publish_subset(&dir, &row, &Arc::clone(&remote)).expect("publish");
        remote
            .files
            .lock()
            .unwrap()
            .insert(format!("subsets/{key}/font.ttf"), b"bad-bytes!".to_vec());
        let cache =
            std::env::temp_dir().join(format!("fontkit-tamper-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        assert!(download_subset(&key, &Arc::clone(&remote), &cache).is_err());
        assert!(cached_subset(&cache, &key).is_none());
        let _ = std::fs::remove_dir_all(&cache);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_changed_file_is_not_published() {
        let dir = std::env::temp_dir().join(format!("fontkit-publish-{}", std::process::id()));
        let key = key_for_source("https://example.com/publish");
        let row = make_folder(&dir, &key, "Publish");
        let remote = Arc::new(MemoryStore::default());
        std::fs::write(dir.join("font.ttf"), b"changed!!").unwrap();
        assert!(publish_subset(&dir, &row, &Arc::clone(&remote)).is_err());
        assert!(remote.files.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
