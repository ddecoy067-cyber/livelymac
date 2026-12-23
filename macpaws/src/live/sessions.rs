//! Wallpaper sessions: video, web page, image and preset.
//!
//! Each session makes one surface per screen, and applies pause, mute and fit
//! to every surface it made.  A session that cannot be built returns None.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::ptr::{null_mut, NonNull};

use base64::Engine;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AllocAnyThread, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSImage,
    NSImageCompressionFactor, NSView,
};
use objc2_av_foundation::{
    AVAsset, AVAssetImageGenerator, AVLayerVideoGravity, AVLayerVideoGravityResize,
    AVLayerVideoGravityResizeAspect, AVLayerVideoGravityResizeAspectFill, AVPlayer, AVPlayerItem,
    AVPlayerItemDidPlayToEndTimeNotification, AVPlayerLayer,
};
use objc2_core_graphics::CGImage;
use objc2_core_media::CMTime;
use objc2_foundation::{
    MainThreadMarker, NSDictionary, NSNotification, NSNumber, NSOperationQueue, NSPoint, NSRect,
    NSSize, NSURLRequest,
};
use objc2_quartz_core::{
    kCAGravityResize, kCAGravityResizeAspect, kCAGravityResizeAspectFill, CALayer, CATransaction,
};
use objc2_web_kit::{
    WKAudiovisualMediaTypes, WKUserScript, WKUserScriptInjectionTime, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::library;
use super::mac::{as_any, ns, url_from_path};
use super::models::public_host;
use super::presets::PresetScene;
use super::store::Options;

// Only media that this app paused is played again.
const PAUSE_JS: &str = "document.querySelectorAll('video, audio').forEach(function (e) { if (!e.paused) { e.dataset.livelyPaused = '1'; e.pause(); } });";
const RESUME_JS: &str = "document.querySelectorAll('video, audio').forEach(function (e) { if (e.dataset.livelyPaused) { delete e.dataset.livelyPaused; e.play().catch(function () {}); } });";
const PAUSE_ON_LOAD_JS: &str = "document.addEventListener('DOMContentLoaded', function () { document.querySelectorAll('video, audio').forEach(function (e) { e.dataset.livelyPaused = '1'; e.pause(); }); });";
const MUTE_ON_LOAD_JS: &str = "document.addEventListener('DOMContentLoaded', function () { document.querySelectorAll('video, audio').forEach(function (e) { e.muted = true; }); });";
const PAUSE_WATCH_JS: &str = "window.__livelyMacPaused = true; if (!window.__livelyMacPauseWatch) { window.__livelyMacPauseWatch = true; document.addEventListener('play', function (event) { if (window.__livelyMacPaused && event.target && event.target.pause) { event.target.dataset.livelyPaused = '1'; event.target.pause(); } }, true); }";
const PAUSE_WATCH_OFF_JS: &str = "window.__livelyMacPaused = false;";
const MUTE_WATCH_JS: &str = "window.__livelyMacMuted = true; if (!window.__livelyMacMuteWatch) { window.__livelyMacMuteWatch = true; document.addEventListener('play', function (event) { if (window.__livelyMacMuted && event.target) { event.target.muted = true; } }, true); }";
const MUTE_WATCH_OFF_JS: &str = "window.__livelyMacMuted = false;";

pub trait WallpaperSession {
    fn make_surface(&self, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSView>;
    fn resize_surface(&self, view: &NSView, frame: NSRect);
    fn set_paused(&self, paused: bool);
    fn set_muted(&self, muted: bool);
    fn set_fit(&self, fit: &str);
    fn forget_surface(&self, view: &NSView);
    fn invalidate(&self);
}

fn rect(width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height))
}

fn same_view(a: &NSView, b: &NSView) -> bool {
    std::ptr::eq(a, b)
}

fn layer_view(frame: NSRect, mtm: MainThreadMarker) -> (Retained<NSView>, Retained<CALayer>) {
    let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
    view.setWantsLayer(true);
    let root = CALayer::layer();
    root.setBackgroundColor(Some(&NSColor::blackColor().CGColor()));
    root.setMasksToBounds(true);
    view.setLayer(Some(&root));
    (view, root)
}

fn gravity(fit: &str) -> &'static AVLayerVideoGravity {
    match fit {
        "fit" => unsafe { AVLayerVideoGravityResizeAspect }.unwrap(),
        "stretch" => unsafe { AVLayerVideoGravityResize }.unwrap(),
        _ => unsafe { AVLayerVideoGravityResizeAspectFill }.unwrap(),
    }
}

fn contents_gravity(fit: &str) -> &'static objc2_quartz_core::CALayerContentsGravity {
    match fit {
        "fit" => unsafe { kCAGravityResizeAspect },
        "stretch" => unsafe { kCAGravityResize },
        _ => unsafe { kCAGravityResizeAspectFill },
    }
}

/// Encode a frame as a small JPEG data address.
pub fn encode_jpeg(cg: &CGImage, quality: f64) -> Option<String> {
    let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), cg);
    let factor = NSNumber::numberWithDouble(quality);
    let properties =
        unsafe { NSDictionary::from_slices(&[NSImageCompressionFactor], &[as_any(&*factor)]) };
    let data = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::JPEG, &properties)
    }?;
    let bytes = data.to_vec();
    Some(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// A small copy of a picture, as a CGImage.  ImageIO reads only the pixels it needs.
pub fn small_image(path: &str) -> Option<Retained<CGImage>> {
    use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFType, CFURL};
    use objc2_image_io::{
        kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceThumbnailMaxPixelSize,
        CGImageSource,
    };

    if let Some(cf_url) = CFURL::from_file_path(path) {
        unsafe fn as_cf_type<T: ?Sized>(value: &T) -> &CFType {
            &*(value as *const T as *const CFType)
        }
        let flag = CFBoolean::new(true);
        let size = CFNumber::new_i32(480);
        let options = CFDictionary::from_slices(
            &[
                unsafe { kCGImageSourceCreateThumbnailFromImageAlways },
                unsafe { kCGImageSourceThumbnailMaxPixelSize },
            ],
            &[unsafe { as_cf_type(flag) }, unsafe { as_cf_type(&*size) }],
        );
        let options: &CFDictionary = AsRef::<CFDictionary>::as_ref(&*options);
        if let Some(source) = unsafe { CGImageSource::with_url(&cf_url, Some(options)) } {
            if let Some(image) = unsafe { source.thumbnail_at_index(0, Some(options)) } {
                // CFRetained<CGImage> and Retained<CGImage> are both one reference.
                let raw = CFRetained::into_raw(image);
                return unsafe { Retained::from_raw(raw.as_ptr()) };
            }
        }
    }
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &ns(path))?;
    unsafe { image.CGImageForProposedRect_context_hints(null_mut(), None, None) }
}

/// A video frame, two seconds in when the clip is long enough.
#[allow(deprecated)]
pub fn video_thumbnail(path: &str) -> Option<String> {
    let url = url_from_path(path);
    let asset = unsafe { AVAsset::assetWithURL(&url) };
    let generator = unsafe { AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset) };
    unsafe {
        generator.setAppliesPreferredTrackTransform(true);
        generator.setMaximumSize(NSSize::new(480.0, 270.0));
    }
    for seconds in [2_i64, 0_i64] {
        let result = unsafe {
            generator.copyCGImageAtTime_actualTime_error(CMTime::new(seconds, 1), null_mut())
        };
        if let Ok(cg) = result {
            return encode_jpeg(&cg, 0.72);
        }
    }
    None
}

// ---------------------------------------------------------------- video
struct VideoEntry {
    view: Retained<NSView>,
    layer: Retained<AVPlayerLayer>,
    scene: PresetScene,
}

struct VideoSession {
    player: Retained<AVPlayer>,
    observer: RefCell<Option<Retained<ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>>>,
    entries: RefCell<Vec<VideoEntry>>,
    muted: Cell<bool>,
    fit: RefCell<String>,
}

impl VideoSession {
    fn new(url: &str, fit: &str, muted: bool, mtm: MainThreadMarker) -> Self {
        let item = unsafe { AVPlayerItem::playerItemWithURL(&url_from_path(url), mtm) };
        let player = unsafe { AVPlayer::playerWithPlayerItem(Some(&*item), mtm) };
        unsafe {
            player.setMuted(muted);
            player.setPreventsDisplaySleepDuringVideoPlayback(false);
        }

        let loop_player = player.clone();
        let block = RcBlock::new(move |_note: NonNull<NSNotification>| unsafe {
            loop_player.seekToTime(CMTime::new(0, 1));
            loop_player.play();
        });
        let observer = unsafe {
            objc2_foundation::NSNotificationCenter::defaultCenter()
                .addObserverForName_object_queue_usingBlock(
                    Some(AVPlayerItemDidPlayToEndTimeNotification),
                    Some(as_any(&*item)),
                    Some(&NSOperationQueue::mainQueue()),
                    &block,
                )
        };
        unsafe { player.play() };
        Self {
            player,
            observer: RefCell::new(Some(observer)),
            entries: RefCell::new(Vec::new()),
            muted: Cell::new(muted),
            fit: RefCell::new(fit.to_string()),
        }
    }
}

impl WallpaperSession for VideoSession {
    fn make_surface(&self, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSView> {
        let (view, root) = layer_view(frame, mtm);
        let scene = PresetScene::new("aurora");
        scene.resize(frame);
        root.addSublayer(&scene.root);
        let layer = unsafe { AVPlayerLayer::playerLayerWithPlayer(Some(&self.player)) };
        let fit = self.fit.borrow().clone();
        unsafe { layer.setVideoGravity(gravity(&fit)) };
        layer.setFrame(frame);
        root.addSublayer(&layer);
        view.setFrame(frame);
        self.entries.borrow_mut().push(VideoEntry {
            view: view.clone(),
            layer,
            scene,
        });
        view
    }

    fn resize_surface(&self, view: &NSView, frame: NSRect) {
        for entry in self.entries.borrow().iter() {
            if same_view(&*entry.view, view) {
                CATransaction::begin();
                CATransaction::setDisableActions(true);
                entry.layer.setFrame(frame);
                CATransaction::commit();
                entry.scene.resize(frame);
            }
        }
    }

    fn set_paused(&self, paused: bool) {
        unsafe {
            if paused {
                self.player.pause();
            } else {
                self.player.play();
            }
        }
        for entry in self.entries.borrow().iter() {
            entry.scene.set_paused(paused);
        }
    }

    fn set_muted(&self, muted: bool) {
        self.muted.set(muted);
        unsafe { self.player.setMuted(muted) };
    }

    fn set_fit(&self, fit: &str) {
        *self.fit.borrow_mut() = fit.to_string();
        for entry in self.entries.borrow().iter() {
            unsafe { entry.layer.setVideoGravity(gravity(fit)) };
        }
    }

    fn forget_surface(&self, view: &NSView) {
        let mut entries = self.entries.borrow_mut();
        if let Some(index) = entries
            .iter()
            .position(|entry| same_view(&*entry.view, view))
        {
            let entry = entries.remove(index);
            unsafe { entry.layer.setPlayer(None) };
            entry.scene.stop();
        }
    }

    fn invalidate(&self) {
        unsafe {
            self.player.pause();
            if let Some(observer) = self.observer.borrow_mut().take() {
                objc2_foundation::NSNotificationCenter::defaultCenter()
                    .removeObserver(as_any(&*observer));
            }
            for entry in self.entries.borrow().iter() {
                entry.layer.setPlayer(None);
                entry.scene.stop();
            }
            self.player.replaceCurrentItemWithPlayerItem(None);
        }
        self.entries.borrow_mut().clear();
    }
}

// ---------------------------------------------------------------- image
struct ImageEntry {
    view: Retained<NSView>,
    layer: Retained<CALayer>,
}

struct ImageSession {
    image: Retained<NSImage>,
    entries: RefCell<Vec<ImageEntry>>,
    fit: RefCell<String>,
}

impl ImageSession {
    fn new(url: &str, fit: &str) -> Option<Self> {
        let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &ns(url))?;
        Some(Self {
            image,
            entries: RefCell::new(Vec::new()),
            fit: RefCell::new(fit.to_string()),
        })
    }
}

impl WallpaperSession for ImageSession {
    fn make_surface(&self, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSView> {
        let (view, root) = layer_view(frame, mtm);
        let layer = CALayer::layer();
        layer.setContentsGravity(contents_gravity(&self.fit.borrow()));
        layer.setMasksToBounds(true);
        unsafe {
            let cg = self
                .image
                .CGImageForProposedRect_context_hints(null_mut(), None, None);
            layer.setContents(cg.as_deref().map(|image| as_any(image)));
        }
        layer.setFrame(frame);
        root.addSublayer(&layer);
        self.entries.borrow_mut().push(ImageEntry {
            view: view.clone(),
            layer,
        });
        view
    }

    fn resize_surface(&self, view: &NSView, frame: NSRect) {
        for entry in self.entries.borrow().iter() {
            if same_view(&*entry.view, view) {
                CATransaction::begin();
                CATransaction::setDisableActions(true);
                entry.layer.setFrame(frame);
                CATransaction::commit();
            }
        }
    }

    fn set_paused(&self, _paused: bool) {}

    fn set_muted(&self, _muted: bool) {}

    fn set_fit(&self, fit: &str) {
        *self.fit.borrow_mut() = fit.to_string();
        for entry in self.entries.borrow().iter() {
            entry.layer.setContentsGravity(contents_gravity(fit));
        }
    }

    fn forget_surface(&self, view: &NSView) {
        let mut entries = self.entries.borrow_mut();
        if let Some(index) = entries
            .iter()
            .position(|entry| same_view(&*entry.view, view))
        {
            entries.remove(index);
        }
    }

    fn invalidate(&self) {
        self.entries.borrow_mut().clear();
    }
}

// ---------------------------------------------------------------- gif
fn quote_name(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

struct GifSession {
    source: String,
    fit: RefCell<String>,
    paused: Cell<bool>,
    views: RefCell<Vec<Retained<WKWebView>>>,
    still: RefCell<Option<String>>,
}

impl GifSession {
    fn new(source: &str, fit: &str) -> Self {
        Self {
            source: source.to_string(),
            fit: RefCell::new(fit.to_string()),
            paused: Cell::new(false),
            views: RefCell::new(Vec::new()),
            still: RefCell::new(None),
        }
    }

    fn still(&self) -> Option<String> {
        let mut still = self.still.borrow_mut();
        if still.is_none() {
            let result = NSImage::initWithContentsOfFile(NSImage::alloc(), &ns(&self.source))
                .and_then(|image| {
                    let cg = unsafe {
                        image.CGImageForProposedRect_context_hints(null_mut(), None, None)
                    }?;
                    encode_jpeg(&cg, 0.85)
                });
            *still = Some(result.unwrap_or_default());
        }
        still.as_ref().filter(|value| !value.is_empty()).cloned()
    }

    fn page(&self) -> String {
        let fit = self.fit.borrow();
        let object_fit = match fit.as_str() {
            "fit" => "contain",
            "stretch" => "fill",
            _ => "cover",
        };
        let name = Path::new(&self.source)
            .file_name()
            .map(|value| quote_name(&value.to_string_lossy()))
            .unwrap_or_default();
        let source = if self.paused.get() {
            self.still().unwrap_or(name)
        } else {
            name
        };
        format!(
            "<html><body style=\"margin:0;background:#000;overflow:hidden\"><img src=\"{source}\" style=\"width:100vw;height:100vh;object-fit:{object_fit}\"></body></html>"
        )
    }

    fn load(&self, view: &WKWebView) {
        let base = url_from_path(&self.source)
            .URLByDeletingLastPathComponent()
            .unwrap_or_else(|| url_from_path("/"));
        unsafe { view.loadHTMLString_baseURL(&ns(&self.page()), Some(&base)) };
    }
}

impl WallpaperSession for GifSession {
    fn make_surface(&self, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSView> {
        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        unsafe {
            configuration
                .defaultWebpagePreferences()
                .setAllowsContentJavaScript(false);
            let view = WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                frame,
                &configuration,
            );
            view.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            self.views.borrow_mut().push(view.clone());
            self.load(&view);
            return Retained::into_super(view);
        }
        #[allow(unreachable_code)]
        {
            unreachable!()
        }
    }

    fn resize_surface(&self, _view: &NSView, _frame: NSRect) {}

    fn set_fit(&self, fit: &str) {
        if *self.fit.borrow() == fit {
            return;
        }
        self.fit.replace(fit.to_string());
        for view in self.views.borrow().iter() {
            self.load(view);
        }
    }

    fn forget_surface(&self, view: &NSView) {
        let mut views = self.views.borrow_mut();
        if let Some(index) = views
            .iter()
            .position(|row| std::ptr::eq(&**row as *const WKWebView as *const NSView, view))
        {
            let row = views.remove(index);
            unsafe { row.stopLoading() };
            row.removeFromSuperview();
        }
    }

    fn set_paused(&self, paused: bool) {
        if paused == self.paused.get() {
            return;
        }
        self.paused.set(paused);
        // Free the cached still frame while the GIF plays again.
        if !paused {
            *self.still.borrow_mut() = None;
        }
        for view in self.views.borrow().iter() {
            self.load(view);
        }
    }

    fn set_muted(&self, _muted: bool) {}

    fn invalidate(&self) {
        for view in self.views.borrow().iter() {
            unsafe { view.stopLoading() };
            view.removeFromSuperview();
        }
        self.views.borrow_mut().clear();
    }
}

// ---------------------------------------------------------------- web
struct WebSession {
    source: String,
    muted: Cell<bool>,
    paused: Cell<bool>,
    views: RefCell<Vec<Retained<WKWebView>>>,
}

impl WebSession {
    fn new(source: &str, muted: bool) -> Self {
        Self {
            source: source.to_string(),
            muted: Cell::new(muted),
            paused: Cell::new(false),
            views: RefCell::new(Vec::new()),
        }
    }

    fn load(&self, view: &WKWebView) {
        let lower = self.source.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            if let Some(url) = super::mac::url_from_string(&self.source) {
                let request = NSURLRequest::requestWithURL(&url);
                unsafe { view.loadRequest(&request) };
            }
        } else {
            let url = url_from_path(&self.source);
            // A page in a pack subfolder needs the files at the pack root.
            let root = url_from_path(&library::read_root(&self.source));
            unsafe { view.loadFileURL_allowingReadAccessToURL(&url, &root) };
        }
    }
}

impl WallpaperSession for WebSession {
    fn make_surface(&self, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSView> {
        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        // No saved cookies or site data: one wallpaper cannot read what another
        // wallpaper stored, and nothing survives the quit.
        let store = unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) };
        unsafe {
            configuration.setWebsiteDataStore(&store);
            configuration
                .setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None);
            configuration
                .defaultWebpagePreferences()
                .setAllowsContentJavaScript(true);
        }
        let mut scripts: Vec<&str> = Vec::new();
        if self.muted.get() {
            scripts.push(MUTE_ON_LOAD_JS);
            scripts.push(MUTE_WATCH_JS);
        }
        if self.paused.get() {
            scripts.push(PAUSE_ON_LOAD_JS);
            scripts.push(PAUSE_WATCH_JS);
        }
        let controller = unsafe { configuration.userContentController() };
        for script in scripts {
            let user_script = unsafe {
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(mtm),
                    &ns(script),
                    WKUserScriptInjectionTime::AtDocumentEnd,
                    false,
                )
            };
            unsafe { controller.addUserScript(&user_script) };
        }
        let view = unsafe {
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &configuration)
        };
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        unsafe {
            view.setAllowsBackForwardNavigationGestures(false);
            self.load(&view);
            self.views.borrow_mut().push(view.clone());
            if self.paused.get() {
                view.evaluateJavaScript_completionHandler(&ns(PAUSE_JS), None);
            }
        }
        Retained::into_super(view)
    }

    fn resize_surface(&self, _view: &NSView, _frame: NSRect) {}

    fn set_paused(&self, paused: bool) {
        self.paused.set(paused);
        let script = if paused { PAUSE_JS } else { RESUME_JS };
        let watch = if paused {
            PAUSE_WATCH_JS
        } else {
            PAUSE_WATCH_OFF_JS
        };
        for view in self.views.borrow().iter() {
            unsafe {
                view.evaluateJavaScript_completionHandler(&ns(script), None);
                view.evaluateJavaScript_completionHandler(&ns(watch), None);
            }
        }
    }

    fn set_muted(&self, muted: bool) {
        self.muted.set(muted);
        let script = format!(
            "document.querySelectorAll('video, audio').forEach(function (e) {{ e.muted = {}; }});",
            if muted { "true" } else { "false" }
        );
        let watch = if muted {
            MUTE_WATCH_JS
        } else {
            MUTE_WATCH_OFF_JS
        };
        for view in self.views.borrow().iter() {
            unsafe {
                view.evaluateJavaScript_completionHandler(&ns(&script), None);
                view.evaluateJavaScript_completionHandler(&ns(watch), None);
            }
        }
    }

    fn set_fit(&self, _fit: &str) {}

    fn forget_surface(&self, view: &NSView) {
        let mut views = self.views.borrow_mut();
        if let Some(index) = views
            .iter()
            .position(|row| std::ptr::eq(&**row as *const WKWebView as *const NSView, view))
        {
            let row = views.remove(index);
            unsafe {
                row.stopLoading();
                row.loadHTMLString_baseURL(&ns(""), None);
            }
            row.removeFromSuperview();
        }
    }

    fn invalidate(&self) {
        for view in self.views.borrow().iter() {
            unsafe {
                view.stopLoading();
                view.loadHTMLString_baseURL(&ns(""), None);
            }
            view.removeFromSuperview();
        }
        self.views.borrow_mut().clear();
    }
}

// ---------------------------------------------------------------- preset
struct PresetEntry {
    view: Retained<NSView>,
    scene: PresetScene,
}

struct PresetSession {
    preset_id: String,
    entries: RefCell<Vec<PresetEntry>>,
    paused: Cell<bool>,
}

impl PresetSession {
    fn new(preset_id: &str) -> Self {
        Self {
            preset_id: preset_id.to_string(),
            entries: RefCell::new(Vec::new()),
            paused: Cell::new(false),
        }
    }
}

impl WallpaperSession for PresetSession {
    fn make_surface(&self, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSView> {
        let (view, root) = layer_view(frame, mtm);
        let scene = PresetScene::new(&self.preset_id);
        root.addSublayer(&scene.root);
        scene
            .root
            .setFrame(rect(frame.size.width, frame.size.height));
        scene.resize(frame);
        scene.set_paused(self.paused.get());
        self.entries.borrow_mut().push(PresetEntry {
            view: view.clone(),
            scene,
        });
        view
    }

    fn resize_surface(&self, view: &NSView, frame: NSRect) {
        for entry in self.entries.borrow().iter() {
            if same_view(&*entry.view, view) {
                CATransaction::begin();
                CATransaction::setDisableActions(true);
                entry
                    .scene
                    .root
                    .setFrame(rect(frame.size.width, frame.size.height));
                CATransaction::commit();
                entry.scene.resize(frame);
            }
        }
    }

    fn set_paused(&self, paused: bool) {
        self.paused.set(paused);
        for entry in self.entries.borrow().iter() {
            entry.scene.set_paused(paused);
        }
    }

    fn set_muted(&self, _muted: bool) {}

    fn set_fit(&self, _fit: &str) {}

    fn forget_surface(&self, view: &NSView) {
        let mut entries = self.entries.borrow_mut();
        if let Some(index) = entries
            .iter()
            .position(|entry| same_view(&*entry.view, view))
        {
            let entry = entries.remove(index);
            entry.scene.stop();
        }
    }

    fn invalidate(&self) {
        for entry in self.entries.borrow().iter() {
            entry.scene.stop();
        }
        self.entries.borrow_mut().clear();
    }
}

/// Build the session for an item, or None when it cannot be shown.
pub fn make_session(
    item: &super::models::WallpaperItem,
    options: &Options,
    mtm: MainThreadMarker,
) -> Option<Box<dyn WallpaperSession>> {
    if item.kind == "preset" {
        return Some(Box::new(PresetSession::new(&item.source)));
    }
    let source = &item.source;
    if source.is_empty() {
        return None;
    }
    if item.is_remote() {
        // A saved address can be old, from before the local-address rule.
        let parsed = url::Url::parse(source).ok()?;
        let host = match parsed.host() {
            Some(url::Host::Domain(name)) => name.to_string(),
            Some(url::Host::Ipv4(address)) => address.to_string(),
            Some(url::Host::Ipv6(address)) => address.to_string(),
            None => return None,
        };
        if !public_host(&host) {
            return None;
        }
        // A plain http page can be changed on the way to this Mac.
        if !source.to_ascii_lowercase().starts_with("https://") {
            return None;
        }
        return Some(Box::new(WebSession::new(source, options.muted)));
    }
    if !Path::new(source).exists() {
        return None;
    }
    if item.kind == "video" {
        return Some(Box::new(VideoSession::new(
            source,
            &options.fit,
            options.muted,
            mtm,
        )));
    }
    if item.kind == "image" {
        // A web view plays an animated GIF or WebP; NSImage shows one frame.
        let lower = source.to_ascii_lowercase();
        if lower.ends_with(".gif") || lower.ends_with(".webp") {
            return Some(Box::new(GifSession::new(source, &options.fit)));
        }
        return ImageSession::new(source, &options.fit)
            .map(|session| Box::new(session) as Box<dyn WallpaperSession>);
    }
    Some(Box::new(WebSession::new(source, options.muted)))
}
