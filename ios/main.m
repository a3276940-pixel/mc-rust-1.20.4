// Thin iOS shell: a full-screen CAMetalLayer view driven by a display link. Touches and the
// keyboard are forwarded to the Rust app (crates/ffi/src/app.rs), which draws every screen.
// If no client jar is in Documents yet, a native screen offers to import one via Files.
// Built with plain clang in CI (no Xcode project); see ios/build-ipa.sh.

#import <QuartzCore/CAMetalLayer.h>
#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include "mcclient.h"

static NSString *DocumentsDir(void) {
    return NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
}

// ---- Metal view: hosts the Rust app, forwards input, acts as a text input client ----

@interface GameView : UIView <UIKeyInput>
@property(nonatomic, assign) McApp *app;
@end

@implementation GameView

+ (Class)layerClass {
    return [CAMetalLayer class];
}

- (CAMetalLayer *)metalLayer {
    return (CAMetalLayer *)self.layer;
}

- (CGSize)drawableSize {
    CGFloat s = self.window.screen.nativeScale ?: UIScreen.mainScreen.nativeScale;
    return CGSizeMake(self.bounds.size.width * s, self.bounds.size.height * s);
}

- (void)layoutSubviews {
    [super layoutSubviews];
    CGFloat s = self.window.screen.nativeScale ?: UIScreen.mainScreen.nativeScale;
    self.contentScaleFactor = s;
    CGSize d = [self drawableSize];
    self.metalLayer.drawableSize = d;
    if (self.app) mcc_app_resize(self.app, (uint32_t)d.width, (uint32_t)d.height);
}

- (void)sendTouches:(NSSet<UITouch *> *)touches phase:(int32_t)phase {
    if (!self.app) return;
    CGFloat s = self.contentScaleFactor;
    for (UITouch *t in touches) {
        CGPoint p = [t locationInView:self];
        mcc_app_touch(self.app, phase, (float)(p.x * s), (float)(p.y * s));
    }
}

- (void)touchesBegan:(NSSet<UITouch *> *)t withEvent:(UIEvent *)e { [self sendTouches:t phase:0]; }
- (void)touchesMoved:(NSSet<UITouch *> *)t withEvent:(UIEvent *)e { [self sendTouches:t phase:1]; }
- (void)touchesEnded:(NSSet<UITouch *> *)t withEvent:(UIEvent *)e { [self sendTouches:t phase:2]; }
- (void)touchesCancelled:(NSSet<UITouch *> *)t withEvent:(UIEvent *)e { [self sendTouches:t phase:3]; }

// UIKeyInput: the on-screen (or hardware) keyboard types into the focused Rust text field.
- (BOOL)canBecomeFirstResponder { return YES; }
- (BOOL)hasText { return YES; }
- (UITextAutocorrectionType)autocorrectionType { return UITextAutocorrectionTypeNo; }
- (UITextAutocapitalizationType)autocapitalizationType { return UITextAutocapitalizationTypeNone; }
- (UITextSpellCheckingType)spellCheckingType { return UITextSpellCheckingTypeNo; }

- (void)insertText:(NSString *)text {
    if (!self.app) return;
    if ([text isEqualToString:@"\n"]) {
        mcc_app_key(self.app, 1);
    } else if ([text isEqualToString:@"\t"]) {
        mcc_app_key(self.app, 3);
    } else {
        mcc_app_text(self.app, text.UTF8String);
    }
}

- (void)deleteBackward {
    if (self.app) mcc_app_key(self.app, 0);
}

// Hardware keyboard extras (Magic Keyboard etc.).
- (NSArray<UIKeyCommand *> *)keyCommands {
    UIKeyCommand *esc = [UIKeyCommand keyCommandWithInput:UIKeyInputEscape modifierFlags:0 action:@selector(onKey:)];
    UIKeyCommand *up = [UIKeyCommand keyCommandWithInput:UIKeyInputUpArrow modifierFlags:0 action:@selector(onKey:)];
    UIKeyCommand *down = [UIKeyCommand keyCommandWithInput:UIKeyInputDownArrow modifierFlags:0 action:@selector(onKey:)];
    UIKeyCommand *left = [UIKeyCommand keyCommandWithInput:UIKeyInputLeftArrow modifierFlags:0 action:@selector(onKey:)];
    UIKeyCommand *right = [UIKeyCommand keyCommandWithInput:UIKeyInputRightArrow modifierFlags:0 action:@selector(onKey:)];
    for (UIKeyCommand *c in @[ esc, up, down, left, right ]) c.wantsPriorityOverSystemBehavior = YES;
    return @[ esc, up, down, left, right ];
}

- (void)onKey:(UIKeyCommand *)cmd {
    if (!self.app) return;
    NSString *k = cmd.input;
    if ([k isEqualToString:UIKeyInputEscape]) mcc_app_key(self.app, 2);
    else if ([k isEqualToString:UIKeyInputUpArrow]) mcc_app_key(self.app, 4);
    else if ([k isEqualToString:UIKeyInputDownArrow]) mcc_app_key(self.app, 5);
    else if ([k isEqualToString:UIKeyInputLeftArrow]) mcc_app_key(self.app, 6);
    else if ([k isEqualToString:UIKeyInputRightArrow]) mcc_app_key(self.app, 7);
}

@end

// ---- Root controller: starts the app, or asks for the jar ----

@interface RootViewController : UIViewController <UIDocumentPickerDelegate>
@property(nonatomic, strong) GameView *gameView;
@property(nonatomic, strong) CADisplayLink *displayLink;
@property(nonatomic, strong) UIView *setupView;
@property(nonatomic, strong) UILabel *setupLabel;
@end

@implementation RootViewController

- (void)loadView {
    self.gameView = [[GameView alloc] initWithFrame:UIScreen.mainScreen.bounds];
    self.gameView.backgroundColor = UIColor.blackColor;
    self.gameView.multipleTouchEnabled = NO;
    self.view = self.gameView;
}

- (BOOL)prefersStatusBarHidden { return YES; }
- (BOOL)prefersHomeIndicatorAutoHidden { return YES; }

- (void)viewDidAppear:(BOOL)animated {
    [super viewDidAppear:animated];
    if (!self.gameView.app && !self.setupView) [self startApp];
}

- (void)startApp {
    [self.gameView layoutIfNeeded];
    CGSize d = [self.gameView drawableSize];
    char err[1024] = {0};
    McApp *app = mcc_app_create((__bridge void *)self.gameView.layer, (uint32_t)d.width, (uint32_t)d.height,
                                DocumentsDir().UTF8String, err, sizeof err);
    if (!app) {
        [self showSetup:[NSString stringWithUTF8String:err] ?: @"Could not start."];
        return;
    }
    [self.setupView removeFromSuperview];
    self.setupView = nil;
    self.gameView.app = app;
    self.displayLink = [CADisplayLink displayLinkWithTarget:self selector:@selector(tick)];
    self.displayLink.preferredFrameRateRange = CAFrameRateRangeMake(30, 60, 60);
    [self.displayLink addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
}

- (void)tick {
    McApp *app = self.gameView.app;
    if (!app) return;
    mcc_app_frame(app);
    // Show or hide the keyboard to follow text-field focus in the Rust UI.
    BOOL wants = mcc_app_wants_keyboard(app);
    if (wants && !self.gameView.isFirstResponder) [self.gameView becomeFirstResponder];
    if (!wants && self.gameView.isFirstResponder) [self.gameView resignFirstResponder];
}

- (void)showSetup:(NSString *)reason {
    if (!self.setupView) {
        UIView *v = [[UIView alloc] initWithFrame:self.view.bounds];
        v.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
        v.backgroundColor = [UIColor colorWithWhite:0.12 alpha:1];
        UILabel *l = [[UILabel alloc] init];
        l.numberOfLines = 0;
        l.textColor = UIColor.whiteColor;
        l.textAlignment = NSTextAlignmentCenter;
        l.translatesAutoresizingMaskIntoConstraints = NO;
        UIButton *b = [UIButton buttonWithType:UIButtonTypeSystem];
        [b setTitle:@"Import Minecraft 1.20.4 jar…" forState:UIControlStateNormal];
        b.titleLabel.font = [UIFont boldSystemFontOfSize:20];
        [b addTarget:self action:@selector(pickJar) forControlEvents:UIControlEventTouchUpInside];
        b.translatesAutoresizingMaskIntoConstraints = NO;
        [v addSubview:l];
        [v addSubview:b];
        [NSLayoutConstraint activateConstraints:@[
            [l.centerXAnchor constraintEqualToAnchor:v.centerXAnchor],
            [l.centerYAnchor constraintEqualToAnchor:v.centerYAnchor constant:-40],
            [l.widthAnchor constraintLessThanOrEqualToAnchor:v.widthAnchor multiplier:0.8],
            [b.centerXAnchor constraintEqualToAnchor:v.centerXAnchor],
            [b.topAnchor constraintEqualToAnchor:l.bottomAnchor constant:24],
        ]];
        [self.view addSubview:v];
        self.setupView = v;
        self.setupLabel = l;
    }
    self.setupLabel.text = [NSString stringWithFormat:
        @"mc-rs needs your own Minecraft 1.20.4 client jar (versions/1.20.4/1.20.4.jar from a PC "
        @"install). Nothing from Mojang ships with this app.\n\nYou can also copy it into Files › "
        @"On My iPad › mc-rs.\n\n%@", reason];
}

- (void)pickJar {
    UTType *jar = [UTType typeWithFilenameExtension:@"jar"] ?: UTTypeData;
    UIDocumentPickerViewController *p =
        [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[ jar, UTTypeZIP, UTTypeData ] asCopy:YES];
    p.delegate = self;
    [self presentViewController:p animated:YES completion:nil];
}

- (void)documentPicker:(UIDocumentPickerViewController *)picker didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    NSURL *src = urls.firstObject;
    if (!src) return;
    NSString *name = src.lastPathComponent;
    if (![name.pathExtension.lowercaseString isEqualToString:@"jar"]) name = [name stringByAppendingPathExtension:@"jar"];
    NSURL *dst = [NSURL fileURLWithPath:[DocumentsDir() stringByAppendingPathComponent:name]];
    [NSFileManager.defaultManager removeItemAtURL:dst error:nil];
    NSError *error = nil;
    if (![NSFileManager.defaultManager copyItemAtURL:src toURL:dst error:&error]) {
        [self showSetup:[NSString stringWithFormat:@"Import failed: %@", error.localizedDescription]];
        return;
    }
    [self startApp];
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
