// Thin iOS shell.
//  - LauncherView: native UIKit setup screen (Minecraft folder or jar import, control layout
//    import, username, render distance, Play, Share log). Native controls, so it works even if
//    the game view's input path does not.
//  - GameView: full-screen CAMetalLayer driven by a display link; touches and the keyboard are
//    forwarded to the Rust app (crates/ffi/src/app.rs), which draws every in-game screen.
// Built with plain clang in CI (no Xcode project); see ios/build-ipa.sh.

#import <GameController/GameController.h>
#import <QuartzCore/CAMetalLayer.h>
#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include "mcclient.h"

static NSString *DocumentsDir(void) {
    return NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
}

static NSString *OptionsPath(void) { return [DocumentsDir() stringByAppendingPathComponent:@"options.txt"]; }
static NSString *LogPath(void) { return [DocumentsDir() stringByAppendingPathComponent:@"mc-rs-log.txt"]; }

// options.txt is shared with the Rust app: "key:value" lines; unknown keys are preserved.
static NSMutableArray<NSArray<NSString *> *> *LoadOptions(void) {
    NSMutableArray *out = [NSMutableArray array];
    NSString *text = [NSString stringWithContentsOfFile:OptionsPath() encoding:NSUTF8StringEncoding error:nil];
    for (NSString *line in [text componentsSeparatedByString:@"\n"]) {
        NSRange r = [line rangeOfString:@":"];
        if (r.location == NSNotFound) continue;
        [out addObject:@[ [line substringToIndex:r.location], [line substringFromIndex:r.location + 1] ]];
    }
    return out;
}

static NSString *GetOption(NSArray<NSArray<NSString *> *> *opts, NSString *key) {
    for (NSArray *kv in opts) if ([kv[0] isEqualToString:key]) return kv[1];
    return nil;
}

static void SetOption(NSMutableArray<NSArray<NSString *> *> *opts, NSString *key, NSString *value) {
    for (NSUInteger i = 0; i < opts.count; i++) {
        if ([opts[i][0] isEqualToString:key]) {
            opts[i] = @[ key, value ];
            return;
        }
    }
    [opts addObject:@[ key, value ]];
}

static void SaveOptions(NSArray<NSArray<NSString *> *> *opts) {
    NSMutableString *s = [NSMutableString string];
    for (NSArray *kv in opts) [s appendFormat:@"%@:%@\n", kv[0], kv[1]];
    [s writeToFile:OptionsPath() atomically:YES encoding:NSUTF8StringEncoding error:nil];
}

static NSString *FindJar(void) {
    NSArray *files = [NSFileManager.defaultManager contentsOfDirectoryAtPath:DocumentsDir() error:nil];
    NSString *best = nil;
    for (NSString *f in files) {
        if (![f.pathExtension.lowercaseString isEqualToString:@"jar"]) continue;
        if (!best || [f containsString:@"1.20.4"]) best = f;
    }
    return best;
}

// ---- HTTPS for Rust (mcc_shell_http) ----

int32_t mcc_shell_http(const char *method, const char *url, const char *headers, const uint8_t *body,
                       size_t body_len, void *ctx, void (*sink)(void *ctx, const uint8_t *data, size_t len)) {
    NSURL *u = [NSURL URLWithString:@(url)];
    if (!u) {
        const char *m = "bad URL";
        sink(ctx, (const uint8_t *)m, strlen(m));
        return -1;
    }
    NSMutableURLRequest *req = [NSMutableURLRequest requestWithURL:u];
    req.HTTPMethod = @(method);
    req.timeoutInterval = 30;
    for (NSString *line in [@(headers) componentsSeparatedByString:@"\n"]) {
        NSRange r = [line rangeOfString:@": "];
        if (r.location == NSNotFound) continue;
        [req setValue:[line substringFromIndex:r.location + 2] forHTTPHeaderField:[line substringToIndex:r.location]];
    }
    if (body_len > 0) req.HTTPBody = [NSData dataWithBytes:body length:body_len];
    __block int32_t status = -1;
    __block NSData *result = nil;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    [[NSURLSession.sharedSession dataTaskWithRequest:req
                                   completionHandler:^(NSData *data, NSURLResponse *resp, NSError *error) {
        if (error) {
            result = [error.localizedDescription dataUsingEncoding:NSUTF8StringEncoding];
        } else {
            status = (int32_t)((NSHTTPURLResponse *)resp).statusCode;
            result = data;
        }
        dispatch_semaphore_signal(done);
    }] resume];
    dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
    if (result.length) sink(ctx, result.bytes, result.length);
    return status;
}

// ---- Hardware keyboard while playing ----

// Movement keys by HID usage (physical position, so any layout works): 0 forward, 1 back,
// 2 left, 3 right, 4 jump, 5 sneak, 6 sprint (see mcc_app_game_key).
static int GameKeyFor(UIPress *p) API_AVAILABLE(ios(13.4)) {
    switch (p.key.keyCode) {
        case UIKeyboardHIDUsageKeyboardW: return 0;
        case UIKeyboardHIDUsageKeyboardS: return 1;
        case UIKeyboardHIDUsageKeyboardA: return 2;
        case UIKeyboardHIDUsageKeyboardD: return 3;
        case UIKeyboardHIDUsageKeyboardSpacebar: return 4;
        case UIKeyboardHIDUsageKeyboardLeftShift: return 5;
        case UIKeyboardHIDUsageKeyboardLeftControl: return 6;
        default: return -1;
    }
}

// Other key bindings (see mcc_app_action): 0 inventory (E), 1 camera (F5), 2 drop (Q),
// 4 swap hands (F); 100 the player list (Tab, held).
static int ActionFor(UIPress *p) API_AVAILABLE(ios(13.4)) {
    switch (p.key.keyCode) {
        case UIKeyboardHIDUsageKeyboardE: return 0;
        case UIKeyboardHIDUsageKeyboardF5: return 1;
        case UIKeyboardHIDUsageKeyboardQ: return (p.key.modifierFlags & UIKeyModifierControl) ? 3 : 2;
        case UIKeyboardHIDUsageKeyboardF: return 4;
        case UIKeyboardHIDUsageKeyboardTab: return 100;
        default: return -1;
    }
}

// First responder while no text field is focused: receives key presses without bringing up the
// on-screen keyboard (it doesn't adopt UIKeyInput). Its superview, the GameView, still sees
// the Esc and arrow key commands through the responder chain.
@interface KeyCatcher : UIView
@property(nonatomic, assign) McApp *app;
@end

@implementation KeyCatcher

- (BOOL)canBecomeFirstResponder { return YES; }

- (BOOL)sendPresses:(NSSet<UIPress *> *)presses down:(bool)down {
    BOOL handled = NO;
    if (@available(iOS 13.4, *)) {
        for (UIPress *p in presses) {
            int k = p.key ? GameKeyFor(p) : -1;
            if (k >= 0 && self.app) {
                mcc_app_game_key(self.app, k, down);
                handled = YES;
                continue;
            }
            int a = p.key ? ActionFor(p) : -1;
            if (a == 100 && self.app) {
                mcc_app_player_list(self.app, down);
                handled = YES;
            } else if (a >= 0 && self.app) {
                if (down) mcc_app_action(self.app, a);
                handled = YES;
            }
        }
    }
    return handled;
}

- (void)pressesBegan:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)e {
    if (![self sendPresses:presses down:true]) [super pressesBegan:presses withEvent:e];
}
- (void)pressesEnded:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)e {
    if (![self sendPresses:presses down:false]) [super pressesEnded:presses withEvent:e];
}
- (void)pressesCancelled:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)e {
    if (![self sendPresses:presses down:false]) [super pressesCancelled:presses withEvent:e];
}

@end

// ---- Metal view ----

@interface GameView : UIView <UIKeyInput>
@property(nonatomic, assign) McApp *app;
- (CGFloat)pixelScale;
@end

@implementation GameView

+ (Class)layerClass {
    return [CAMetalLayer class];
}

- (CGFloat)pixelScale {
    return self.window.screen.nativeScale ?: UIScreen.mainScreen.nativeScale;
}

- (CGSize)drawableSize {
    CGFloat s = [self pixelScale];
    return CGSizeMake(round(self.bounds.size.width * s), round(self.bounds.size.height * s));
}

- (void)layoutSubviews {
    [super layoutSubviews];
    self.contentScaleFactor = [self pixelScale];
    // wgpu sets the layer's drawableSize when it configures the surface.
    CGSize d = [self drawableSize];
    if (self.app) mcc_app_resize(self.app, (uint32_t)d.width, (uint32_t)d.height);
}

- (void)sendTouches:(NSSet<UITouch *> *)touches phase:(int32_t)phase {
    if (!self.app) return;
    CGFloat s = [self pixelScale];
    for (UITouch *t in touches) {
        CGPoint p = [t locationInView:self];
        // The UITouch object stays the same for one finger from began to ended: use it as the id.
        mcc_app_touch(self.app, (uint64_t)(uintptr_t)t, phase, (float)(p.x * s), (float)(p.y * s));
    }
}

- (void)touchesBegan:(NSSet<UITouch *> *)t withEvent:(UIEvent *)e { [self sendTouches:t phase:0]; }
- (void)touchesMoved:(NSSet<UITouch *> *)t withEvent:(UIEvent *)e { [self sendTouches:t phase:1]; }
- (void)touchesEnded:(NSSet<UITouch *> *)t withEvent:(UIEvent *)e { [self sendTouches:t phase:2]; }
- (void)touchesCancelled:(NSSet<UITouch *> *)t withEvent:(UIEvent *)e { [self sendTouches:t phase:3]; }

- (BOOL)canBecomeFirstResponder { return self.app != NULL; }

// The keyboard's hide key (or a hardware keyboard) took the keyboard away: tell the app, so it
// doesn't ask for it again on the next frame.
- (BOOL)resignFirstResponder {
    BOOL r = [super resignFirstResponder];
    if (r && self.app && mcc_app_wants_keyboard(self.app)) mcc_app_keyboard_hidden(self.app);
    return r;
}
- (BOOL)hasText { return YES; }
- (UITextAutocorrectionType)autocorrectionType { return UITextAutocorrectionTypeNo; }
- (UITextAutocapitalizationType)autocapitalizationType { return UITextAutocapitalizationTypeNone; }
- (UITextSpellCheckingType)spellCheckingType { return UITextSpellCheckingTypeNo; }

- (void)insertText:(NSString *)text {
    if (!self.app) return;
    if ([text isEqualToString:@"\n"]) mcc_app_key(self.app, 1);
    else if ([text isEqualToString:@"\t"]) mcc_app_key(self.app, 3);
    else mcc_app_text(self.app, text.UTF8String);
}

- (void)deleteBackward {
    if (self.app) mcc_app_key(self.app, 0);
}

- (NSArray<UIKeyCommand *> *)keyCommands {
    NSMutableArray *cmds = [NSMutableArray array];
    for (NSString *k in @[ UIKeyInputEscape, UIKeyInputUpArrow, UIKeyInputDownArrow, UIKeyInputLeftArrow, UIKeyInputRightArrow ]) {
        UIKeyCommand *c = [UIKeyCommand keyCommandWithInput:k modifierFlags:0 action:@selector(onKey:)];
        c.wantsPriorityOverSystemBehavior = YES;
        [cmds addObject:c];
    }
    return cmds;
}

- (void)onKey:(UIKeyCommand *)cmd {
    if (!self.app) return;
    NSDictionary *map = @{ UIKeyInputEscape : @2, UIKeyInputUpArrow : @4, UIKeyInputDownArrow : @5, UIKeyInputLeftArrow : @6, UIKeyInputRightArrow : @7 };
    NSNumber *k = map[cmd.input];
    if (k) mcc_app_key(self.app, k.intValue);
}

@end

// ---- Game folder ----

// The bookmark of the folder the user picked (Files keeps it valid across launches; the folder
// itself is never copied).
static NSString *const GameFolderKey = @"gameFolderBookmark";

static NSURL *ResolveGameFolder(void) {
    NSData *data = [NSUserDefaults.standardUserDefaults dataForKey:GameFolderKey];
    if (!data) return nil;
    BOOL stale = NO;
    NSURL *url = [NSURL URLByResolvingBookmarkData:data options:0 relativeToURL:nil bookmarkDataIsStale:&stale error:nil];
    if (!url || ![url startAccessingSecurityScopedResource]) return nil;
    if (stale) {
        NSData *fresh = [url bookmarkDataWithOptions:0 includingResourceValuesForKeys:nil relativeToURL:nil error:nil];
        if (fresh) [NSUserDefaults.standardUserDefaults setObject:fresh forKey:GameFolderKey];
    }
    return url;
}

typedef NS_ENUM(NSInteger, PickKind) { PickJar, PickFolder, PickLayout };

// ---- Game controller ----

enum { PadButtonCount = 17 };

// GCExtendedGamepad's buttons in GLFW gamepad order (see mcc_app_gamepad_button); the two
// triggers follow as 15 and 16 and are sent as 349 and 350. A button the controller lacks is
// nil and never pressed.
static BOOL PadPressed(GCExtendedGamepad *g, int i) {
    GCControllerButtonInput *b = nil;
    switch (i) {
        case 0: b = g.buttonA; break;
        case 1: b = g.buttonB; break;
        case 2: b = g.buttonX; break;
        case 3: b = g.buttonY; break;
        case 4: b = g.leftShoulder; break;
        case 5: b = g.rightShoulder; break;
        case 6: b = g.buttonOptions; break;
        case 7: b = g.buttonMenu; break;
        case 8: b = g.buttonHome; break;
        case 9: b = g.leftThumbstickButton; break;
        case 10: b = g.rightThumbstickButton; break;
        case 11: b = g.dpad.up; break;
        case 12: b = g.dpad.right; break;
        case 13: b = g.dpad.down; break;
        case 14: b = g.dpad.left; break;
        case 15: b = g.leftTrigger; break;
        case 16: b = g.rightTrigger; break;
    }
    return b.isPressed;
}

// ---- Launcher ----

@interface RootViewController : UIViewController <UIDocumentPickerDelegate, UITextFieldDelegate>
@property(nonatomic, strong) GameView *gameView;
@property(nonatomic, strong) KeyCatcher *keyCatcher;
@property(nonatomic, strong) CADisplayLink *displayLink;
@property(nonatomic, strong) UIImpactFeedbackGenerator *lightHaptic, *mediumHaptic;
@property(nonatomic, strong) UIScrollView *launcher;
@property(nonatomic, strong) UILabel *jarLabel;
@property(nonatomic, strong) UILabel *folderLabel;
// What the document picker is open for.
@property(nonatomic, assign) PickKind picking;
// The Minecraft folder the user picked, held open through its security-scoped bookmark.
@property(nonatomic, strong) NSURL *gameFolder;
@property(nonatomic, assign) BOOL gameFolderHasJar;
// Controller buttons as last sent, by GLFW gamepad number (triggers at 15/16).
@property(nonatomic, assign) uint32_t padButtons;
@property(nonatomic, strong) UILabel *errorLabel;
@property(nonatomic, strong) UITextField *nameField;
@property(nonatomic, strong) UISlider *distanceSlider;
@property(nonatomic, strong) UILabel *distanceLabel;
@property(nonatomic, strong) UIButton *playButton;
@end

@implementation RootViewController

- (void)loadView {
    self.gameView = [[GameView alloc] initWithFrame:UIScreen.mainScreen.bounds];
    self.gameView.backgroundColor = UIColor.blackColor;
    self.gameView.multipleTouchEnabled = YES;
    self.keyCatcher = [[KeyCatcher alloc] initWithFrame:CGRectZero];
    [self.gameView addSubview:self.keyCatcher];
    self.view = self.gameView;
}

- (BOOL)prefersStatusBarHidden { return YES; }
- (BOOL)prefersHomeIndicatorAutoHidden { return YES; }

- (void)viewDidLoad {
    [super viewDidLoad];
    [self buildLauncher];
    [self refreshLauncher];
}

- (UIButton *)button:(NSString *)title action:(SEL)action prominent:(BOOL)prominent {
    UIButtonConfiguration *c = prominent ? [UIButtonConfiguration filledButtonConfiguration] : [UIButtonConfiguration grayButtonConfiguration];
    c.title = title;
    c.buttonSize = UIButtonConfigurationSizeLarge;
    UIButton *b = [UIButton buttonWithConfiguration:c primaryAction:nil];
    [b addTarget:self action:action forControlEvents:UIControlEventTouchUpInside];
    return b;
}

- (UILabel *)label:(NSString *)text size:(CGFloat)size weight:(UIFontWeight)w color:(UIColor *)color {
    UILabel *l = [[UILabel alloc] init];
    l.text = text;
    l.font = [UIFont systemFontOfSize:size weight:w];
    l.textColor = color;
    l.numberOfLines = 0;
    return l;
}

- (void)buildLauncher {
    UIScrollView *scroll = [[UIScrollView alloc] initWithFrame:self.view.bounds];
    scroll.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    scroll.backgroundColor = [UIColor colorWithRed:0.11 green:0.11 blue:0.13 alpha:1];
    scroll.keyboardDismissMode = UIScrollViewKeyboardDismissModeInteractive;

    UIStackView *stack = [[UIStackView alloc] init];
    stack.axis = UILayoutConstraintAxisVertical;
    stack.spacing = 14;
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    [scroll addSubview:stack];

    UIColor *dim = [UIColor colorWithWhite:0.7 alpha:1];
    [stack addArrangedSubview:[self label:@"mc-rs" size:44 weight:UIFontWeightHeavy color:UIColor.whiteColor]];
    [stack addArrangedSubview:[self label:@"Minecraft: Java Edition 1.20.4 client (offline mode)" size:17 weight:UIFontWeightRegular color:dim]];

    self.folderLabel = [self label:@"" size:15 weight:UIFontWeightRegular color:UIColor.whiteColor];
    [stack addArrangedSubview:self.folderLabel];
    [stack addArrangedSubview:[self button:@"Use a Minecraft folder…" action:@selector(pickFolder) prominent:NO]];

    self.jarLabel = [self label:@"" size:17 weight:UIFontWeightSemibold color:UIColor.whiteColor];
    [stack addArrangedSubview:self.jarLabel];
    [stack addArrangedSubview:[self button:@"Import client jar…" action:@selector(pickJar) prominent:NO]];
    [stack addArrangedSubview:[self button:@"Import control layout (.json)…" action:@selector(pickLayout) prominent:NO]];

    [stack addArrangedSubview:[self label:@"Username" size:15 weight:UIFontWeightMedium color:dim]];
    self.nameField = [[UITextField alloc] init];
    self.nameField.borderStyle = UITextBorderStyleRoundedRect;
    self.nameField.placeholder = @"Player";
    self.nameField.autocorrectionType = UITextAutocorrectionTypeNo;
    self.nameField.autocapitalizationType = UITextAutocapitalizationTypeNone;
    self.nameField.returnKeyType = UIReturnKeyDone;
    self.nameField.delegate = self;
    [self.nameField.heightAnchor constraintEqualToConstant:44].active = YES;
    [stack addArrangedSubview:self.nameField];

    self.distanceLabel = [self label:@"" size:15 weight:UIFontWeightMedium color:dim];
    [stack addArrangedSubview:self.distanceLabel];
    self.distanceSlider = [[UISlider alloc] init];
    self.distanceSlider.minimumValue = 2;
    self.distanceSlider.maximumValue = 16;
    [self.distanceSlider addTarget:self action:@selector(distanceChanged) forControlEvents:UIControlEventValueChanged];
    [stack addArrangedSubview:self.distanceSlider];

    self.playButton = [self button:@"Play" action:@selector(play) prominent:YES];
    [stack addArrangedSubview:self.playButton];

    self.errorLabel = [self label:@"" size:15 weight:UIFontWeightRegular color:[UIColor colorWithRed:1 green:0.45 blue:0.45 alpha:1]];
    [stack addArrangedSubview:self.errorLabel];

    [stack addArrangedSubview:[self button:@"Share log" action:@selector(shareLog) prominent:NO]];
    [stack addArrangedSubview:[self label:
        @"Your own 1.20.4 client jar is required; nothing from Mojang ships with this app.\n\n"
        @"Easiest: \"Use a Minecraft folder\" and pick a PojavLauncher / Amethyst folder or a copied "
        @".minecraft. Its 1.20.4 jar, assets, control layouts and server list are used where they are, "
        @"and only missing sounds and the title panorama are downloaded. Otherwise import "
        @"versions/1.20.4/1.20.4.jar, or copy it into Files › On My iPad › mc-rs.\n\n"
        @"Touch controls are PojavLauncher's: your layout from controlmap/default.json is used, or import "
        @"one above. Game controllers use controlmap/gamepads/default.json.\n\n"
        @"Singleplayer isn't available: this app only joins servers. If something goes wrong, use Share "
        @"log and send the file."
        size:13 weight:UIFontWeightRegular color:dim]];

    UILayoutGuide *g = scroll.contentLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [stack.topAnchor constraintEqualToAnchor:g.topAnchor constant:40],
        [stack.bottomAnchor constraintEqualToAnchor:g.bottomAnchor constant:-40],
        [stack.centerXAnchor constraintEqualToAnchor:scroll.frameLayoutGuide.centerXAnchor],
        [stack.widthAnchor constraintEqualToConstant:420],
    ]];
    [self.view addSubview:scroll];
    self.launcher = scroll;
}

- (void)refreshLauncher {
    if (!self.gameFolder) self.gameFolder = ResolveGameFolder();
    self.gameFolderHasJar = NO;
    if (self.gameFolder) {
        char summary[4096] = {0};
        self.gameFolderHasJar = mcc_scan_game_dir(self.gameFolder.path.UTF8String, summary, sizeof summary);
        self.folderLabel.text = [NSString stringWithFormat:@"Minecraft folder: %@\n%@", self.gameFolder.lastPathComponent,
                                                           [NSString stringWithUTF8String:summary] ?: @""];
    } else {
        self.folderLabel.text = @"No Minecraft folder picked";
    }
    NSString *jar = FindJar();
    if (self.gameFolderHasJar) self.jarLabel.text = @"✓ Using the folder's client jar";
    else self.jarLabel.text = jar ? [NSString stringWithFormat:@"✓ Client jar: %@", jar] : @"✗ No client jar yet";
    self.playButton.enabled = jar != nil || self.gameFolderHasJar;
    NSArray *opts = LoadOptions();
    self.nameField.text = GetOption(opts, @"username") ?: @"Player";
    NSString *rd = GetOption(opts, @"renderDistance");
    self.distanceSlider.value = rd ? rd.intValue : 8;
    [self distanceChanged];
}

- (void)distanceChanged {
    int v = (int)lroundf(self.distanceSlider.value);
    self.distanceLabel.text = [NSString stringWithFormat:@"Render distance: %d chunks", v];
}

- (BOOL)textFieldShouldReturn:(UITextField *)tf {
    [tf resignFirstResponder];
    return YES;
}

- (void)play {
    NSString *name = [self.nameField.text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
    NSCharacterSet *bad = [[NSCharacterSet characterSetWithCharactersInString:
        @"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_"] invertedSet];
    if (name.length < 3 || name.length > 16 || [name rangeOfCharacterFromSet:bad].location != NSNotFound) {
        self.errorLabel.text = @"Username must be 3-16 letters, digits or _.";
        return;
    }
    [self.nameField resignFirstResponder];
    NSMutableArray *opts = LoadOptions();
    SetOption(opts, @"username", name);
    SetOption(opts, @"renderDistance", [NSString stringWithFormat:@"%d", (int)lroundf(self.distanceSlider.value)]);
    SaveOptions(opts);
    self.errorLabel.text = @"";
    [self startApp];
}

- (void)startApp {
    [self.gameView layoutIfNeeded];
    CGSize d = [self.gameView drawableSize];
    char err[1024] = {0};
    McApp *app = mcc_app_create((__bridge void *)self.gameView.layer, (uint32_t)d.width, (uint32_t)d.height,
                                DocumentsDir().UTF8String, self.gameFolder ? self.gameFolder.path.UTF8String : NULL,
                                err, sizeof err);
    if (!app) {
        self.errorLabel.text = [NSString stringWithUTF8String:err] ?: @"Could not start.";
        return;
    }
    // Pojav lays its controls out in points.
    mcc_app_set_ui_scale(app, (float)[self.gameView pixelScale]);
    self.gameView.app = app;
    self.keyCatcher.app = app;
    self.lightHaptic = [[UIImpactFeedbackGenerator alloc] initWithStyle:UIImpactFeedbackStyleLight];
    self.mediumHaptic = [[UIImpactFeedbackGenerator alloc] initWithStyle:UIImpactFeedbackStyleMedium];
    self.launcher.hidden = YES;
    self.displayLink = [CADisplayLink displayLinkWithTarget:self selector:@selector(tick)];
    self.displayLink.preferredFrameRateRange = CAFrameRateRangeMake(30, 60, 60);
    [self.displayLink addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
}

- (void)tick {
    McApp *app = self.gameView.app;
    if (!app) return;
    mcc_app_frame(app);
    uint8_t haptics = mcc_app_take_haptics(app);
    if (haptics & 1) [self.lightHaptic impactOccurred];
    if (haptics & 2) [self.mediumHaptic impactOccurred];
    [self pollGamepad:app];
    // Text fields take the keyboard (GameView adopts UIKeyInput); otherwise the key catcher
    // gets hardware key presses for movement without showing the on-screen keyboard.
    BOOL wants = mcc_app_wants_keyboard(app);
    if (wants && !self.gameView.isFirstResponder) [self.gameView becomeFirstResponder];
    if (!wants && !self.keyCatcher.isFirstResponder) [self.keyCatcher becomeFirstResponder];
}

- (void)shareLog {
    NSURL *url = [NSURL fileURLWithPath:LogPath()];
    if (![NSFileManager.defaultManager fileExistsAtPath:url.path]) {
        self.errorLabel.text = @"No log yet: press Play first.";
        return;
    }
    UIActivityViewController *a = [[UIActivityViewController alloc] initWithActivityItems:@[ url ] applicationActivities:nil];
    a.popoverPresentationController.sourceView = self.view;
    a.popoverPresentationController.sourceRect = CGRectMake(CGRectGetMidX(self.view.bounds), CGRectGetMidY(self.view.bounds), 1, 1);
    [self presentViewController:a animated:YES completion:nil];
}

// The current controller's buttons (on change) and sticks (every frame), like Pojav's
// GLFW gamepad polling.
- (void)pollGamepad:(McApp *)app {
    GCExtendedGamepad *g = GCController.current.extendedGamepad;
    uint32_t now = 0;
    for (int i = 0; g && i < PadButtonCount; i++) now |= (uint32_t)PadPressed(g, i) << i;
    uint32_t changed = now ^ self.padButtons;
    for (int i = 0; i < PadButtonCount; i++) {
        if (!(changed & (1u << i))) continue;
        int32_t button = i == 15 ? 349 : i == 16 ? 350 : i;
        mcc_app_gamepad_button(app, button, (now >> i) & 1);
    }
    self.padButtons = now;
    if (g) {
        mcc_app_gamepad_stick(app, true, g.leftThumbstick.xAxis.value, g.leftThumbstick.yAxis.value);
        mcc_app_gamepad_stick(app, false, g.rightThumbstick.xAxis.value, g.rightThumbstick.yAxis.value);
    }
}

- (void)present:(NSArray<UTType *> *)types copy:(BOOL)copy kind:(PickKind)kind {
    self.picking = kind;
    UIDocumentPickerViewController *p = [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:types asCopy:copy];
    p.delegate = self;
    [self presentViewController:p animated:YES completion:nil];
}

- (void)pickJar {
    UTType *jar = [UTType typeWithFilenameExtension:@"jar"] ?: UTTypeData;
    [self present:@[ jar, UTTypeZIP, UTTypeData ] copy:YES kind:PickJar];
}

// Opened in place (not copied): game folders are often many gigabytes.
- (void)pickFolder {
    [self present:@[ UTTypeFolder ] copy:NO kind:PickFolder];
}

- (void)pickLayout {
    [self present:@[ UTTypeJSON ] copy:YES kind:PickLayout];
}

- (void)usePickedFolder:(NSURL *)url {
    if (![url startAccessingSecurityScopedResource]) {
        self.errorLabel.text = @"No access to that folder.";
        return;
    }
    NSError *error = nil;
    NSData *bookmark = [url bookmarkDataWithOptions:0 includingResourceValuesForKeys:nil relativeToURL:nil error:&error];
    if (!bookmark) {
        self.errorLabel.text = [NSString stringWithFormat:@"Can't remember that folder: %@", error.localizedDescription];
        [url stopAccessingSecurityScopedResource];
        return;
    }
    [NSUserDefaults.standardUserDefaults setObject:bookmark forKey:GameFolderKey];
    [self.gameFolder stopAccessingSecurityScopedResource];
    self.gameFolder = url;
    self.errorLabel.text = @"";
    [self refreshLauncher];
}

// A touch layout becomes controlmap/default.json, a gamepad mapping
// controlmap/gamepads/default.json; both are read before the game folder's.
- (void)importLayout:(NSURL *)src {
    NSData *data = [NSData dataWithContentsOfURL:src];
    NSString *text = data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
    if (!text) {
        self.errorLabel.text = @"Could not read that file.";
        return;
    }
    BOOL gamepad = [text containsString:@"mGameMappingList"];
    NSString *dir = [DocumentsDir() stringByAppendingPathComponent:gamepad ? @"controlmap/gamepads" : @"controlmap"];
    [NSFileManager.defaultManager createDirectoryAtPath:dir withIntermediateDirectories:YES attributes:nil error:nil];
    NSString *dst = [dir stringByAppendingPathComponent:@"default.json"];
    if ([data writeToFile:dst atomically:YES]) {
        self.errorLabel.text = @"";
        self.jarLabel.text = [NSString stringWithFormat:@"✓ Imported %@ as the %@", src.lastPathComponent,
                                                        gamepad ? @"gamepad mapping" : @"touch layout"];
    } else {
        self.errorLabel.text = @"Could not save the layout.";
    }
}

- (void)documentPicker:(UIDocumentPickerViewController *)picker didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    NSURL *src = urls.firstObject;
    if (!src) return;
    if (self.picking == PickFolder) {
        [self usePickedFolder:src];
        return;
    }
    if (self.picking == PickLayout) {
        [self importLayout:src];
        return;
    }
    NSString *name = src.lastPathComponent;
    if (![name.pathExtension.lowercaseString isEqualToString:@"jar"]) name = [name stringByAppendingPathExtension:@"jar"];
    NSURL *dst = [NSURL fileURLWithPath:[DocumentsDir() stringByAppendingPathComponent:name]];
    [NSFileManager.defaultManager removeItemAtURL:dst error:nil];
    NSError *error = nil;
    if (![NSFileManager.defaultManager copyItemAtURL:src toURL:dst error:&error]) {
        self.errorLabel.text = [NSString stringWithFormat:@"Import failed: %@", error.localizedDescription];
    }
    [self refreshLauncher];
}

@end

@interface AppDelegate : UIResponder <UIApplicationDelegate>
@property(nonatomic, strong) UIWindow *window;
@end

@implementation AppDelegate
- (BOOL)application:(UIApplication *)application didFinishLaunchingWithOptions:(NSDictionary *)options {
    self.window = [[UIWindow alloc] initWithFrame:UIScreen.mainScreen.bounds];
    self.window.rootViewController = [[RootViewController alloc] init];
    [self.window makeKeyAndVisible];
    return YES;
}
@end

int main(int argc, char *argv[]) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass([AppDelegate class]));
    }
}
