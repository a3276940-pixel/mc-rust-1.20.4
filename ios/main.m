// Thin iOS shell for step 1: server address + name fields, Ping / Join buttons, and a log view
// fed by the Rust session. Rendering (step 3) will replace this view with a Metal surface.
// Built with plain clang in CI (no Xcode project); see ios/build-ipa.sh.

#import <UIKit/UIKit.h>
#include "mcclient.h"

@interface RootViewController : UIViewController <UITextFieldDelegate>
@property(nonatomic, strong) UITextField *hostField;
@property(nonatomic, strong) UITextField *nameField;
@property(nonatomic, strong) UIButton *pingButton;
@property(nonatomic, strong) UIButton *joinButton;
@property(nonatomic, strong) UITextView *logView;
@property(nonatomic, strong) NSTimer *pollTimer;
@property(nonatomic, assign) McSession *session;
@end

@implementation RootViewController

- (UITextField *)fieldWithPlaceholder:(NSString *)placeholder key:(NSString *)key fallback:(NSString *)fallback {
    UITextField *f = [[UITextField alloc] init];
    f.placeholder = placeholder;
    f.borderStyle = UITextBorderStyleRoundedRect;
    f.autocorrectionType = UITextAutocorrectionTypeNo;
    f.autocapitalizationType = UITextAutocapitalizationTypeNone;
    f.text = [[NSUserDefaults standardUserDefaults] stringForKey:key] ?: fallback;
    f.delegate = self;
    f.translatesAutoresizingMaskIntoConstraints = NO;
    return f;
}

- (UIButton *)buttonWithTitle:(NSString *)title action:(SEL)action {
    UIButton *b = [UIButton buttonWithType:UIButtonTypeSystem];
    [b setTitle:title forState:UIControlStateNormal];
    b.titleLabel.font = [UIFont boldSystemFontOfSize:18];
    [b addTarget:self action:action forControlEvents:UIControlEventTouchUpInside];
    b.translatesAutoresizingMaskIntoConstraints = NO;
    return b;
}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = [UIColor systemBackgroundColor];

    self.hostField = [self fieldWithPlaceholder:@"host[:port]" key:@"host" fallback:@"192.168.1.10:25565"];
    self.hostField.keyboardType = UIKeyboardTypeURL;
    self.nameField = [self fieldWithPlaceholder:@"username" key:@"name" fallback:@"iPadPlayer"];
    self.pingButton = [self buttonWithTitle:@"Ping" action:@selector(ping)];
    self.joinButton = [self buttonWithTitle:@"Join" action:@selector(toggleJoin)];

    self.logView = [[UITextView alloc] init];
    self.logView.editable = NO;
    self.logView.font = [UIFont monospacedSystemFontOfSize:12 weight:UIFontWeightRegular];
    self.logView.backgroundColor = [UIColor secondarySystemBackgroundColor];
    self.logView.translatesAutoresizingMaskIntoConstraints = NO;

    for (UIView *v in @[ self.hostField, self.nameField, self.pingButton, self.joinButton, self.logView ]) {
        [self.view addSubview:v];
    }
    UILayoutGuide *g = self.view.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [self.hostField.topAnchor constraintEqualToAnchor:g.topAnchor constant:16],
        [self.hostField.leadingAnchor constraintEqualToAnchor:g.leadingAnchor constant:16],
        [self.hostField.widthAnchor constraintEqualToAnchor:g.widthAnchor multiplier:0.45],
        [self.nameField.topAnchor constraintEqualToAnchor:self.hostField.topAnchor],
        [self.nameField.leadingAnchor constraintEqualToAnchor:self.hostField.trailingAnchor constant:8],
        [self.nameField.trailingAnchor constraintEqualToAnchor:self.pingButton.leadingAnchor constant:-12],
        [self.pingButton.centerYAnchor constraintEqualToAnchor:self.hostField.centerYAnchor],
        [self.pingButton.trailingAnchor constraintEqualToAnchor:self.joinButton.leadingAnchor constant:-12],
        [self.joinButton.centerYAnchor constraintEqualToAnchor:self.hostField.centerYAnchor],
        [self.joinButton.trailingAnchor constraintEqualToAnchor:g.trailingAnchor constant:-16],
        [self.logView.topAnchor constraintEqualToAnchor:self.hostField.bottomAnchor constant:12],
        [self.logView.leadingAnchor constraintEqualToAnchor:g.leadingAnchor constant:16],
        [self.logView.trailingAnchor constraintEqualToAnchor:g.trailingAnchor constant:-16],
        [self.logView.bottomAnchor constraintEqualToAnchor:g.bottomAnchor constant:-16],
    ]];
    [self appendLine:@"mc-rs step 1: protocol test client (offline mode, protocol 765 / 1.20.4)"];
}

- (BOOL)textFieldShouldReturn:(UITextField *)textField {
    [textField resignFirstResponder];
    return YES;
}

- (void)appendLine:(NSString *)line {
    NSString *text = [self.logView.text stringByAppendingFormat:@"%@\n", line];
    // Keep the view bounded.
    if (text.length > 200000) {
        text = [text substringFromIndex:text.length - 150000];
    }
    self.logView.text = text;
    [self.logView scrollRangeToVisible:NSMakeRange(text.length, 0)];
}

// Splits "host[:port]"; IPv6 literals as "[::1]:25565".
- (BOOL)parseHost:(NSString **)host port:(uint16_t *)port {
    NSString *s = [self.hostField.text stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceCharacterSet]];
    [[NSUserDefaults standardUserDefaults] setObject:s forKey:@"host"];
    [[NSUserDefaults standardUserDefaults] setObject:self.nameField.text forKey:@"name"];
    *port = 25565;
    if ([s hasPrefix:@"["]) {
        NSRange close = [s rangeOfString:@"]"];
        if (close.location == NSNotFound) return NO;
        *host = [s substringWithRange:NSMakeRange(1, close.location - 1)];
        NSString *rest = [s substringFromIndex:close.location + 1];
        if ([rest hasPrefix:@":"]) *port = (uint16_t)[[rest substringFromIndex:1] intValue];
        return YES;
    }
    NSArray<NSString *> *parts = [s componentsSeparatedByString:@":"];
    if (parts.count == 2) {
        *host = parts[0];
        *port = (uint16_t)[parts[1] intValue];
    } else {
        *host = s;
    }
    return (*host).length > 0 && *port != 0;
}

- (void)ping {
    NSString *host;
    uint16_t port;
    if (![self parseHost:&host port:&port]) {
        [self appendLine:@"invalid address"];
        return;
    }
    [self appendLine:[NSString stringWithFormat:@"pinging %@:%u ...", host, port]];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        char buf[1024];
        int32_t rc = mcc_status(host.UTF8String, port, buf, sizeof buf);
        NSString *msg = [NSString stringWithUTF8String:buf] ?: @"(invalid UTF-8)";
        dispatch_async(dispatch_get_main_queue(), ^{
            [self appendLine:[NSString stringWithFormat:@"%@ %@", rc == 0 ? @"status:" : @"ping failed:", msg]];
        });
    });
}

- (void)toggleJoin {
    if (self.session) {
        [self stopSession];
        return;
    }
    NSString *host;
    uint16_t port;
    if (![self parseHost:&host port:&port]) {
        [self appendLine:@"invalid address"];
        return;
    }
    self.session = mcc_session_start(host.UTF8String, port, self.nameField.text.UTF8String);
    if (!self.session) {
        [self appendLine:@"could not start session"];
        return;
    }
    [self.joinButton setTitle:@"Leave" forState:UIControlStateNormal];
    self.pollTimer = [NSTimer scheduledTimerWithTimeInterval:0.1
                                                      target:self
                                                    selector:@selector(poll)
                                                    userInfo:nil
                                                     repeats:YES];
}

- (void)poll {
    if (!self.session) return;
    char buf[2048];
    for (int i = 0; i < 200; i++) {
        int32_t n = mcc_session_poll(self.session, buf, sizeof buf);
        if (n == 0) return;
        if (n < 0) {
            [self stopSession];
            return;
        }
        [self appendLine:[NSString stringWithUTF8String:buf] ?: @"(invalid UTF-8)"];
    }
}

- (void)stopSession {
    [self.pollTimer invalidate];
    self.pollTimer = nil;
    if (self.session) {
        McSession *s = self.session;
        self.session = NULL;
        // Freeing joins the network thread; keep it off the main thread.
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
            mcc_session_free(s);
        });
    }
    [self.joinButton setTitle:@"Join" forState:UIControlStateNormal];
    [self appendLine:@"session closed"];
}

@end

@interface AppDelegate : UIResponder <UIApplicationDelegate>
@property(nonatomic, strong) UIWindow *window;
@end

@implementation AppDelegate
- (BOOL)application:(UIApplication *)application didFinishLaunchingWithOptions:(NSDictionary *)options {
    self.window = [[UIWindow alloc] initWithFrame:[UIScreen mainScreen].bounds];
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
