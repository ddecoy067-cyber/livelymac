//! Read a page, look at all its media, and separate the main video from the
//! other assets (the "subsets").
//!
//! The main video is the live wallpaper: the tool gives points for a `<video>`
//! tag, an `og:video` tag, a video file extension, the file size and a name
//! that hints at the wallpaper.  Names such as "thumbnail" or "poster" cost
//! points.  The asset with the highest score wins, and the report says why.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::image::{self, PictureError};
use crate::shapes;

pub const PAGE_BYTES: usize = 8 * 1024 * 1024;
pub const PICTURE_BYTES: usize = 24 * 1024 * 1024;
pub const TOTAL_BYTES: usize = 128 * 1024 * 1024;
pub const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15";

const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const VIDEO_EXT: &[&str] = &["mp4", "webm", "mov", "m4v", "ogv"];
const SKIP_EXT: &[&str] = &[
    "css", "js", "mjs", "json", "xml", "txt", "woff", "woff2", "ttf", "otf", "eot", "html", "htm",
    "zip", "exe", "dmg", "pdf", "ico", "svg",
];

/// One media file that the page points at.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScrapedAsset {
    pub url: String,
    /// video, image or other
    pub kind: String,
    /// main-video, preview, text, image, video or other
    pub role: String,
    /// Path inside the subset folder, for example `assets/live.mp4`.
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub has_text: bool,
    pub text_lines: usize,
    pub shapes: usize,
    pub score: i32,
    pub reason: String,
}

/// What a scrape found.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScrapeReport {
    pub page: String,
    pub title: String,
    pub fetched_at: u64,
    pub main_video: Option<ScrapedAsset>,
    pub subsets: Vec<ScrapedAsset>,
    pub assets: Vec<ScrapedAsset>,
    pub text_images: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Hints {
    explicit_video: bool,
    og_video: bool,
    og_image: bool,
    poster: bool,
}

impl Hints {
    fn merge(&mut self, other: Hints) {
        self.explicit_video |= other.explicit_video;
        self.og_video |= other.og_video;
        self.og_image |= other.og_image;
        self.poster |= other.poster;
    }
}

struct Candidate {
    url: String,
    hints: Hints,
}

fn agent() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT
        .get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(30))
                .redirects(0)
                .build()
        })
        .clone()
}

fn ipv4_allowed(v4: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = v4.octets();
    !(a == 0
        || a == 10
        || a == 127
        || a >= 224
        || (a == 100 && (b & 0xC0) == 64)
        || (a == 169 && b == 254)
        || (a == 172 && (b & 0xF0) == 16)
        || (a == 192 && b == 168)
        || (a == 192 && b == 0)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51)
        || (a == 203 && b == 0))
}

fn ip_allowed(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(v4) => ipv4_allowed(v4),
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return ipv4_allowed(v4);
            }
            if let Some(v4) = v6.to_ipv4() {
                return ipv4_allowed(v4);
            }
            let first = v6.segments()[0];
            let loopback =
                v6 == std::net::Ipv6Addr::LOCALHOST || v6 == std::net::Ipv6Addr::UNSPECIFIED;
            !(loopback
                || (first & 0xFE00) == 0xFC00
                || (first & 0xFFC0) == 0xFE80
                || (first & 0xFF00) == 0xFF00)
        }
    }
}

/// True for an address the scraper may read.  Local and private hosts are
/// refused, the same rule the wallpaper engine uses.
pub fn allowed_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty()
        || name == "localhost"
        || [".localhost", ".local", ".internal", ".home.arpa"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
    {
        return false;
    }
    if let Ok(address) = bare_host(&name).parse::<std::net::IpAddr>() {
        return ip_allowed(address);
    }
    true
}

/// Host text without the brackets that an IPv6 literal has.
fn bare_host(name: &str) -> &str {
    name.strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(name)
}

/// Check the addresses a host name points at.  A public name that points at
/// a local or private address is refused.
fn resolved_allowed(url: &str) -> Result<(), String> {
    let Ok(parsed) = Url::parse(url) else {
        return Err(format!("refused address: {url}"));
    };
    let Some(host) = parsed.host_str() else {
        return Err(format!("refused address: {url}"));
    };
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if bare_host(&name).parse::<std::net::IpAddr>().is_ok() {
        return Ok(());
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addresses = (bare_host(&name), port)
        .to_socket_addrs()
        .map_err(|error| format!("cannot find the address of {host}: {error}"))?;
    let mut any = false;
    for address in addresses {
        any = true;
        if !ip_allowed(address.ip()) {
            return Err(format!(
                "refused address: {url} points at a local or private host"
            ));
        }
    }
    if !any {
        return Err(format!("cannot find the address of {host}"));
    }
    Ok(())
}

fn check_url(url: &str, allow_local: bool) -> Result<(), String> {
    if allow_local {
        return Ok(());
    }
    if !allowed_url(url) {
        return Err(format!("refused address: {url}"));
    }
    resolved_allowed(url)
}

/// The target of one redirect, refused when it leaves the public web.
fn redirect_url(from: &str, location: &str, allow_local: bool) -> Result<String, String> {
    let base = Url::parse(from).map_err(|_| format!("bad address: {from}"))?;
    let next = base
        .join(location.trim())
        .map_err(|error| format!("bad redirect from {from}: {error}"))?;
    if !matches!(next.scheme(), "http" | "https") {
        return Err(format!("refused redirect address: {next}"));
    }
    let next = next.to_string();
    check_url(&next, allow_local).map_err(|_| format!("refused redirect address: {next}"))?;
    Ok(next)
}

pub struct Fetched {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// Read one URL with browser headers, a size limit and retries on a busy site.
pub fn fetch_url(url: &str, max_bytes: usize, attempts: u32) -> Result<Fetched, String> {
    fetch_url_inner(url, max_bytes, attempts, false)
}

fn fetch_url_inner(
    url: &str,
    max_bytes: usize,
    attempts: u32,
    allow_local: bool,
) -> Result<Fetched, String> {
    check_url(url, allow_local)?;
    let client = agent();
    let mut problem = String::from("no answer");
    for attempt in 0..attempts.max(1) {
        let mut current = url.to_string();
        let mut redirects = 0usize;
        loop {
            let answer = client
                .get(&current)
                .set("User-Agent", BROWSER_UA)
                .set(
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8",
                )
                .set("Accept-Language", "en-US,en;q=0.9")
                .call();
            match answer {
                Ok(response) => {
                    let content_type = response.content_type().to_string();
                    if let Some(length) = response
                        .header("Content-Length")
                        .and_then(|value| value.parse::<usize>().ok())
                    {
                        if length > max_bytes {
                            return Err(format!("{current} is larger than the limit"));
                        }
                    }
                    let mut bytes = Vec::new();
                    response
                        .into_reader()
                        .take(max_bytes as u64 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|error| format!("cannot read {current}: {error}"))?;
                    if bytes.len() > max_bytes {
                        return Err(format!("{current} is larger than the limit"));
                    }
                    return Ok(Fetched {
                        bytes,
                        content_type,
                    });
                }
                Err(ureq::Error::Status(code, response))
                    if matches!(code, 301 | 302 | 303 | 307 | 308) =>
                {
                    let Some(location) = response.header("Location") else {
                        problem = format!("HTTP {code} without a redirect target");
                        return Err(format!("could not read {url}: {problem}"));
                    };
                    redirects += 1;
                    if redirects > 5 {
                        return Err(format!("too many redirects from {url}"));
                    }
                    current = redirect_url(&current, location, allow_local)?;
                }
                Err(ureq::Error::Status(code, response)) => {
                    problem = format!("HTTP {code}");
                    if !matches!(code, 403 | 429 | 503) || attempt + 1 >= attempts.max(1) {
                        return Err(format!("could not read {url}: {problem}"));
                    }
                    let wait = response
                        .header("Retry-After")
                        .and_then(|value| value.trim().parse::<u64>().ok())
                        .unwrap_or(1u64 << attempt.min(3))
                        .min(8);
                    if wait > 0 {
                        std::thread::sleep(Duration::from_secs(wait));
                    }
                    break;
                }
                Err(error) => {
                    problem = error.to_string();
                    if attempt + 1 >= attempts.max(1) {
                        return Err(format!("could not read {url}: {problem}"));
                    }
                    let wait = (1u64 << attempt.min(3)).min(8);
                    std::thread::sleep(Duration::from_secs(wait));
                    break;
                }
            }
        }
    }
    Err(format!("could not read {url}: {problem}"))
}

fn decode_html(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.len() > PAGE_BYTES {
        text.chars().take(PAGE_BYTES).collect()
    } else {
        text.into_owned()
    }
}

/// Read the page text from a saved file or from the network.
pub fn page_html(url: &str, saved: Option<&Path>) -> Result<String, String> {
    page_html_inner(url, saved, false)
}

fn page_html_inner(url: &str, saved: Option<&Path>, allow_local: bool) -> Result<String, String> {
    if let Some(path) = saved {
        let data = std::fs::read(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        return Ok(decode_html(&data));
    }
    if !allow_local && !allowed_url(url) {
        return Err(format!("refused address: {url}"));
    }
    match fetch_url_inner(url, PAGE_BYTES, 3, allow_local) {
        Ok(fetched) => Ok(decode_html(&fetched.bytes)),
        Err(error) => Err(format!(
            "{error}\nIf the site is behind a bot check, save the page in your browser \
             (File > Save As, HTML only) and pass --page saved.html"
        )),
    }
}

fn regex(pattern: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("scrape regex"))
}

fn attr_urls(html: &str) -> Vec<(String, Hints)> {
    static ATTR: OnceLock<Regex> = OnceLock::new();
    static SRCSET: OnceLock<Regex> = OnceLock::new();
    let mut found: Vec<(String, Hints)> = Vec::new();
    let attr = regex(
        r#"(?i)\b(src|href|data-src|poster)\s*=\s*["']([^"']+)["']"#,
        &ATTR,
    );
    for capture in attr.captures_iter(html) {
        let name = capture[1].to_ascii_lowercase();
        let value = capture[2].trim();
        if value.is_empty() {
            continue;
        }
        let hints = Hints {
            poster: name == "poster",
            ..Hints::default()
        };
        let candidate = value.split_whitespace().next().unwrap_or(value);
        found.push((candidate.to_string(), hints));
    }
    let srcset = regex(r#"(?i)\bsrcset\s*=\s*["']([^"']+)["']"#, &SRCSET);
    for capture in srcset.captures_iter(html) {
        for part in capture[1].split(',') {
            let candidate = part.trim().split_whitespace().next().unwrap_or("");
            if !candidate.is_empty() {
                found.push((candidate.to_string(), Hints::default()));
            }
        }
    }
    found
}

fn collect_candidates(html: &str, base: &Url) -> Vec<Candidate> {
    let mut order: Vec<String> = Vec::new();
    let mut hints_by_url: HashMap<String, Hints> = HashMap::new();
    let mut add = |raw: &str, hints: Hints| {
        let raw = raw.trim();
        if raw.is_empty()
            || raw.starts_with("data:")
            || raw.starts_with('#')
            || raw.starts_with("mailto:")
            || raw.starts_with("tel:")
            || raw.starts_with("javascript:")
        {
            return;
        }
        let Ok(joined) = base.join(raw) else {
            return;
        };
        if joined.scheme() != "http" && joined.scheme() != "https" {
            return;
        }
        let mut joined = joined;
        joined.set_fragment(None);
        let key = joined.to_string();
        let entry = hints_by_url.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            Hints::default()
        });
        entry.merge(hints);
    };

    static VIDEO_BLOCK: OnceLock<Regex> = OnceLock::new();
    static SOURCE: OnceLock<Regex> = OnceLock::new();
    static META: OnceLock<Regex> = OnceLock::new();
    // A <video> block and its <source> children are the strongest hint.
    let video_block = regex(r"(?is)<video\b[^>]*>.*?</video>", &VIDEO_BLOCK);
    for block in video_block.find_iter(html) {
        let text = block.as_str();
        for (raw, _) in attr_urls(text) {
            add(
                &raw,
                Hints {
                    explicit_video: true,
                    ..Hints::default()
                },
            );
        }
    }
    let source = regex(
        r#"(?is)<source\b[^>]*\bsrc\s*=\s*["']([^"']+)["']"#,
        &SOURCE,
    );
    for capture in source.captures_iter(html) {
        let raw = &capture[1];
        let video = VIDEO_EXT.contains(&extension_of(raw).as_str());
        add(
            raw,
            Hints {
                explicit_video: video,
                ..Hints::default()
            },
        );
    }
    // Open Graph and Twitter cards name the preview video and picture.
    let meta = regex(r"(?is)<meta\b[^>]*>", &META);
    for tag in meta.find_iter(html) {
        let text = tag.as_str();
        let lower = text.to_ascii_lowercase();
        let Some(content_at) = lower.find("content=") else {
            continue;
        };
        let rest = &text[content_at + 8..];
        let quote = match rest.chars().next() {
            Some(ch) if ch == '"' || ch == '\'' => ch,
            _ => continue,
        };
        let after = &rest[quote.len_utf8()..];
        let Some(end) = after.find(quote) else {
            continue;
        };
        let content = &after[..end];
        if lower.contains("og:video") || lower.contains("twitter:player") {
            add(
                content,
                Hints {
                    og_video: true,
                    explicit_video: true,
                    ..Hints::default()
                },
            );
        } else if lower.contains("og:image") || lower.contains("twitter:image") {
            add(
                content,
                Hints {
                    og_image: true,
                    ..Hints::default()
                },
            );
        }
    }
    for (raw, hints) in attr_urls(html) {
        add(&raw, hints);
    }

    order
        .into_iter()
        .map(|url| Candidate {
            hints: hints_by_url.get(&url).copied().unwrap_or_default(),
            url,
        })
        .collect()
}

fn extension_of(url: &str) -> String {
    let path = Url::parse(url)
        .map(|parsed| parsed.path().to_string())
        .unwrap_or_else(|_| url.to_string());
    path.rsplit('/')
        .next()
        .unwrap_or("")
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn likely_media(candidate: &Candidate) -> bool {
    if candidate.hints.explicit_video
        || candidate.hints.og_video
        || candidate.hints.og_image
        || candidate.hints.poster
    {
        return true;
    }
    let ext = extension_of(&candidate.url);
    if IMAGE_EXT.contains(&ext.as_str()) || VIDEO_EXT.contains(&ext.as_str()) {
        return true;
    }
    if SKIP_EXT.contains(&ext.as_str()) {
        return false;
    }
    // A path with no extension may still be an image endpoint; let the bytes
    // decide.  A path with an unknown extension is not worth a request.
    ext.is_empty()
}

/// Score a video candidate as the main live wallpaper video.
fn score_video(asset: &ScrapedAsset, hints: Hints) -> (i32, String) {
    let mut score = 0i32;
    let mut reasons: Vec<String> = Vec::new();
    if hints.explicit_video {
        score += 100;
        reasons.push("video tag +100".into());
    }
    if hints.og_video {
        score += 90;
        reasons.push("og:video +90".into());
    }
    score += 20;
    reasons.push("video file +20".into());
    let ext = extension_of(&asset.url);
    if ext == "mp4" || ext == "webm" || ext == "mov" {
        score += 10;
        reasons.push(format!("{ext} +10"));
    }
    let megabytes = asset.bytes as f64 / 1_048_576.0;
    let size_points = megabytes.min(200.0).round() as i32;
    score += size_points;
    reasons.push(format!("{megabytes:.1} MB +{size_points}"));
    let name = asset
        .url
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    for hint in [
        "preview",
        "wallpaper",
        "main",
        "live",
        "loop",
        "background",
        "scene",
        "video",
    ] {
        if name.contains(hint) || asset.file.to_ascii_lowercase().contains(hint) {
            score += 20;
            reasons.push(format!("name '{hint}' +20"));
            break;
        }
    }
    for hint in [
        "thumb", "poster", "sample", "teaser", "trailer", "icon", "logo", "avatar",
    ] {
        if name.contains(hint) || asset.file.to_ascii_lowercase().contains(hint) {
            score -= 40;
            reasons.push(format!("name '{hint}' -40"));
            break;
        }
    }
    (score, reasons.join(", "))
}

fn safe_file_name(url: &str, kind: &str) -> String {
    let path = Url::parse(url)
        .map(|parsed| parsed.path().to_string())
        .unwrap_or_else(|_| url.to_string());
    let raw = path.rsplit('/').next().unwrap_or("");
    let decoded = raw.replace("%20", "_");
    let mut name: String = decoded
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    while name.starts_with('.') {
        name.remove(0);
    }
    if name.is_empty() {
        name = "asset".into();
    }
    let has_ext = name
        .rsplit('.')
        .next()
        .map(|ext| ext.len() <= 5 && ext.chars().all(|ch| ch.is_ascii_alphanumeric()))
        .unwrap_or(false)
        && name.contains('.');
    if !has_ext {
        let ext = match kind {
            "image" => "img",
            "video" => "mp4",
            _ => "bin",
        };
        name.push('.');
        name.push_str(ext);
    }
    name
}

fn unique_name(used: &mut BTreeSet<String>, name: String) -> String {
    if used.insert(name.clone()) {
        return name;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_string(), format!(".{ext}")),
        None => (name.clone(), String::new()),
    };
    for index in 1..10_000 {
        let candidate = format!("{stem}-{index}{ext}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    format!("{stem}-extra{ext}")
}

fn look_at_image(bytes: &[u8]) -> Result<(u32, u32, bool, usize, usize), PictureError> {
    let picture = image::load_bytes(bytes)?;
    let width = picture.width as u32;
    let height = picture.height as u32;
    let small = image::shrink(&picture, 1400);
    let (_parts, lines) = shapes::find_text(&small, 0);
    let text_lines: usize = lines.len();
    let count: usize = lines.iter().map(Vec::len).sum();
    Ok((width, height, text_lines > 0, text_lines, count))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .unwrap_or(0)
}

/// Scrape a page into `out_dir`.  Assets go to `out_dir/assets`, and the full
/// report goes to `out_dir/scrape.json`.
pub fn scrape(
    url: &str,
    out_dir: &Path,
    saved: Option<&Path>,
    limit: usize,
) -> Result<ScrapeReport, String> {
    scrape_inner(url, out_dir, saved, limit, false)
}

fn scrape_inner(
    url: &str,
    out_dir: &Path,
    saved: Option<&Path>,
    limit: usize,
    allow_local: bool,
) -> Result<ScrapeReport, String> {
    let base = Url::parse(url).map_err(|error| format!("bad page address: {error}"))?;
    if base.scheme() != "http" && base.scheme() != "https" {
        return Err("the page address must start with http:// or https://".into());
    }
    if !allow_local && !allowed_url(url) {
        return Err(format!("refused address: {url}"));
    }
    let html = page_html_inner(url, saved, allow_local)?;
    static TITLE: OnceLock<Regex> = OnceLock::new();
    let title = regex(r"(?is)<title\b[^>]*>(.*?)</title>", &TITLE)
        .captures(&html)
        .map(|capture| {
            capture[1]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(200)
                .collect::<String>()
        })
        .unwrap_or_default();

    let candidates = collect_candidates(&html, &base);
    let assets_dir = out_dir.join("assets");
    // A new scrape replaces the old assets, so no file from an earlier run stays.
    if assets_dir.exists() {
        std::fs::remove_dir_all(&assets_dir)
            .map_err(|error| format!("cannot clear {}: {error}", assets_dir.display()))?;
    }
    std::fs::create_dir_all(&assets_dir)
        .map_err(|error| format!("cannot make {}: {error}", assets_dir.display()))?;

    let mut used_names: BTreeSet<String> = BTreeSet::new();
    let mut assets: Vec<ScrapedAsset> = Vec::new();
    let mut total_bytes = 0usize;
    let mut tried = 0usize;
    let limit = limit.max(1);

    for candidate in &candidates {
        if assets.len() >= limit || tried >= limit * 3 + 12 {
            break;
        }
        if !likely_media(candidate) {
            continue;
        }
        tried += 1;
        let fetched = match fetch_url_inner(&candidate.url, PICTURE_BYTES, 1, allow_local) {
            Ok(fetched) => fetched,
            Err(_) => continue,
        };
        if total_bytes + fetched.bytes.len() > TOTAL_BYTES {
            break;
        }
        let sniffed = image::sniff_kind(&fetched.bytes);
        let content_type = fetched.content_type.to_ascii_lowercase();
        let (kind, ext_hint) = if image::is_picture_kind(sniffed) {
            ("image".to_string(), sniffed.to_string())
        } else if matches!(sniffed, "mp4" | "webm")
            || content_type.starts_with("video/")
            || matches!(
                extension_of(&candidate.url).as_str(),
                "mp4" | "webm" | "mov" | "m4v" | "ogv"
            )
        {
            let ext = if sniffed == "mp4" || content_type.contains("mp4") {
                "mp4"
            } else if sniffed == "webm" || content_type.contains("webm") {
                "webm"
            } else {
                "mp4"
            };
            ("video".to_string(), ext.to_string())
        } else {
            continue;
        };

        let mut file_name = safe_file_name(&candidate.url, &kind);
        if kind == "image" {
            // Use the real picture kind in the file extension.
            if let Some((stem, _)) = file_name.rsplit_once('.') {
                file_name = format!(
                    "{stem}.{}",
                    if ext_hint == "jpeg" {
                        "jpg"
                    } else {
                        ext_hint.as_str()
                    }
                );
            }
        } else if let Some((stem, _)) = file_name.rsplit_once('.') {
            file_name = format!("{stem}.{ext_hint}");
        }
        let file_name = unique_name(&mut used_names, file_name);
        let relative = format!("assets/{file_name}");

        let mut width = None;
        let mut height = None;
        let mut has_text = false;
        let mut text_lines = 0usize;
        let mut shape_count = 0usize;
        if kind == "image" {
            match look_at_image(&fetched.bytes) {
                Ok((w, h, text, lines, count)) => {
                    width = Some(w);
                    height = Some(h);
                    has_text = text;
                    text_lines = lines;
                    shape_count = count;
                }
                Err(_) => continue,
            }
        }
        let target = out_dir.join(&relative);
        std::fs::write(&target, &fetched.bytes)
            .map_err(|error| format!("cannot write {}: {error}", target.display()))?;
        total_bytes += fetched.bytes.len();
        assets.push(ScrapedAsset {
            url: candidate.url.clone(),
            kind,
            role: "other".into(),
            file: relative,
            bytes: fetched.bytes.len() as u64,
            sha256: crate::subsets::sha256_hex(&fetched.bytes),
            width,
            height,
            has_text,
            text_lines,
            shapes: shape_count,
            score: 0,
            reason: String::new(),
        });
    }

    // Choose the main video.  Only a video can be the main video.
    let mut best_index: Option<usize> = None;
    let mut best_score = i32::MIN;
    let mut best_reason = String::new();
    for (index, asset) in assets.iter_mut().enumerate() {
        if asset.kind != "video" {
            continue;
        }
        let hints = candidates
            .iter()
            .find(|candidate| candidate.url == asset.url)
            .map(|candidate| candidate.hints)
            .unwrap_or_default();
        let (score, reason) = score_video(asset, hints);
        asset.score = score;
        asset.reason = reason;
        if score > best_score {
            best_score = score;
            best_index = Some(index);
            best_reason = asset.reason.clone();
        }
    }
    let main_video = best_index.map(|index| {
        let mut asset = assets[index].clone();
        asset.role = "main-video".into();
        asset.score = best_score;
        asset.reason = best_reason.clone();
        asset
    });
    let main_file = main_video.as_ref().map(|asset| asset.file.clone());
    for asset in &mut assets {
        if Some(&asset.file) == main_file.as_ref() {
            asset.role = "main-video".into();
            continue;
        }
        let is_preview = asset.kind == "image"
            && candidates
                .iter()
                .find(|candidate| candidate.url == asset.url)
                .map(|candidate| candidate.hints.poster || candidate.hints.og_image)
                .unwrap_or(false);
        asset.role = if is_preview {
            "preview".into()
        } else if asset.kind == "image" && asset.has_text {
            "text".into()
        } else if asset.kind == "image" {
            "image".into()
        } else if asset.kind == "video" {
            "video".into()
        } else {
            "other".into()
        };
    }
    let subsets: Vec<ScrapedAsset> = assets
        .iter()
        .filter(|asset| Some(&asset.file) != main_file.as_ref())
        .cloned()
        .collect();
    let text_images: Vec<String> = assets
        .iter()
        .filter(|asset| asset.kind == "image" && asset.has_text)
        .map(|asset| asset.file.clone())
        .collect();

    let report = ScrapeReport {
        page: url.to_string(),
        title,
        fetched_at: now(),
        main_video,
        subsets,
        assets,
        text_images,
    };
    std::fs::create_dir_all(out_dir)
        .map_err(|error| format!("cannot make {}: {error}", out_dir.display()))?;
    let report_path = out_dir.join("scrape.json");
    let text = serde_json::to_string_pretty(&report)
        .map_err(|error| format!("cannot save the scrape report: {error}"))?;
    std::fs::write(&report_path, format!("{text}\n"))
        .map_err(|error| format!("cannot write {}: {error}", report_path.display()))?;
    Ok(report)
}

/// Copy the image files of a scrape into `target_dir`, so a subset can carry
/// its own pictures.  It returns the new relative names.
pub fn copy_images(
    report: &ScrapeReport,
    source_dir: &Path,
    target_dir: &Path,
    max: usize,
) -> Result<Vec<String>, String> {
    let mut copied = Vec::new();
    let images: Vec<&ScrapedAsset> = report
        .assets
        .iter()
        .filter(|asset| asset.kind == "image")
        .take(max)
        .collect();
    for (index, asset) in images.iter().enumerate() {
        let source = source_dir.join(&asset.file);
        let Ok(data) = std::fs::read(&source) else {
            continue;
        };
        let name = format!(
            "images/{:02}-{}",
            index + 1,
            asset.file.rsplit('/').next().unwrap_or("image")
        );
        let target = target_dir.join(&name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot make {}: {error}", parent.display()))?;
        }
        std::fs::write(&target, data)
            .map_err(|error| format!("cannot write {}: {error}", target.display()))?;
        copied.push(name);
    }
    Ok(copied)
}

/// Find an asset by its file name in a report.
pub fn asset_by_file<'a>(report: &'a ScrapeReport, file: &str) -> Option<&'a ScrapedAsset> {
    report.assets.iter().find(|asset| asset.file == file)
}

/// The path of the main video inside a report's folder.
pub fn main_video_path(report: &ScrapeReport, base: &Path) -> Option<PathBuf> {
    report
        .main_video
        .as_ref()
        .map(|video| base.join(&video.file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// A tiny HTTP server for tests.  Each request path maps to one answer.
    pub(crate) struct TestServer {
        pub url: String,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
        pub paths: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl TestServer {
        pub(crate) fn start(routes: Vec<(&str, u16, &str, Vec<u8>)>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            listener.set_nonblocking(true).expect("nonblocking");
            let port = listener.local_addr().expect("addr").port();
            let stop = Arc::new(AtomicBool::new(false));
            let paths = Arc::new(std::sync::Mutex::new(Vec::new()));
            let routes: HashMap<String, (u16, String, Vec<u8>)> = routes
                .into_iter()
                .map(|(path, code, kind, body)| (path.to_string(), (code, kind.to_string(), body)))
                .collect();
            let stop_thread = stop.clone();
            let paths_thread = paths.clone();
            let handle = std::thread::spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let mut buffer = [0u8; 4096];
                            let read = stream.read(&mut buffer).unwrap_or(0);
                            let request = String::from_utf8_lossy(&buffer[..read]);
                            let path = request
                                .lines()
                                .next()
                                .and_then(|line| line.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_string();
                            paths_thread.lock().unwrap().push(path.clone());
                            let (code, kind, body) = routes.get(&path).cloned().unwrap_or((
                                404,
                                "text/plain".into(),
                                Vec::new(),
                            ));
                            let head = format!(
                                "HTTP/1.1 {code} OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nRetry-After: 0\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(head.as_bytes());
                            let _ = stream.write_all(&body);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                url: format!("http://127.0.0.1:{port}"),
                stop,
                handle: Some(handle),
                paths,
            }
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn image_bytes() -> Vec<u8> {
        let picture = shapes::tests::line_of("ABC", 6, 10);
        image::encode_png(&picture).expect("png")
    }

    #[test]
    fn a_local_address_is_refused() {
        assert!(!allowed_url("http://127.0.0.1/x"));
        assert!(!allowed_url("http://localhost/x"));
        assert!(!allowed_url("http://192.168.1.2/x"));
        assert!(!allowed_url("http://[::1]/x"));
        assert!(!allowed_url("http://[fe80::1]/x"));
        assert!(!allowed_url("http://[fd00::1]/x"));
        assert!(!allowed_url("http://[::ffff:127.0.0.1]/x"));
        assert!(!allowed_url("http://[::ffff:192.168.1.2]/x"));
        assert!(!allowed_url("http://[::ffff:10.0.0.1]/x"));
        assert!(!allowed_url("http://[::127.0.0.1]/x"));
        assert!(!allowed_url("file:///etc/passwd"));
        assert!(allowed_url("https://example.com/page"));
        assert!(allowed_url("http://[::ffff:8.8.8.8]/x"));
    }

    #[test]
    fn a_redirect_to_a_local_address_is_refused() {
        assert!(
            redirect_url("https://example.com/page", "http://127.0.0.1/secret", false).is_err()
        );
        assert!(redirect_url(
            "https://example.com/page",
            "http://[::ffff:127.0.0.1]/secret",
            false
        )
        .is_err());
        assert!(redirect_url("https://example.com/page", "file:///etc/passwd", false).is_err());
        assert_eq!(
            redirect_url("https://example.com/page", "/next", true).expect("redirect"),
            "https://example.com/next"
        );
    }

    #[test]
    fn candidates_come_from_tags_and_open_graph() {
        let base = Url::parse("https://example.com/wallpaper/1").unwrap();
        let html = r#"
            <html><head><title>Sky</title>
            <meta property="og:video" content="/media/live.mp4">
            <meta property="og:image" content="https://cdn.example.com/thumb.jpg">
            </head><body>
            <video autoplay loop><source src="/media/main.webm"></video>
            <img src="/img/shot" srcset="/img/shot-2.png 2x">
            <a href="/other/page">next</a>
            </body></html>
        "#;
        let found = collect_candidates(html, &base);
        let urls: Vec<&str> = found.iter().map(|row| row.url.as_str()).collect();
        assert!(urls.contains(&"https://example.com/media/live.mp4"));
        assert!(urls.contains(&"https://example.com/media/main.webm"));
        assert!(urls.contains(&"https://example.com/img/shot"));
        assert!(urls.contains(&"https://cdn.example.com/thumb.jpg"));
        let live = found
            .iter()
            .find(|row| row.url.ends_with("live.mp4"))
            .unwrap();
        assert!(live.hints.og_video && live.hints.explicit_video);
        // A meta tag with a non-ASCII first character must not panic.
        let odd = r#"<meta property="og:video" content=“bad”><meta content="ok">"#;
        let _ = collect_candidates(odd, &base);
    }

    #[test]
    fn scrape_finds_the_main_video_and_text_images() {
        let picture = image_bytes();
        let main_video = vec![0u8; 2048]; // small fake MP4 with the right header
        let mut mp4 = b"\x00\x00\x00\x18ftypmp42".to_vec();
        mp4.extend_from_slice(&main_video);
        let page = br#"<html><head><title>Sky Test</title>
            <meta property="og:image" content="/thumb.png">
            <meta property="og:video" content="/media/live-wallpaper.mp4">
            </head><body>
            <video src="/media/live-wallpaper.mp4" poster="/poster.png"></video>
            <img src="/letters.png">
            </body></html>"#;
        let routes = vec![
            ("/page", 200, "text/html", page.to_vec()),
            ("/media/live-wallpaper.mp4", 200, "video/mp4", mp4.clone()),
            ("/thumb.png", 200, "image/png", picture.clone()),
            ("/poster.png", 200, "image/png", picture.clone()),
            ("/letters.png", 200, "image/png", picture.clone()),
        ];
        let server = TestServer::start(routes);
        let out = std::env::temp_dir().join(format!("fontkit-scrape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let report =
            scrape_inner(&format!("{}/page", server.url), &out, None, 12, true).expect("scrape");
        assert_eq!(report.title, "Sky Test");
        let main = report.main_video.as_ref().expect("main video");
        assert!(main.url.ends_with("live-wallpaper.mp4"));
        assert!(main.reason.contains("og:video"));
        assert_eq!(report.subsets.len(), 3);
        assert_eq!(report.text_images.len(), 3);
        assert!(report.assets.iter().any(|asset| asset.role == "preview"));
        assert!(out.join(&main.file).exists());
        assert!(out.join("scrape.json").exists());
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn a_busy_page_is_tried_three_times() {
        let routes = vec![("/busy", 429, "text/plain", Vec::new())];
        let server = TestServer::start(routes);
        let result = page_html_inner(&format!("{}/busy", server.url), None, true);
        assert!(result.is_err());
        assert_eq!(server.paths.lock().unwrap().len(), 3);
    }

    #[test]
    fn a_saved_page_needs_no_network() {
        let saved = std::env::temp_dir().join(format!("fontkit-saved-{}.html", std::process::id()));
        std::fs::write(&saved, "<html>saved</html>").expect("write");
        let html = page_html("https://example.com/page", Some(&saved)).expect("read");
        assert_eq!(html, "<html>saved</html>");
        let _ = std::fs::remove_file(&saved);
    }
}
