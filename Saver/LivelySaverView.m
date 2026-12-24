// The lock screen shows the selected screen saver, so this view is the lock
// screen wallpaper.  It reads the same library file as the app.
//
// Objective-C, not Python: the system loads a .saver into its own process and
// calls the principal class.  A Python bundle cannot be loaded there.

#import <math.h>
#import <ScreenSaver/ScreenSaver.h>
#import <AVFoundation/AVFoundation.h>
#import <WebKit/WebKit.h>
#import <QuartzCore/QuartzCore.h>

#pragma mark - Library

static NSDictionary *LivelyLibrary(void) {
    NSArray<NSString *> *paths = @[
        [@"~/Library/Application Support/LiveMac/library.json" stringByExpandingTildeInPath],
        [@"~/Library/Application Support/LivelyMac/library.json" stringByExpandingTildeInPath],
        [[NSBundle bundleForClass:NSClassFromString(@"LivelySaverView")].resourcePath
            stringByAppendingPathComponent:@"library.json"] ?: @""
    ];
    for (NSString *path in paths) {
        NSData *data = [NSData dataWithContentsOfFile:path];
        // A huge or unreadable file must not stop the screen saver.
        if (!data || data.length > 8 * 1024 * 1024) continue;
        id row = [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL];
        if ([row isKindOfClass:[NSDictionary class]]) return row;
    }
    return @{};
}

static NSDictionary *LivelyActiveItem(NSDictionary *library) {
    NSArray *items = library[@"items"];
    if (![items isKindOfClass:[NSArray class]] || items.count == 0) return nil;
    NSString *wanted = library[@"activeID"];
    for (NSDictionary *row in items) {
        if ([row isKindOfClass:[NSDictionary class]] && [row[@"id"] isEqual:wanted]) return row;
    }
    return items.firstObject;
}

static CGColorRef LivelyColor(CGFloat r, CGFloat g, CGFloat b, CGFloat a) {
    return CGColorCreateGenericRGB(r, g, b, a);
}

// The same rule as public_host() in src/models.rs: a wallpaper must not load a
// local or private address, on the lock screen as well.
static BOOL LivelyPublicHost(NSString *host) {
    if (![host isKindOfClass:[NSString class]]) return NO;
    NSString *name = [[host lowercaseString] stringByTrimmingCharactersInSet:
                      [NSCharacterSet characterSetWithCharactersInString:@"."]];
    if (name.length == 0) return NO;
    if ([name isEqualToString:@"localhost"] || [name hasSuffix:@".localhost"]
        || [name hasSuffix:@".local"] || [name hasSuffix:@".internal"]
        || [name hasSuffix:@".home.arpa"]) {
        return NO;
    }
    NSCharacterSet *allowed = [NSCharacterSet characterSetWithCharactersInString:
        @"abcdefghijklmnopqrstuvwxyz0123456789.-_:"];
    if ([name rangeOfCharacterFromSet:[allowed invertedSet]].location != NSNotFound) return NO;
    BOOL ipv4 = YES;
    for (NSUInteger i = 0; i < name.length; i++) {
        unichar c = [name characterAtIndex:i];
        if (!((c >= '0' && c <= '9') || c == '.')) { ipv4 = NO; break; }
    }
    // An IPv4 address literal is not a name.
    if (ipv4) return NO;
    // An IPv6 literal is checked for the local and private forms only; other
    // colon hosts are treated as IPv6 and allowed, as in the app.
    if ([name containsString:@":"]) {
        if ([name isEqualToString:@"::"] || [name isEqualToString:@"::1"]) return NO;
        if ([name hasPrefix:@"fe80"] || [name hasPrefix:@"fc"] || [name hasPrefix:@"fd"]
            || [name hasPrefix:@"ff"] || [name hasPrefix:@"::ffff:127."]
            || [name hasPrefix:@"::ffff:10."] || [name hasPrefix:@"::ffff:192.168."]) {
            return NO;
        }
    }
    // Hex forms such as 0x7f000001 also reach this Mac.
    BOOL hexish = YES;
    BOOL hasX = NO;
    for (NSUInteger i = 0; i < name.length; i++) {
        unichar c = [name characterAtIndex:i];
        if (c == 'x' || c == 'X') { hasX = YES; }
        else if (!((c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')
               || (c >= '0' && c <= '9') || c == '.')) { hexish = NO; break; }
    }
    if (hasX && hexish) return NO;
    return YES;
}

// The folder a local web page may read, as in library::read_root().
static NSString *LivelyReadRoot(NSString *media) {
    NSString *folder = [media stringByDeletingLastPathComponent];
    if (folder.length == 0) return media;
    NSArray *manifests = @[@"project.json", @"LivelyInfo.json", @"livelyinfo.json"];
    NSFileManager *files = [NSFileManager defaultManager];
    for (int step = 0; step < 4; step++) {
        NSString *parent = [folder stringByDeletingLastPathComponent];
        if (parent.length == 0 || [parent isEqualToString:folder]) break;
        BOOL found = NO;
        for (NSString *name in manifests) {
            if ([files fileExistsAtPath:[parent stringByAppendingPathComponent:name]]) {
                found = YES;
                break;
            }
        }
        if (!found) break;
        folder = parent;
    }
    return folder;
}

static BOOL LivelyIsFile(NSString *path) {
    if (![path isKindOfClass:[NSString class]] || path.length == 0) return NO;
    BOOL isDir = NO;
    return [[NSFileManager defaultManager] fileExistsAtPath:path isDirectory:&isDir] && !isDir;
}

#pragma mark - Presets

static CAGradientLayer *LivelyGradient(NSArray *colors, NSArray *locations,
                                       CGPoint start, CGPoint end) {
    CAGradientLayer *layer = [CAGradientLayer layer];
    layer.colors = colors;
    layer.locations = locations;
    layer.startPoint = start;
    layer.endPoint = end;
    return layer;
}

static id LivelyDotImage(CGFloat diameter, NSColor *color) {
    NSInteger side = MAX(4, (NSInteger)lround(diameter));
    NSImage *image = [[NSImage alloc] initWithSize:NSMakeSize(side, side)];
    [image lockFocus];
    NSGradient *gradient = [[NSGradient alloc]
        initWithColors:@[color, [color colorWithAlphaComponent:0]]];
    [gradient drawInRect:NSMakeRect(0, 0, side, side) relativeCenterPosition:NSMakePoint(0.5, 0.5)];
    [image unlockFocus];
    CGImageRef cg = [image CGImageForProposedRect:NULL context:NULL hints:NULL];
    // The image is local, so hand the cell its own copy and let ARC free it.
    return (__bridge_transfer id)CGImageCreateCopy(cg);
}

static id LivelyStreakImage(void) {
    NSImage *image = [[NSImage alloc] initWithSize:NSMakeSize(3, 30)];
    [image lockFocus];
    NSGradient *gradient = [[NSGradient alloc] initWithColors:@[
        NSColor.clearColor, NSColor.whiteColor, NSColor.clearColor]];
    [gradient drawInRect:NSMakeRect(0, 0, 3, 30) angle:90];
    [image unlockFocus];
    CGImageRef cg = [image CGImageForProposedRect:NULL context:NULL hints:NULL];
    return (__bridge_transfer id)CGImageCreateCopy(cg);
}

static CAEmitterCell *LivelyCell(id contents, CGFloat birth, CGFloat lifetime,
                                 CGFloat velocity, CGFloat scale) {
    CAEmitterCell *cell = [CAEmitterCell emitterCell];
    cell.birthRate = birth;
    cell.lifetime = lifetime;
    cell.velocity = velocity;
    cell.velocityRange = velocity;
    cell.scale = scale;
    cell.scaleRange = scale * 0.6;
    cell.contents = contents;
    return cell;
}

static CALayer *LivelyPresetLayer(NSString *preset, CGSize size) {
    // An unknown or old preset shows the aurora scene, as in the app.
    NSArray *known = @[@"aurora", @"starfield", @"nebula", @"rain", @"snow", @"bokeh", @"lava"];
    if (![preset isKindOfClass:[NSString class]] || ![known containsObject:preset]) {
        preset = @"aurora";
    }

    CALayer *root = [CALayer layer];
    root.masksToBounds = YES;
    root.backgroundColor = NSColor.blackColor.CGColor;

    if ([preset isEqual:@"aurora"] || [preset isEqual:@"nebula"]) {
        BOOL aurora = [preset isEqual:@"aurora"];
        CAGradientLayer *base = aurora
            ? LivelyGradient(@[(__bridge_transfer id)LivelyColor(0.01, 0.05, 0.07, 1),
                               (__bridge_transfer id)LivelyColor(0.02, 0.16, 0.14, 1),
                               (__bridge_transfer id)LivelyColor(0.01, 0.03, 0.06, 1)],
                             @[@0, @0.55, @1], CGPointMake(0.5, 0), CGPointMake(0.5, 1))
            : LivelyGradient(@[(__bridge_transfer id)LivelyColor(0.02, 0.01, 0.05, 1),
                               (__bridge_transfer id)LivelyColor(0.10, 0.02, 0.18, 1),
                               (__bridge_transfer id)LivelyColor(0.01, 0.02, 0.08, 1)],
                             @[@0, @0.5, @1], CGPointMake(0.1, 0.2), CGPointMake(0.9, 1));
        base.frame = CGRectMake(0, 0, size.width, size.height);
        [root addSublayer:base];

        NSArray *specs = aurora
            ? @[@[(__bridge_transfer id)LivelyColor(0.16, 0.95, 0.66, 0.55), @0.26, @0.66, @0.62],
                @[(__bridge_transfer id)LivelyColor(0.28, 0.46, 1.00, 0.45), @0.74, @0.54, @0.72],
                @[(__bridge_transfer id)LivelyColor(0.62, 0.26, 1.00, 0.34), @0.52, @0.24, @0.56]]
            : @[@[(__bridge_transfer id)LivelyColor(0.48, 0.18, 0.95, 0.70), @0.38, @0.55, @1.05],
                @[(__bridge_transfer id)LivelyColor(0.15, 0.45, 1.00, 0.55), @0.68, @0.60, @0.95],
                @[(__bridge_transfer id)LivelyColor(0.95, 0.25, 0.70, 0.45), @0.55, @0.30, @0.80]];

        for (NSUInteger index = 0; index < specs.count; index++) {
            NSArray *spec = specs[index];
            CGColorRef color = (__bridge CGColorRef)spec[0];
            CGFloat x = [spec[1] doubleValue], y = [spec[2] doubleValue];
            CGFloat spread = [spec[3] doubleValue];

            CAGradientLayer *blob = LivelyGradient(
                @[(__bridge id)color,
                  (__bridge_transfer id)CGColorCreateCopyWithAlpha(color, 0.35),
                  (__bridge_transfer id)CGColorCreateCopyWithAlpha(color, 0.0)],
                @[@0, @0.45, @1], CGPointMake(0.5, 0.5), CGPointMake(1, 1));
            blob.type = kCAGradientLayerRadial;
            blob.compositingFilter = @"screenBlendMode";
            CGFloat side = MAX(size.width, size.height) * spread;
            blob.bounds = CGRectMake(0, 0, side, side);
            blob.position = CGPointMake(size.width * x, size.height * y);
            [root addSublayer:blob];

            if (aurora) {
                CABasicAnimation *drift = [CABasicAnimation animationWithKeyPath:@"position"];
                drift.duration = 30 + index * 6;
                drift.repeatCount = HUGE_VALF;
                drift.autoreverses = YES;
                // valueWithPoint: takes NSPoint, which is CGPoint on macOS.
                // valueWithCGPoint: is an iOS API and this SDK rejects it.
                drift.fromValue = [NSValue valueWithPoint:blob.position];
                drift.toValue = [NSValue valueWithPoint:CGPointMake(
                    blob.position.x + size.width * 0.10,
                    blob.position.y + size.height * 0.08)];
                [blob addAnimation:drift forKey:@"drift"];
            } else {
            }
        }
        if (![preset isEqual:@"aurora"]) {
            CABasicAnimation *spin = [CABasicAnimation animationWithKeyPath:@"transform.rotation.z"];
            spin.toValue = @(M_PI * 2);
            spin.duration = 240;
            spin.repeatCount = HUGE_VALF;
            [root addAnimation:spin forKey:@"spin"];
        }
        return root;
    }

    // Emitter scenes.
    NSArray *background;
    CGPoint start = CGPointMake(0.5, 1), end = CGPointMake(0.5, 0);
    NSMutableArray *cells = [NSMutableArray array];

    if ([preset isEqual:@"starfield"]) {
        background = @[(__bridge_transfer id)LivelyColor(0.008, 0.011, 0.03, 1),
                       (__bridge_transfer id)LivelyColor(0.02, 0.03, 0.08, 1),
                       (__bridge_transfer id)LivelyColor(0.008, 0.011, 0.03, 1)];
        start = CGPointMake(0.5, 0); end = CGPointMake(0.5, 1);
        for (NSArray *spec in @[@[@8, @1.4, @7, @0.06], @[@5, @2.2, @5, @0.035],
                                @[@12, @0.4, @9, @0.08]]) {
            CAEmitterCell *cell = LivelyCell(
                LivelyDotImage([spec[0] doubleValue], NSColor.whiteColor),
                [spec[1] doubleValue], 45, [spec[2] doubleValue],
                [spec[3] doubleValue]);
            cell.emissionRange = M_PI * 2;
            [cells addObject:cell];
        }
    } else if ([preset isEqual:@"rain"]) {
        background = @[(__bridge_transfer id)LivelyColor(0.02, 0.03, 0.04, 1),
                       (__bridge_transfer id)LivelyColor(0.06, 0.10, 0.13, 1),
                       (__bridge_transfer id)LivelyColor(0.02, 0.03, 0.05, 1)];
        CAEmitterCell *cell = LivelyCell(LivelyStreakImage(), 70, 2.5, 1000, 0.7);
        cell.emissionLongitude = -M_PI / 2;
        cell.emissionRange = 0.06;
        cell.alphaSpeed = -0.35;
        cell.yAcceleration = -350;
        CGColorRef rain = LivelyColor(0.55, 0.70, 0.85, 0.45);
        cell.color = rain;
        CGColorRelease(rain);
        [cells addObject:cell];
    } else if ([preset isEqual:@"snow"]) {
        background = @[(__bridge_transfer id)LivelyColor(0.03, 0.05, 0.08, 1),
                       (__bridge_transfer id)LivelyColor(0.10, 0.15, 0.20, 1),
                       (__bridge_transfer id)LivelyColor(0.04, 0.06, 0.10, 1)];
        for (NSArray *spec in @[@[@8, @5, @55, @0.05], @[@12, @2.4, @35, @0.08],
                                @[@5, @3, @75, @0.03]]) {
            CAEmitterCell *cell = LivelyCell(
                LivelyDotImage([spec[0] doubleValue], NSColor.whiteColor),
                [spec[1] doubleValue], 45, [spec[2] doubleValue],
                [spec[3] doubleValue]);
            cell.emissionLongitude = -M_PI / 2;
            cell.emissionRange = M_PI / 4;
            cell.alphaSpeed = -0.02;
            [cells addObject:cell];
        }
    } else if ([preset isEqual:@"bokeh"]) {
        background = @[(__bridge_transfer id)LivelyColor(0.05, 0.03, 0.02, 1),
                       (__bridge_transfer id)LivelyColor(0.18, 0.09, 0.04, 1),
                       (__bridge_transfer id)LivelyColor(0.03, 0.02, 0.02, 1)];
        start = CGPointMake(0.2, 0.1); end = CGPointMake(0.8, 1);
        for (NSArray *spec in @[@[@1.0, @0.76, @0.42, @0.35, @2.2, @1.2],
                                @[@1.0, @0.48, @0.36, @0.30, @1.5, @1.6],
                                @[@1.0, @0.92, @0.65, @0.25, @3.0, @0.7]]) {
            CAEmitterCell *cell = LivelyCell(LivelyDotImage(64, NSColor.whiteColor),
                                            [spec[5] doubleValue], 40, 14,
                                            [spec[4] doubleValue]);
            cell.emissionRange = M_PI * 2;
            cell.alphaSpeed = -0.015;
            CGColorRef warm = LivelyColor([spec[0] doubleValue], [spec[1] doubleValue],
                                          [spec[2] doubleValue], [spec[3] doubleValue]);
            cell.color = warm;
            CGColorRelease(warm);
            [cells addObject:cell];
        }
    } else {   // lava
        background = @[(__bridge_transfer id)LivelyColor(0.02, 0.01, 0.01, 1),
                       (__bridge_transfer id)LivelyColor(0.16, 0.03, 0.02, 1),
                       (__bridge_transfer id)LivelyColor(0.02, 0.01, 0.02, 1)];
        start = CGPointMake(0.5, 0); end = CGPointMake(0.5, 1);
        for (NSArray *spec in @[@[@1.0, @0.38, @0.08, @0.40, @2.0, @1.4],
                                @[@1.0, @0.72, @0.30, @0.30, @1.3, @1.0]]) {
            CAEmitterCell *cell = LivelyCell(LivelyDotImage(64, NSColor.whiteColor),
                                            [spec[5] doubleValue], 22, 26,
                                            [spec[4] doubleValue]);
            cell.emissionLongitude = M_PI / 2;
            cell.emissionRange = 0.5;
            cell.alphaSpeed = -0.02;
            CGColorRef ember = LivelyColor([spec[0] doubleValue], [spec[1] doubleValue],
                                           [spec[2] doubleValue], [spec[3] doubleValue]);
            cell.color = ember;
            CGColorRelease(ember);
            [cells addObject:cell];
        }
    }

    CAGradientLayer *base = LivelyGradient(background, @[@0, @0.55, @1], start, end);
    base.frame = CGRectMake(0, 0, size.width, size.height);
    [root addSublayer:base];

    CAEmitterLayer *emitter = [CAEmitterLayer layer];
    emitter.emitterCells = cells;
    emitter.emitterShape = kCAEmitterLayerRectangle;
    emitter.renderMode = kCAEmitterLayerAdditive;
    emitter.frame = CGRectMake(0, 0, size.width, size.height);
    emitter.emitterPosition = CGPointMake(size.width / 2, size.height / 2);
    emitter.emitterSize = size;
    [root addSublayer:emitter];
    return root;
}

#pragma mark - View

@interface LivelySaverView : ScreenSaverView
@end

@interface LivelySaverView ()
@property(nonatomic, strong) NSView *content;
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) AVPlayerLayer *playerLayer;
@property(nonatomic, strong) WKWebView *webView;
@property(nonatomic, strong) id endObserver;
@property(nonatomic, copy) NSString *presetID;
@property(nonatomic, assign) CGSize presetSize;
@property(nonatomic, assign) BOOL built;
@property(nonatomic, assign) BOOL scenePaused;
@end

@implementation LivelySaverView

- (instancetype)initWithFrame:(NSRect)frame isPreview:(BOOL)isPreview {
    self = [super initWithFrame:frame isPreview:isPreview];
    if (self) {
        self.wantsLayer = YES;
        self.layer.backgroundColor = NSColor.blackColor.CGColor;
        self.autoresizesSubviews = YES;
        [self build];
    }
    return self;
}

- (void)startAnimation {
    [super startAnimation];
    if (!self.built) [self build];
    if (self.player) [self.player play];
    if (self.webView) {
        [self.webView evaluateJavaScript:
            @"document.querySelectorAll('video, audio').forEach(function (e) {"
             " if (e.dataset.livelyPaused) { delete e.dataset.livelyPaused;"
             " e.play().catch(function () {}); } });"
            completionHandler:nil];
    }
    if (!self.scenePaused) return;
    self.scenePaused = NO;
    // Resume from the frozen time, not from the start of the animation.
    CALayer *layer = self.content.layer;
    CFTimeInterval paused = layer.timeOffset;
    layer.speed = 1;
    layer.timeOffset = 0;
    layer.beginTime = 0;
    layer.beginTime = [layer convertTime:CACurrentMediaTime() fromLayer:nil] - paused;
}

- (void)stopAnimation {
    [super stopAnimation];
    if (self.player) [self.player pause];
    if (self.webView) {
        [self.webView evaluateJavaScript:
            @"document.querySelectorAll('video, audio').forEach(function (e) {"
             " if (!e.paused) { e.dataset.livelyPaused = '1'; e.pause(); } });"
            completionHandler:nil];
    }
    if (self.scenePaused) return;
    self.scenePaused = YES;
    CALayer *layer = self.content.layer;
    layer.timeOffset = [layer convertTime:CACurrentMediaTime() fromLayer:nil];
    layer.speed = 0;
}

- (void)layout {
    [super layout];
    if (!self.built) return;

    // A scene is drawn for one size.  Draw it again when the view changes size.
    if (self.presetID && !CGSizeEqualToSize(self.bounds.size, self.presetSize)) {
        NSString *preset = self.presetID;
        [self removeContent];
        [self showPreset:preset];
        if (self.scenePaused) {
            CALayer *layer = self.content.layer;
            layer.timeOffset = [layer convertTime:CACurrentMediaTime() fromLayer:nil];
            layer.speed = 0;
        }
    }
    self.content.frame = self.bounds;
    self.webView.frame = self.bounds;
    self.playerLayer.frame = self.bounds;
}

#pragma mark Build

- (void)build {
    if (self.built) return;
    self.built = YES;

    NSDictionary *library = LivelyLibrary();
    NSDictionary *item = LivelyActiveItem(library);
    NSString *fit = [library[@"fit"] isKindOfClass:[NSString class]] ? library[@"fit"] : @"fill";
    BOOL mute = [library[@"muteVideo"] isKindOfClass:[NSNumber class]]
        ? [library[@"muteVideo"] boolValue] : YES;

    [self removeContent];

    if (!item) {
        [self showPreset:@"aurora"];
        return;
    }


    NSString *kind = item[@"kind"];
    NSString *source = item[@"source"];
    if (![source isKindOfClass:[NSString class]]) {
        [self showPreset:@"aurora"];
        return;
    }

    if ([kind isEqual:@"preset"]) {
        [self showPreset:source];
    } else if ([[source lowercaseString] hasPrefix:@"https://"]) {
        NSURL *url = [NSURL URLWithString:source];
        // A local or private address is refused, as the app refuses it.
        // A link with a user name, a password or another port is refused too.
        BOOL plainPort = url.port == nil || [url.port isEqualToNumber:@443];
        BOOL clean = [source rangeOfCharacterFromSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]].location == NSNotFound
            && ![source containsString:@"\\"];
        if (url && clean && url.user == nil && url.password == nil && plainPort
            && LivelyPublicHost(url.host)) {
            [self showWeb:url mute:mute];
        } else {
            [self showPreset:@"aurora"];
        }
    } else if ([[source lowercaseString] hasPrefix:@"http://"]) {
        // The app refuses a plain http page, so the saver refuses it too:
        // a network can change the page on the way.
        [self showPreset:@"aurora"];
    } else if ([kind isEqual:@"video"]) {
        [self showVideo:[NSURL fileURLWithPath:source] fit:fit mute:mute];
    } else if ([kind isEqual:@"image"]) {
        // A web view plays an animated GIF or WebP; NSImage shows one frame.
        NSString *ext = [source.pathExtension lowercaseString];
        if ([ext isEqual:@"gif"] || [ext isEqual:@"webp"]) {
            [self showGIF:[NSURL fileURLWithPath:source] fit:fit];
        } else {
            [self showImage:[NSURL fileURLWithPath:source] fit:fit];
        }
    } else if (LivelyIsFile(source)) {
        [self showWeb:[NSURL fileURLWithPath:source] mute:mute];
    } else {
        // A missing local page shows the default scene, not a white window.
        [self showPreset:@"aurora"];
    }
}

- (void)removeContent {
    if (self.endObserver) {
        [[NSNotificationCenter defaultCenter] removeObserver:self.endObserver];
        self.endObserver = nil;
    }
    [self.player pause];
    [self.player replaceCurrentItemWithPlayerItem:nil];
    self.player = nil;
    self.playerLayer = nil;
    self.presetID = nil;
    [self.webView stopLoading];
    [self.webView removeFromSuperview];
    self.webView = nil;
    [self.content removeFromSuperview];
    self.content = nil;
}

- (void)showPreset:(NSString *)preset {
    self.presetID = preset;
    self.presetSize = self.bounds.size;

    CALayer *root = LivelyPresetLayer(preset, self.bounds.size);
    root.frame = self.bounds;
    NSView *view = [[NSView alloc] initWithFrame:self.bounds];
    view.wantsLayer = YES;
    view.layer = root;
    view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [self addSubview:view];
    self.content = view;
}

- (void)showVideo:(NSURL *)url fit:(NSString *)fit mute:(BOOL)mute {
    AVPlayerItem *item = [AVPlayerItem playerItemWithURL:url];
    AVPlayer *player = [AVPlayer playerWithPlayerItem:item];
    player.muted = mute;
    player.preventsDisplaySleepDuringVideoPlayback = NO;

    __weak typeof(self) weakSelf = self;
    self.endObserver = [[NSNotificationCenter defaultCenter]
        addObserverForName:AVPlayerItemDidPlayToEndTimeNotification
                    object:item
                     queue:NSOperationQueue.mainQueue
                usingBlock:^(NSNotification *note) {
        AVPlayer *strongPlayer = weakSelf.player;
        [strongPlayer seekToTime:CMTimeMake(0, 1)];
        [strongPlayer play];
    }];

    AVPlayerLayer *layer = [AVPlayerLayer playerLayerWithPlayer:player];
    layer.videoGravity = [fit isEqual:@"fit"] ? AVLayerVideoGravityResizeAspect
        : [fit isEqual:@"stretch"] ? AVLayerVideoGravityResize
        : AVLayerVideoGravityResizeAspectFill;
    layer.frame = self.bounds;

    CALayer *root = [CALayer layer];
    root.backgroundColor = NSColor.blackColor.CGColor;
    root.masksToBounds = YES;
    // A preset sits behind the video, so a file that cannot play leaves this
    // scene in view instead of a black screen.
    CALayer *behind = LivelyPresetLayer(@"aurora", self.bounds.size);
    behind.frame = self.bounds;
    [root addSublayer:behind];
    [root addSublayer:layer];

    NSView *view = [[NSView alloc] initWithFrame:self.bounds];
    view.wantsLayer = YES;
    view.layer = root;
    view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [self addSubview:view];

    self.player = player;
    self.playerLayer = layer;
    self.content = view;
    [player play];
}

- (void)showImage:(NSURL *)url fit:(NSString *)fit {
    NSImage *image = [[NSImage alloc] initWithContentsOfURL:url];
    if (!image) {
        [self showPreset:@"aurora"];
        return;
    }
    CALayer *layer = [CALayer layer];
    layer.contents = (__bridge id)[image CGImageForProposedRect:NULL context:NULL hints:NULL];
    layer.contentsGravity = [fit isEqual:@"fit"] ? kCAGravityResizeAspect
        : [fit isEqual:@"stretch"] ? kCAGravityResize
        : kCAGravityResizeAspectFill;
    layer.masksToBounds = YES;

    NSView *view = [[NSView alloc] initWithFrame:self.bounds];
    view.wantsLayer = YES;
    view.layer = layer;
    view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [self addSubview:view];
    self.content = view;
}

- (void)showGIF:(NSURL *)url fit:(NSString *)fit {
    if (!LivelyIsFile(url.path)) {
        [self showPreset:@"aurora"];
        return;
    }
    WKWebViewConfiguration *configuration = [[WKWebViewConfiguration alloc] init];
    configuration.defaultWebpagePreferences.allowsContentJavaScript = NO;
    WKWebView *view = [[WKWebView alloc] initWithFrame:self.bounds configuration:configuration];
    view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    view.underPageBackgroundColor = NSColor.blackColor;

    NSString *object = [fit isEqual:@"fit"] ? @"contain"
        : [fit isEqual:@"stretch"] ? @"fill" : @"cover";
    // Percent-encode the name: # ? & and ' would break the page or the URL.
    NSMutableCharacterSet *plain = [NSMutableCharacterSet new];
    [plain addCharactersInString:@"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~"];
    NSString *name = [url.lastPathComponent
        stringByAddingPercentEncodingWithAllowedCharacters:plain];
    NSString *html = [NSString stringWithFormat:
        @"<html><body style='margin:0;background:#000;overflow:hidden'>"
         "<img src='%@' style='width:100vw;height:100vh;object-fit:%@'></body></html>",
        name, object];
    [view loadHTMLString:html baseURL:[url URLByDeletingLastPathComponent]];

    [self addSubview:view];
    self.webView = view;
    self.content = view;
}

- (void)showWeb:(NSURL *)url mute:(BOOL)mute {
    WKWebViewConfiguration *configuration = [[WKWebViewConfiguration alloc] init];
    configuration.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone;
    configuration.defaultWebpagePreferences.allowsContentJavaScript = YES;

    if (mute) {
        NSString *script =
            @"document.addEventListener('DOMContentLoaded', function () {"
             " document.querySelectorAll('video, audio').forEach(function (e) { e.muted = true; });"
             " });";
        [configuration.userContentController addUserScript:
            [[WKUserScript alloc] initWithSource:script
                                   injectionTime:WKUserScriptInjectionTimeAtDocumentEnd
                                forMainFrameOnly:NO]];
    }

    WKWebView *view = [[WKWebView alloc] initWithFrame:self.bounds configuration:configuration];
    view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    view.underPageBackgroundColor = NSColor.blackColor;
    if (url.isFileURL) {
        // A page in a pack subfolder needs to read files at the pack root.
        [view loadFileURL:url
            allowingReadAccessToURL:[NSURL fileURLWithPath:LivelyReadRoot(url.path)]];
    } else {
        [view loadRequest:[NSURLRequest requestWithURL:url]];
    }

    [self addSubview:view];
    self.webView = view;
    self.content = view;
}

@end
