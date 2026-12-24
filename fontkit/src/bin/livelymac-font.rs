//! The `livelymac-font` command line tool.
//!
//! It replaces the old Python tools in `Tools/`:
//!
//!   livelymac-font make --sample Letters.png --text ABC --images Wallpapers/
//!   livelymac-font scrape https://example.com/wallpaper
//!   livelymac-font identify Font.ttf
//!   livelymac-font fetch --all
//!   livelymac-font list
//!   livelymac-font widget latest

use std::path::PathBuf;

use fontkit::font::{self, Font};
use fontkit::pipeline::{self, MakeRequest};
use fontkit::scrape;
use fontkit::subsets::{self, GitHubStore, RemoteStore};

fn usage() -> &'static str {
    "livelymac-font — fonts from live wallpapers, all in Rust\n\n\
     make      trace a font from pictures and publish/download the subset\n\
       --sample <image> --text <letters> [--images <path>...] [--site <url>]\n\
       [--page <saved.html>] [--family <name>] [--out <dir>] [--max-side <px>]\n\
       [--site-limit <n>] [--install] [--refresh] [--key <20 hex>]\n\
     scrape    read a page, find the main video and the other subsets\n\
       <url> [--out <dir>] [--page <saved.html>] [--limit <n>]\n\
     identify  read a font file and match it against the reference DB\n\
       <font>... [--no-names] [--build-db] [--db <file>] [--cache <dir>]\n\
     fetch     download subsets from GitHub instead of rebuilding them\n\
       <key>... | --all [--repo owner/repo] [--branch name]\n\
     list      show the local subsets, and with --remote the ones on GitHub\n\
     widget    text for a bar widget: `widget latest` or `widget <key>`\n\
     version   print the tool version\n"
}

fn next_value(args: &[String], at: &mut usize, flag: &str) -> Result<String, String> {
    if let Some(value) = args.get(*at + 1) {
        *at += 1;
        Ok(value.clone())
    } else {
        Err(format!("{flag} needs a value"))
    }
}

fn take_flag_value(args: &[String], at: &mut usize, flag: &str) -> Result<Option<String>, String> {
    let arg = &args[*at];
    if let Some(value) = arg.strip_prefix(&format!("{flag}=")) {
        return Ok(Some(value.to_string()));
    }
    if arg == flag {
        return Ok(Some(next_value(args, at, flag)?));
    }
    Ok(None)
}

fn default_out() -> PathBuf {
    PathBuf::from("fontkit-out")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print!("{}", usage());
        return;
    }
    let result = match args[0].as_str() {
        "make" => command_make(&args[1..]),
        "scrape" => command_scrape(&args[1..]),
        "identify" => command_identify(&args[1..]),
        "fetch" => command_fetch(&args[1..]),
        "list" => command_list(&args[1..]),
        "widget" => command_widget(&args[1..]),
        "version" | "--version" => {
            println!("{}", fontkit::TOOL_VERSION);
            Ok(())
        }
        other => Err(format!(
            "unknown command `{other}`; run livelymac-font --help"
        )),
    };
    if let Err(error) = result {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn command_make(args: &[String]) -> Result<(), String> {
    let mut sample: Option<PathBuf> = None;
    let mut text: Option<String> = None;
    let mut images: Vec<PathBuf> = Vec::new();
    let mut site: Option<String> = None;
    let mut page: Option<PathBuf> = None;
    let mut family = "LiveMac Letters".to_string();
    let mut out = default_out();
    let mut max_side = 1400usize;
    let mut site_limit = 12usize;
    let mut install = false;
    let mut refresh = false;
    let mut key: Option<String> = None;

    let mut at = 0usize;
    while at < args.len() {
        let arg = args[at].as_str();
        if let Some(value) = take_flag_value(args, &mut at, "--sample")? {
            sample = Some(PathBuf::from(value));
        } else if let Some(value) = take_flag_value(args, &mut at, "--text")? {
            text = Some(value);
        } else if let Some(value) = take_flag_value(args, &mut at, "--site")? {
            site = Some(value);
        } else if let Some(value) = take_flag_value(args, &mut at, "--page")? {
            page = Some(PathBuf::from(value));
        } else if let Some(value) = take_flag_value(args, &mut at, "--family")? {
            family = value;
        } else if let Some(value) = take_flag_value(args, &mut at, "--out")? {
            out = PathBuf::from(value);
        } else if let Some(value) = take_flag_value(args, &mut at, "--max-side")? {
            max_side = value.parse().map_err(|_| "--max-side needs a number")?;
        } else if let Some(value) = take_flag_value(args, &mut at, "--site-limit")? {
            site_limit = value.parse().map_err(|_| "--site-limit needs a number")?;
        } else if let Some(value) = take_flag_value(args, &mut at, "--key")? {
            key = Some(value);
        } else if arg == "--install" {
            install = true;
        } else if arg == "--refresh" {
            refresh = true;
        } else if arg == "--images" {
            at += 1;
            while at < args.len() && !args[at].starts_with("--") {
                images.push(PathBuf::from(&args[at]));
                at += 1;
            }
            at = at.saturating_sub(1);
        } else if let Some(value) = arg.strip_prefix("--images=") {
            images.push(PathBuf::from(value));
        } else {
            return Err(format!("unknown option `{arg}` for make"));
        }
        at += 1;
    }

    let sample = sample.ok_or("--sample and --text are needed, so the tool knows each letter")?;
    let text = text
        .filter(|value| !value.trim().is_empty())
        .ok_or("--text is needed with --sample")?;
    if images.is_empty() && site.is_none() {
        return Err("add --images or --site: the pictures to read letters from".into());
    }
    let mut request = MakeRequest::new(sample, text, out);
    request.images = images;
    request.site = site;
    request.page = page;
    request.family = family;
    request.max_side = max_side.max(64);
    request.site_limit = site_limit.max(1);
    request.install = install;
    request.refresh = refresh;
    request.key = key;

    let report = pipeline::run(&request)?;
    println!();
    if report.from_cache {
        println!("cache    hit (no letters were traced again)");
    } else {
        println!("built    a new font from the pictures");
    }
    println!("key      {}", report.key);
    println!("family   {}", report.family);
    println!("font     {}", report.font_path.display());
    println!("subset   {}", report.subset_dir.display());
    if let Some(font) = &report.manifest.font {
        println!("glyphs   {}  characters: {}", font.glyphs, font.characters);
        println!("sha256   {}", font.sha256);
    }
    if let Some(letters) = &report.manifest.extraction {
        println!("letters  {}", letters.letters);
    }
    if let Some(main) = &report.manifest.main_video {
        println!("video    {}  ({})", main.file, main.reason);
    }
    println!(
        "subsets  {} (text images: {})",
        report.manifest.subsets.len(),
        report.manifest.text_images.len()
    );
    println!("images   {}", report.manifest.previews.join(", "));
    if let Some(sha) = &report.published {
        println!("github   committed {sha}");
    }
    if let Some(error) = &report.publish_error {
        println!("github   not published: {error}");
    }
    if let Some(error) = &report.download_error {
        println!("download skipped: {error}");
    }
    if let Some(path) = &report.install_path {
        println!("installed {}", path.display());
    }
    if let Some(error) = &report.install_error {
        eprintln!("install failed: {error}");
    }
    Ok(())
}

fn command_scrape(args: &[String]) -> Result<(), String> {
    let mut url: Option<String> = None;
    let mut out = default_out().join("scrape");
    let mut page: Option<PathBuf> = None;
    let mut limit = 12usize;
    let mut at = 0usize;
    while at < args.len() {
        let arg = args[at].as_str();
        if let Some(value) = take_flag_value(args, &mut at, "--out")? {
            out = PathBuf::from(value);
        } else if let Some(value) = take_flag_value(args, &mut at, "--page")? {
            page = Some(PathBuf::from(value));
        } else if let Some(value) = take_flag_value(args, &mut at, "--limit")? {
            limit = value.parse().map_err(|_| "--limit needs a number")?;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option `{arg}` for scrape"));
        } else if url.is_none() {
            url = Some(arg.to_string());
        } else {
            return Err("scrape takes one page address".into());
        }
        at += 1;
    }
    let url = url.ok_or("scrape needs a page address")?;
    let report = scrape::scrape(&url, &out, page.as_deref(), limit.max(1))?;
    println!("page     {}", report.page);
    if !report.title.is_empty() {
        println!("title    {}", report.title);
    }
    if let Some(main) = &report.main_video {
        println!(
            "video    {}  (score {}, {})",
            main.file, main.score, main.reason
        );
    } else {
        println!("video    none found");
    }
    println!("subsets  {}", report.subsets.len());
    for asset in &report.subsets {
        let size = match (asset.width, asset.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            _ => "-".into(),
        };
        println!(
            "  {:<28} {:<8} {:<8} {:>9} bytes  {}",
            asset.file, asset.role, asset.kind, asset.bytes, size
        );
    }
    println!("images with text: {}", report.text_images.len());
    for name in &report.text_images {
        println!("  {name}");
    }
    println!("report   {}", out.join("scrape.json").display());
    Ok(())
}

fn command_identify(args: &[String]) -> Result<(), String> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut no_names = false;
    let mut build_db = false;
    let mut db_path = default_out().join("font-db.json");
    let mut cache = default_out().join(".cache").join("fonts");
    let mut report_path = default_out().join("font-report.json");
    let mut at = 0usize;
    while at < args.len() {
        let arg = args[at].as_str();
        if let Some(value) = take_flag_value(args, &mut at, "--db")? {
            db_path = PathBuf::from(value);
        } else if let Some(value) = take_flag_value(args, &mut at, "--cache")? {
            cache = PathBuf::from(value);
        } else if let Some(value) = take_flag_value(args, &mut at, "--report")? {
            report_path = PathBuf::from(value);
        } else if arg == "--build-db" {
            build_db = true;
        } else if arg == "--no-names" {
            no_names = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option `{arg}` for identify"));
        } else {
            files.push(PathBuf::from(arg));
        }
        at += 1;
    }

    let mut db: Vec<font::DbEntry> = Vec::new();
    if build_db {
        db = font::build_db(font::REFERENCE, &cache);
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let text = serde_json::to_string_pretty(&db)
            .map_err(|error| format!("cannot save the DB: {error}"))?;
        std::fs::write(&db_path, format!("{text}\n"))
            .map_err(|error| format!("cannot write {}: {error}", db_path.display()))?;
        println!("wrote {} with {} faces", db_path.display(), db.len());
        if files.is_empty() {
            return Ok(());
        }
    } else if db_path.is_file() {
        let text = std::fs::read_to_string(&db_path)
            .map_err(|error| format!("cannot read {}: {error}", db_path.display()))?;
        if let Ok(rows) = serde_json::from_str::<Vec<font::DbEntry>>(&text) {
            db = rows;
        }
    }
    if files.is_empty() {
        return Err("give at least one font file".into());
    }

    let mut report = Vec::new();
    for path in &files {
        let mut font = Font::open(path).map_err(|error| error.to_string())?;
        if no_names {
            font.family = "?".into();
            font.style = "?".into();
            font.full_name = "?".into();
        }
        let matches = if db.is_empty() {
            Vec::new()
        } else {
            font::identify(&font, &db, 5)
        };
        let features = font.features();
        println!("\n{}  ({})", path.display(), font.container);
        println!("  family   {}  {}", font.family, font.style);
        println!(
            "  upem {}  glyphs {}  weight {}  width {}",
            font.units_per_em, font.num_glyphs, font.weight_class, font.width_class
        );
        println!(
            "  cap {:.3}  x {:.3}  asc {:.3}  desc {:.3}  gap {:.3}",
            features.get("capHeight").copied().unwrap_or(0.0),
            features.get("xHeight").copied().unwrap_or(0.0),
            features.get("ascender").copied().unwrap_or(0.0),
            features.get("descender").copied().unwrap_or(0.0),
            features.get("lineGap").copied().unwrap_or(0.0)
        );
        for row in &matches {
            println!("  match    {:<22} {:.3}", row.family, row.distance);
        }
        report.push(serde_json::json!({
            "file": path.display().to_string(),
            "summary": font.summary(),
            "features": features,
            "matches": matches,
        }));
    }
    if let Some(parent) = report_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = serde_json::to_string_pretty(&report)
        .map_err(|error| format!("cannot save the report: {error}"))?;
    std::fs::write(&report_path, format!("{text}\n"))
        .map_err(|error| format!("cannot write {}: {error}", report_path.display()))?;
    println!("\nwrote {}", report_path.display());
    Ok(())
}

fn store_from_args(args: &[String]) -> Result<GitHubStore, String> {
    let mut repo =
        std::env::var("LIVEMAC_GH_REPO").unwrap_or_else(|_| subsets::DEFAULT_REPO.to_string());
    let mut branch = std::env::var("LIVEMAC_SUBSET_BRANCH")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| subsets::DEFAULT_BRANCH.to_string());
    let mut at = 0usize;
    while at < args.len() {
        if let Some(value) = take_flag_value(args, &mut at, "--repo")? {
            repo = value;
        } else if let Some(value) = take_flag_value(args, &mut at, "--branch")? {
            branch = value;
        }
        at += 1;
    }
    let env_store = GitHubStore::from_env();
    let (owner, name) = repo.split_once('/').ok_or("--repo needs owner/repo")?;
    if owner.is_empty() || name.is_empty() {
        return Err("--repo needs owner/repo".into());
    }
    let _ = env_store;
    let token = ["LIVEMAC_GH_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.trim().is_empty());
    Ok(GitHubStore::new(owner, name, &branch, token))
}

fn command_fetch(args: &[String]) -> Result<(), String> {
    let mut keys: Vec<String> = Vec::new();
    let mut all = false;
    let mut flag_args: Vec<String> = Vec::new();
    let mut at = 0usize;
    while at < args.len() {
        let arg = args[at].as_str();
        if arg == "--all" {
            all = true;
        } else if arg.starts_with("--repo") || arg.starts_with("--branch") {
            flag_args.push(args[at].clone());
            if arg == "--repo" || arg == "--branch" {
                if let Some(value) = args.get(at + 1) {
                    flag_args.push(value.clone());
                    at += 1;
                }
            }
        } else if arg.starts_with('-') {
            return Err(format!("unknown option `{arg}` for fetch"));
        } else {
            keys.push(arg.to_string());
        }
        at += 1;
    }
    let store = store_from_args(&flag_args)?;
    let root = subsets::cache_root();
    let mut failures = 0usize;
    if all {
        if !store.has_token() {
            println!("note: no GitHub token in the environment; public downloads only");
        }
        for (key, result) in subsets::fetch_all(&store, &root) {
            match result {
                Ok(path) => println!("{key}  {}", path.display()),
                Err(error) => {
                    failures += 1;
                    eprintln!("{key}  failed: {error}");
                }
            }
        }
    } else {
        if keys.is_empty() {
            return Err("fetch needs a key or --all".into());
        }
        for key in &keys {
            match subsets::download_subset(key, &store, &root) {
                Ok(path) => println!("{key}  {}", path.display()),
                Err(error) => {
                    failures += 1;
                    eprintln!("{key}  failed: {error}");
                }
            }
        }
    }
    if failures > 0 {
        return Err(format!("{failures} download(s) failed"));
    }
    Ok(())
}

fn command_list(args: &[String]) -> Result<(), String> {
    let mut remote = false;
    let mut flag_args: Vec<String> = Vec::new();
    let mut at = 0usize;
    while at < args.len() {
        let arg = args[at].as_str();
        if arg == "--remote" {
            remote = true;
        } else if arg.starts_with("--repo") || arg.starts_with("--branch") {
            flag_args.push(arg.to_string());
            if arg == "--repo" || arg == "--branch" {
                if let Some(value) = args.get(at + 1) {
                    flag_args.push(value.clone());
                    at += 1;
                }
            }
        } else if arg.starts_with('-') {
            return Err(format!("unknown option `{arg}` for list"));
        }
        at += 1;
    }
    let root = subsets::cache_root();
    let index = subsets::read_index(&root);
    println!("cache {}", root.display());
    if index.subsets.is_empty() {
        println!("no local subsets");
    }
    for row in &index.subsets {
        println!("  {:<20} {:<24} {}", row.key, row.family, row.title);
    }
    if remote {
        let store = store_from_args(&flag_args)?;
        let keys = store.list("subsets").map_err(|error| error)?;
        println!("remote {}", store.name());
        for key in keys {
            let local = subsets::cached_subset(&root, &key).is_some();
            println!("  {key}  {}", if local { "cached" } else { "not cached" });
        }
    }
    Ok(())
}

fn command_widget(args: &[String]) -> Result<(), String> {
    let source = args.first().map(String::as_str).unwrap_or("latest");
    println!("{}", subsets::widget_text(source));
    Ok(())
}
