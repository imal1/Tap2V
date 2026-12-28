#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <ServiceManagement/ServiceManagement.h>
#import <ImageIO/ImageIO.h>
#import <Intents/Intents.h>
#import <QuartzCore/QuartzCore.h>
#import <Security/Security.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

// AppKit operations are confined to the main thread. Rust owns history, rules and all presentation state.
static NSPasteboard *board;
static NSStatusItem *status;
static NSMenu *menu;
static NSRunningApplication *target;
static __weak NSWindow *panel;
static NSMutableArray<NSString *> *events;
enum { TVGlobalKeyCount = 4 };
static EventHotKeyRef keys[TVGlobalKeyCount];
static BOOL pinned, testing, quietFocus, pasteDvorak;
static NSString *placement;
static NSInteger modalDepth;
static BOOL zh;
static NSTimeInterval lastShown;

extern void tap2v_wake(void);
static void emit(NSString *action) {
    if (!events)
        events = [NSMutableArray array];
    if (action.length && events.count < 256) {
        [events addObject:action];
        tap2v_wake();
    }
}
#import "ubiquity.h"
#import "writing.h"
void tv_set_monitoring(int32_t enabled) {
    if (!testing)
        emit(enabled ? @"resume-monitoring" : @"pause-monitoring");
}
static NSString *tr(NSString *cn, NSString *en) { return zh ? cn : en; }

@interface TVMenu : NSObject <NSDraggingSource>
@end
@implementation TVMenu
- (void)perform:(id)sender {
    emit([sender representedObject]);
}
- (void)toggle:(id)sender {
    NSEvent *event = NSApp.currentEvent;
    if (event.type == NSEventTypeRightMouseUp || (event.modifierFlags & NSEventModifierFlagControl)) {
        status.menu = menu;
        [status.button performClick:sender];
        status.menu = nil;
    } else
        emit(@"toggle");
}
- (NSDragOperation)draggingSession:(NSDraggingSession *)s
    sourceOperationMaskForDraggingContext:(NSDraggingContext)c {
    return NSDragOperationCopy;
}
@end
static TVMenu *handler;

static void remember(void) {
    NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (front && front.processIdentifier != getpid())
        target = front;
}
static void menuItem(NSString *name, NSString *action, NSString *key) {
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:name action:@selector(perform:) keyEquivalent:key];
    item.representedObject = action;
    item.target = handler;
    [menu addItem:item];
}
static void updateMenu(BOOL paused) {
    if (!status)
        return;
    status.button.image = [NSImage imageWithSystemSymbolName:paused ? @"pause.circle" : @"square.on.square"
                                    accessibilityDescription:@"Tap2V"];
    status.button.toolTip = paused ? tr(@"Tap2V · 已暂停", @"Tap2V · Paused") : @"Tap2V";
    menu = [NSMenu new];
    menuItem(tr(@"打开 Tap2V", @"Show Tap2V"), @"show", @"");
    menuItem(paused ? tr(@"恢复监控", @"Resume monitoring") : tr(@"暂停监控", @"Pause monitoring"), @"pause",
             @"");
    menuItem(tr(@"粘贴最近的纯文本", @"Paste latest as plain text"), @"plain", @"");
    menuItem(tr(@"清空系统剪贴板", @"Clear system clipboard"), @"clear", @"");
    [menu addItem:NSMenuItem.separatorItem];
    menuItem(tr(@"剪贴板查看器", @"Clipboard inspector"), @"inspector", @"");
    menuItem(tr(@"设置…", @"Settings…"), @"settings", @",");
    [menu addItem:NSMenuItem.separatorItem];
    menuItem(tr(@"退出 Tap2V", @"Quit Tap2V"), @"quit", @"q");
}
static OSStatus hotkey(EventHandlerCallRef next, EventRef event, void *ctx) {
    EventHotKeyID key = {0, 0};
    OSStatus result =
        GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof(key), NULL, &key);
    if (result != noErr || key.signature != 'Tp2V')
        return eventNotHandledErr;
    NSArray *actions = @[@"toggle", @"pause", @"plain", @"clear"];
    if (key.id < actions.count)
        emit(actions[key.id]);
    return noErr;
}
static BOOL bindKey(NSInteger action, NSString *combo) {
    if (action < 0 || action >= TVGlobalKeyCount)
        return NO;
    if (!combo.length) {
        if (keys[action])
            UnregisterEventHotKey(keys[action]);
        keys[action] = NULL;
        return YES;
    }
    NSDictionary *names = @{
        @"a" : @0,
        @"s" : @1,
        @"d" : @2,
        @"f" : @3,
        @"h" : @4,
        @"g" : @5,
        @"z" : @6,
        @"x" : @7,
        @"c" : @8,
        @"v" : @9,
        @"b" : @11,
        @"q" : @12,
        @"w" : @13,
        @"e" : @14,
        @"r" : @15,
        @"y" : @16,
        @"t" : @17,
        @"1" : @18,
        @"2" : @19,
        @"3" : @20,
        @"4" : @21,
        @"6" : @22,
        @"5" : @23,
        @"9" : @25,
        @"7" : @26,
        @"8" : @28,
        @"0" : @29,
        @"o" : @31,
        @"u" : @32,
        @"i" : @34,
        @"p" : @35,
        @"l" : @37,
        @"j" : @38,
        @"k" : @40,
        @"n" : @45,
        @"m" : @46,
        @"space" : @49,
        @"return" : @36,
        @"tab" : @48,
        @"delete" : @51,
        @"backspace" : @51,
        @"f1" : @122,
        @"f2" : @120,
        @"f3" : @99,
        @"f4" : @118,
        @"f5" : @96,
        @"f6" : @97,
        @"f7" : @98,
        @"f8" : @100,
        @"f9" : @101,
        @"f10" : @109,
        @"f11" : @103,
        @"f12" : @111
    };
    NSArray *parts = [[combo.lowercaseString stringByReplacingOccurrencesOfString:@"+" withString:@"-"]
        componentsSeparatedByString:@"-"];
    NSNumber *code = names[parts.lastObject];
    if (!code)
        return NO;
    UInt32 flags = 0;
    for (NSUInteger i = 0; i + 1 < parts.count; i++) {
        NSString *p = parts[i];
        if ([p isEqual:@"cmd"] || [p isEqual:@"command"])
            flags |= cmdKey;
        else if ([p isEqual:@"ctrl"] || [p isEqual:@"control"])
            flags |= controlKey;
        else if ([p isEqual:@"alt"] || [p isEqual:@"option"])
            flags |= optionKey;
        else if ([p isEqual:@"shift"])
            flags |= shiftKey;
        else
            return NO;
    }
    if (!flags && code.intValue < 90)
        return NO;
    EventHotKeyRef candidate = NULL;
    EventHotKeyID idKey = {'Tp2V', (UInt32)action};
    if (RegisterEventHotKey(code.unsignedIntValue, flags, idKey, GetApplicationEventTarget(), 0,
                            &candidate) != noErr)
        return NO;
    if (keys[action])
        UnregisterEventHotKey(keys[action]);
    keys[action] = candidate;
    return YES;
}
static NSWindow *findPanel(void) {
    if (panel)
        return panel;
    for (NSWindow *w in NSApp.windows) {
        if ([w.title isEqual:@"Tap2V"] || [NSStringFromClass(w.class) containsString:@"GPUIPanel"]) {
            panel = w;
            break;
        }
    }
    if (!panel)
        panel = NSApp.keyWindow;
    return panel;
}
static NSRect panelFrame(NSString *mode, NSRect frame, NSRect area, NSPoint mouse, NSRect menuFrame) {
    if (NSWidth(area) <= 12 || NSHeight(area) <= 12)
        return frame;
    frame.size.width = MIN(frame.size.width, NSWidth(area) - 12);
    frame.size.height = MIN(frame.size.height, NSHeight(area) - 12);
    if ([mode isEqual:@"cursor"]) {
        frame.origin = NSMakePoint(mouse.x - 32, mouse.y - NSHeight(frame) - 10);
        if (frame.origin.y < NSMinY(area) && mouse.y + NSHeight(frame) < NSMaxY(area))
            frame.origin.y = mouse.y + 8;
    } else if ([mode isEqual:@"menu"] && !NSIsEmptyRect(menuFrame)) {
        frame.origin =
            NSMakePoint(NSMidX(menuFrame) - NSWidth(frame) / 2, NSMaxY(area) - NSHeight(frame) - 6);
    } else if ([mode isEqual:@"center"] || !NSIntersectsRect(frame, area)) {
        frame.origin = NSMakePoint(NSMidX(area) - NSWidth(frame) / 2, NSMidY(area) - NSHeight(frame) / 2);
    }
    frame.origin.x = MAX(NSMinX(area) + 6, MIN(frame.origin.x, NSMaxX(area) - NSWidth(frame) - 6));
    frame.origin.y = MAX(NSMinY(area) + 6, MIN(frame.origin.y, NSMaxY(area) - NSHeight(frame) - 6));
    return frame;
}
static void placeWindow(void) {
    NSWindow *w = findPanel();
    NSPoint mouse = NSEvent.mouseLocation;
    NSScreen *screen = w.screen ?: NSScreen.mainScreen;
    if ([placement isEqual:@"cursor"] || [placement isEqual:@"center"]) {
        for (NSScreen *s in NSScreen.screens)
            if (NSPointInRect(mouse, s.frame)) {
                screen = s;
                break;
            }
    }
    if ([placement isEqual:@"menu"] && status.visible && status.button.window.screen)
        screen = status.button.window.screen;
    NSRect menuFrame = status && status.visible ? status.button.window.frame : NSZeroRect;
    NSRect frame = panelFrame(placement, w.frame, screen.visibleFrame, mouse, menuFrame);
    if (!NSEqualRects(w.frame, frame))
        [w setFrame:frame display:NO];
}
static void showWindow(void) {
    remember();
    NSWindow *w = findPanel();
    placeWindow();
    w.level = pinned ? NSFloatingWindowLevel + 1 : NSFloatingWindowLevel;
    lastShown = NSProcessInfo.processInfo.systemUptime;
    if (!w.isKeyWindow || !w.isVisible) {
        [w makeKeyAndOrderFront:nil];
        [w orderFrontRegardless];
    }
}
static void hideWindow(void) {
    stopSpeech();
    [findPanel() orderOut:nil];
}
static CAMetalLayer *captureLayer(void) {
    NSWindow *window = panel;
    if (!window.visible || window.miniaturized || window.inLiveResize)
        return nil;
    for (NSView *view in window.contentView.subviews) {
        if ([view.layer isKindOfClass:CAMetalLayer.class]) {
            CAMetalLayer *layer = (CAMetalLayer *)view.layer;
            if (!layer.displaySyncEnabled)
                return layer;
        }
    }
    return nil;
}
// A just-ordered window already has a display request. Likewise a burst of
// receipts can arrive faster than the display can recycle Metal drawables.
// Leave those paints on GPUI's normal display link. Never sleep the UI thread.
static BOOL canPresentCapture(NSTimeInterval now, NSTimeInterval shown, NSTimeInterval last,
                              NSInteger fps, NSWindowOcclusionState state) {
    if (!(state & NSWindowOcclusionStateVisible) || now - shown < 0.1)
        return NO;
    return now - last >= 1.0 / (fps > 0 ? fps : 60);
}
// A clipboard update has no keyboard event to drive an early GPUI draw.
// Coalesce receipts and return to the main queue before asking GPUI to paint.
// AppKit can hide the window or enter live resize between those two steps.
static BOOL requestCaptureFrame(void) {
    static BOOL queued;
    if (!captureLayer())
        return NO;
    if (!queued) {
        queued = YES;
        dispatch_async(dispatch_get_main_queue(), ^{
          static NSTimeInterval lastCommit;
          queued = NO;
          CAMetalLayer *layer = captureLayer();
          NSScreen *screen = panel.screen;
          if (!layer || !screen ||
              !canPresentCapture(NSProcessInfo.processInfo.systemUptime, lastShown, lastCommit,
                                 screen.maximumFramesPerSecond, panel.occlusionState))
              return;
          [CATransaction begin];
          [CATransaction setDisableActions:YES];
          [layer setNeedsDisplay];
          [layer displayIfNeeded];
          [CATransaction commit];
          [CATransaction flush];
          lastCommit = NSProcessInfo.processInfo.systemUptime;
        });
    }
    return YES;
}
static void configure(NSDictionary *args) {
    zh = [args[@"zh"] boolValue];
    quietFocus = [args[@"quietFocus"] boolValue];
    pasteDvorak = [args[@"dvorak"] boolValue];
    pinned = [args[@"pinned"] boolValue];
    placement = args[@"placement"] ?: @"remember";
    if (testing && !board)
        board = [NSPasteboard pasteboardWithUniqueName];
    if (!board)
        board = NSPasteboard.generalPasteboard;
    if (!events)
        events = [NSMutableArray array];
    NSWindow *w = findPanel();
    if (!handler) {
        handler = [TVMenu new];
        w.title = @"Tap2V";
        w.titleVisibility = NSWindowTitleHidden;
        w.titlebarAppearsTransparent = YES;
        w.movableByWindowBackground = NO;
        w.hasShadow = YES;
        w.opaque = NO;
        w.backgroundColor = NSColor.clearColor;
        w.contentView.wantsLayer = YES;
        w.contentView.layer.cornerRadius = 18;
        w.contentView.layer.masksToBounds = YES;
        w.collectionBehavior =
            NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
        if (!testing) {
            watchUbiquity();
            [w setFrameAutosaveName:@"Tap2V.Primary"];
            [w setFrameUsingName:@"Tap2V.Primary"];
            status = [NSStatusBar.systemStatusBar statusItemWithLength:NSSquareStatusItemLength];
            status.button.target = handler;
            status.button.action = @selector(toggle:);
            [status.button sendActionOn:NSEventMaskLeftMouseUp | NSEventMaskRightMouseUp];
        }
        EventTypeSpec keyEvent = {kEventClassKeyboard, kEventHotKeyPressed};
        InstallEventHandler(GetApplicationEventTarget(), hotkey, 1, &keyEvent, NULL, NULL);
        [NSNotificationCenter.defaultCenter
            addObserverForName:NSWindowDidResignKeyNotification
                        object:w
                         queue:NSOperationQueue.mainQueue
                    usingBlock:^(NSNotification *n) {
                        if (!pinned && !testing && !modalDepth && panel.visible && !panel.attachedSheet &&
                            NSProcessInfo.processInfo.systemUptime - lastShown > 0.1)
                            emit(@"blur");
                    }];
        [NSNotificationCenter.defaultCenter
            addObserverForName:NSApplicationDidChangeScreenParametersNotification
                        object:nil
                         queue:NSOperationQueue.mainQueue
                    usingBlock:^(NSNotification *n) {
                        if (panel.visible)
                            placeWindow();
                    }];
    }
    if (status)
        status.visible = !args[@"status"] || [args[@"status"] boolValue];
    updateMenu([args[@"paused"] boolValue]);
    w.level = pinned ? NSFloatingWindowLevel + 1 : NSFloatingWindowLevel;
    NSString *theme = args[@"theme"];
    w.appearance = [theme isEqual:@"dark"]    ? [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua]
                   : [theme isEqual:@"light"] ? [NSAppearance appearanceNamed:NSAppearanceNameAqua]
                                              : nil;
}

static NSDictionary *header(NSPasteboard *input) {
    NSRunningApplication *app = NSWorkspace.sharedWorkspace.frontmostApplication;
    return @{
        @"source" : app.bundleIdentifier ?: @"",
        @"app" : app.localizedName ?: @"",
        @"generation" : @(input.changeCount),
        @"types" : input.types ?: @[]
    };
}
static NSString *htmlText(NSString *s) {
    if (!s.length)
        return @"";
    // Never create a browser or retrieve web resources to derive a plain-text fallback.
    for (NSArray *pair in @[
             @[ @"(?is)<(script|style|head)[^>]*>.*?</\\1>", @"" ],
             @[ @"(?i)<(?:br\\s*/?|/p|/div|/li|/tr)>", @"\n" ], @[ @"<[^>]+>", @"" ]
         ]) {
        s = [s stringByReplacingOccurrencesOfString:pair[0]
                                         withString:pair[1]
                                            options:NSRegularExpressionSearch
                                              range:NSMakeRange(0, s.length)];
    }
    for (NSArray *pair in @[
             @[ @"&nbsp;", @" " ], @[ @"&lt;", @"<" ], @[ @"&gt;", @">" ], @[ @"&quot;", @"\"" ],
             @[ @"&#39;", @"'" ], @[ @"&amp;", @"&" ]
         ])
        s = [s stringByReplacingOccurrencesOfString:pair[0] withString:pair[1]];
    return [s stringByTrimmingCharactersInSet:NSCharacterSet.newlineCharacterSet];
}
static NSString *pageTitle(NSData *data) {
    // A byte range can end inside a UTF-8 character after a complete title.
    // Only decode through the last tag so that tail cannot force Latin-1.
    const uint8_t *bytes = data.bytes;
    NSUInteger length = data.length;
    while (length && bytes[length - 1] != '>')
        --length;
    if (!length)
        return nil;
    NSString *html = [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
    if (!html)
        html = [[NSString alloc] initWithBytes:bytes length:length encoding:NSISOLatin1StringEncoding];
    NSRegularExpression *regex =
        [NSRegularExpression regularExpressionWithPattern:@"(?is)<title(?:\\s[^>]*)?>(.*?)</title\\s*>"
                                                  options:0
                                                    error:nil];
    NSTextCheckingResult *match = [regex firstMatchInString:html options:0 range:NSMakeRange(0, html.length)];
    if (!match)
        return nil;
    NSString *s = htmlText([html substringWithRange:[match rangeAtIndex:1]]);
    s = [[s stringByReplacingOccurrencesOfString:@"\\s+"
                                      withString:@" "
                                         options:NSRegularExpressionSearch
                                           range:NSMakeRange(0, s.length)]
        stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    if (!s.length || s.length > 1024)
        return nil;
    return s;
}

// No cookies, shared cache, credentials or redirects. The option is off by default.
@interface TitleRequest : NSObject <NSURLSessionDataDelegate>
@property(nonatomic, copy) NSString *identifier;
@property(nonatomic, copy) NSString *link;
@property(nonatomic, strong) NSMutableData *buffer;
@end
static NSMutableSet<NSURLSession *> *titleSessions;
@implementation TitleRequest
- (void)URLSession:(NSURLSession *)session
                          task:(NSURLSessionTask *)task
    willPerformHTTPRedirection:(NSHTTPURLResponse *)response
                    newRequest:(NSURLRequest *)request
             completionHandler:(void (^)(NSURLRequest *))completionHandler {
    completionHandler(nil);
}
- (void)URLSession:(NSURLSession *)session
              dataTask:(NSURLSessionDataTask *)task
    didReceiveResponse:(NSURLResponse *)response
     completionHandler:(void (^)(NSURLSessionResponseDisposition))finish {
    NSInteger code = [(NSHTTPURLResponse *)response statusCode];
    BOOL html =
        [response.MIMEType isEqual:@"text/html"] || [response.MIMEType isEqual:@"application/xhtml+xml"];
    finish(html && (code == 200 || code == 206) ? NSURLSessionResponseAllow : NSURLSessionResponseCancel);
}
- (void)URLSession:(NSURLSession *)session
          dataTask:(NSURLSessionDataTask *)task
    didReceiveData:(NSData *)data {
    NSUInteger n = MIN(65536 - self.buffer.length, data.length);
    [self.buffer appendBytes:data.bytes length:n];
    if (self.buffer.length >= 65536)
        [task cancel];
}
- (void)URLSession:(NSURLSession *)session
                    task:(NSURLSessionTask *)task
    didCompleteWithError:(NSError *)error {
    [titleSessions removeObject:session];
    [session finishTasksAndInvalidate];
    NSString *title = pageTitle(self.buffer);
    if (!title)
        return;
    NSData *data = [NSJSONSerialization dataWithJSONObject:@[ self.identifier, self.link, title ]
                                                   options:0
                                                     error:nil];
    if (data)
        emit([@"title:" stringByAppendingString:[[NSString alloc] initWithData:data
                                                                      encoding:NSUTF8StringEncoding]]);
}
@end
static BOOL permittedTitleURL(NSURL *url) {
    NSString *host = url.host.lowercaseString;
    if (![url.scheme.lowercaseString isEqual:@"https"] || url.user.length || url.password.length ||
        url.query.length || (url.port && url.port.intValue != 443) || ![host containsString:@"."] ||
        [host containsString:@":"] || [host hasSuffix:@".local"] || [host hasSuffix:@".localhost"] ||
        [host hasSuffix:@".internal"] || [host hasSuffix:@".lan"])
        return NO;
    NSString *tld = [host componentsSeparatedByString:@"."].lastObject;
    return tld.length >= 2 &&
           [tld rangeOfCharacterFromSet:NSCharacterSet.letterCharacterSet].location != NSNotFound;
}
static BOOL fetchTitle(NSDictionary *args) {
    if (testing || titleSessions.count >= 4)
        return NO;
    NSString *value = args[@"link"];
    if (!value.length || value.length > 4096)
        return NO;
    NSURL *url = [NSURL URLWithString:value];
    if (!permittedTitleURL(url))
        return NO;
    TitleRequest *request = [TitleRequest new];
    request.identifier = args[@"id"];
    request.link = value;
    request.buffer = [NSMutableData data];
    NSURLSessionConfiguration *config = NSURLSessionConfiguration.ephemeralSessionConfiguration;
    config.HTTPShouldSetCookies = NO;
    config.URLCredentialStorage = nil;
    config.URLCache = nil;
    config.timeoutIntervalForRequest = 6;
    config.timeoutIntervalForResource = 10;
    NSURLSession *session = [NSURLSession sessionWithConfiguration:config
                                                          delegate:request
                                                     delegateQueue:NSOperationQueue.mainQueue];
    if (!titleSessions)
        titleSessions = [NSMutableSet set];
    [titleSessions addObject:session];
    NSMutableURLRequest *r = [NSMutableURLRequest requestWithURL:url];
    [r setValue:@"bytes=0-65535" forHTTPHeaderField:@"Range"];
    [r setValue:@"text/html, application/xhtml+xml" forHTTPHeaderField:@"Accept"];
    [[session dataTaskWithRequest:r] resume];
    return YES;
}
static NSDictionary *capture(NSPasteboard *input, NSDictionary *args) {
    NSInteger version = [args[@"generation"] integerValue];
    if (input.changeCount != version || !input.pasteboardItems.count)
        return nil;
    NSMutableDictionary *result = [header(input) mutableCopy];
    NSMutableArray *items = [NSMutableArray array];
    NSUInteger used = 0, max = [args[@"max"] unsignedIntegerValue];
    if (!max || max > 134217728)
        max = 134217728;
    for (NSPasteboardItem *item in input.pasteboardItems) {
        NSMutableArray *formats = [NSMutableArray array], *files = [NSMutableArray array];
        NSString *url = [item stringForType:NSPasteboardTypeFileURL];
        if (url.length) {
            NSURL *u = [NSURL URLWithString:url];
            if (u.fileURL && u.path)
                [files addObject:u.path];
        }
        NSString *text=[item stringForType:NSPasteboardTypeString]?:[item stringForType:NSPasteboardTypeURL]?:@"";
        used += [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
        if (used > max)
            return nil;
        for (NSString *type in item.types) {
            if ([type isEqual:NSPasteboardTypeString] && text.length)
                continue;
            if ([type isEqual:@"org.nspasteboard.source"]) {
                // The frontmost application was checked before materialising the
                // pasteboard. Rust checks this declared source again before storage.
                NSString *source = [item stringForType:type];
                if (source.length > 2 && source.length <= 255 && [source containsString:@"."] &&
                    [source rangeOfString:@"[^A-Za-z0-9.\\-]" options:NSRegularExpressionSearch].location ==
                        NSNotFound) {
                    result[@"source"] = source;
                    NSRunningApplication *app =
                        [NSRunningApplication runningApplicationsWithBundleIdentifier:source].firstObject;
                    if (app.localizedName)
                        result[@"app"] = app.localizedName;
                }
                continue;
            }
            if ([type isEqual:@"com.apple.is-remote-clipboard"]) {
                // Retain only the presence flag for future filtering.
                [formats addObject:@{@"uti" : type, @"data" : @"AQ=="}];
                continue;
            }
            NSData *d = [item dataForType:type];
            if (!d.length)
                continue;
            used += d.length;
            if (used > max)
                return nil;
            if (!text.length && [type isEqual:NSPasteboardTypeRTF])
                text = [[NSAttributedString alloc] initWithRTF:d documentAttributes:nil].string ?: @"";
            if (!text.length && [type isEqual:NSPasteboardTypeHTML])
                text = htmlText([[NSString alloc] initWithData:d encoding:NSUTF8StringEncoding]);
            if (!text.length && [type isEqual:@"com.apple.webarchive"]) {
                id plist = [NSPropertyListSerialization propertyListWithData:d
                                                                     options:0
                                                                      format:nil
                                                                       error:nil];
                if ([plist isKindOfClass:NSDictionary.class]) {
                    id main = plist[@"WebMainResource"];
                    NSData *html = [main isKindOfClass:NSDictionary.class] ? main[@"WebResourceData"] : nil;
                    if ([html isKindOfClass:NSData.class])
                        text = htmlText([[NSString alloc] initWithData:html encoding:NSUTF8StringEncoding]);
                }
            }
            [formats addObject:@{@"uti" : type, @"data" : [d base64EncodedStringWithOptions:0]}];
        }
        if (text.length || files.count || formats.count)
            [items addObject:@{@"text" : text, @"files" : files, @"formats" : formats}];
    }
    if (input.changeCount != version || !items.count)
        return nil;
    result[@"items"] = items;
    return result;
}
#import "inspector.h"
static NSArray *writers(NSDictionary *clip) {
    NSMutableArray *objects = [NSMutableArray array];
    for (NSDictionary *item in clip[@"items"]) {
        NSPasteboardItem *entry = [NSPasteboardItem new];
        for (NSDictionary *f in item[@"formats"]) {
            NSData *data = [[NSData alloc] initWithBase64EncodedString:f[@"data"] options:0];
            if ([f[@"uti"] isEqual:@"com.apple.is-remote-clipboard"] ||
                [f[@"uti"] isEqual:@"org.nspasteboard.source"])
                continue;
            if (data)
                [entry setData:data forType:f[@"uti"]];
        }
        if ([item[@"text"] length])
            [entry setString:item[@"text"] forType:NSPasteboardTypeString];
        NSArray *paths = item[@"files"];
        if (paths.count && ![entry.types containsObject:NSPasteboardTypeFileURL])
            [entry setString:[NSURL fileURLWithPath:paths.firstObject].absoluteString
                     forType:NSPasteboardTypeFileURL];
        if (entry.types.count)
            [objects addObject:entry];
        for (NSUInteger n = 1; n < paths.count; n++)
            [objects addObject:[NSURL fileURLWithPath:paths[n]]];
    }
    return objects;
}
// Command may switch a Dvorak layout back to QWERTY. Inspect the shortcut
// mapping itself without changing the selected system input source.
static BOOL dvorakPasteKey(TISInputSourceRef source) {
    if (!source)
        return NO;
    CFDataRef data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
    if (!data || CFDataGetLength(data) < (CFIndex)sizeof(UCKeyboardLayout))
        return NO;
    UInt32 state = 0;
    UniChar chars[4];
    UniCharCount count = 0;
    OSStatus status = UCKeyTranslate((const UCKeyboardLayout *)CFDataGetBytePtr(data), kVK_ANSI_Period,
                                     kUCKeyActionDown, cmdKey >> 8, LMGetKbdType(),
                                     kUCKeyTranslateNoDeadKeysMask, &state, 4, &count, chars);
    return status == noErr && count == 1 && (chars[0] == 'v' || chars[0] == 'V');
}
// macOS 27.3 can report the old process-wide check as true even when only
// a different destination is allowed. Only a live target check gates a paste.
static NSDictionary *pasteAccessOptions(NSString *bundle, BOOL prompt) {
    NSMutableDictionary *options = [@{(__bridge id)kAXTrustedCheckOptionPrompt : @(prompt)} mutableCopy];
#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 270300
    if (@available(macOS 27.3, *)) {
        options[(__bridge id)kAXTrustedCheckOptionTargetBundleIdentifier] =
            bundle.length ? bundle : (__bridge id)kAXTrustedCheckTargetAllApplications;
    }
#endif
    return options;
}
static BOOL granularAccess(void) {
#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 270300
    if (@available(macOS 27.3, *))
        return YES;
#endif
    return NO;
}
static BOOL pasteAccess(NSString *bundle, BOOL prompt) {
    if (testing)
        return NO;
    return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)pasteAccessOptions(bundle, prompt));
}
static BOOL allowedDestination(NSRunningApplication *app) {
    // An unbundled process needs an all-applications grant.
    return app && !app.terminated && pasteAccess(app.bundleIdentifier, NO);
}
static BOOL matchingBundle(NSString *selected, NSString *current) {
    return selected.length && current.length && [selected isEqualToString:current];
}
static void showAccessSettings(void) {
    [NSWorkspace.sharedWorkspace
        openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?"
                                     @"Privacy_Accessibility"]];
}
static NSDictionary *accessScope(void) {
    BOOL scoped = granularAccess();
    BOOL full = pasteAccess(nil, NO);
    BOOL limited = !testing && scoped && !full && AXIsProcessTrusted();
    NSRunningApplication *app = !testing && scoped && !full && !target.terminated ? target : nil;
    NSString *bundle = app.bundleIdentifier ?: @"";
    return @{
        @"scoped" : @(scoped), @"full" : @(full), @"limited" : @(limited),
        @"bundle" : bundle, @"name" : app.localizedName ?: bundle,
        @"allowed" : (bundle.length && pasteAccess(bundle, NO)) ? @YES : @NO
    };
}
static BOOL preparePasteEvents(NSRunningApplication *app) {
    CGEventSourceRef src = CGEventSourceCreate(kCGEventSourceStatePrivate);
    if (!src)
        return NO;
    CGKeyCode pasteKey = pasteDvorak ? kVK_ANSI_Period : kVK_ANSI_V;
    CGEventRef down = CGEventCreateKeyboardEvent(src, pasteKey, true);
    CGEventRef up = CGEventCreateKeyboardEvent(src, pasteKey, false);
    if (!down || !up) {
        if (down)
            CFRelease(down);
        if (up)
            CFRelease(up);
        CFRelease(src);
        return NO;
    }
    CGEventSetFlags(down, kCGEventFlagMaskCommand);
    CGEventSetFlags(up, kCGEventFlagMaskCommand);
    if (!testing && app) {
        CGEventPostToPid(app.processIdentifier, down);
        CGEventPostToPid(app.processIdentifier, up);
    }
    CFRelease(up);
    CFRelease(down);
    CFRelease(src);
    return YES;
}
static BOOL isCurrentPaste(NSInteger generation) {
    return generation >= 0 && board && board.changeCount == generation;
}
static BOOL postPaste(NSRunningApplication *app, NSInteger generation) {
    if (!isCurrentPaste(generation) || !allowedDestination(app))
        return NO;
    if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != app.processIdentifier)
        return NO;
    if (!preparePasteEvents(app))
        return NO;
    emit([NSString stringWithFormat:@"paste-posted:%ld", (long)generation]);
    return YES;
}
typedef NS_ENUM(NSInteger, PasteDecision) { PasteCancel, PasteWait, PasteDeliver };
static PasteDecision pasteDecision(NSInteger generation, pid_t expected, pid_t front,
                                   CFTimeInterval remaining) {
    if (expected <= 0 || remaining <= 0 || !isCurrentPaste(generation))
        return PasteCancel;
    if (front == expected)
        return PasteDeliver;
    // An activation can briefly leave no process in front. Never retarget an
    // already requested paste to an unrelated app, or fight a later selection.
    return front <= 0 || front == getpid() ? PasteWait : PasteCancel;
}
static PasteDecision activationState(NSRunningApplication *saved, NSInteger generation,
                                     CFTimeInterval deadline) {
    if (saved.terminated || saved != target)
        return PasteCancel;
    pid_t front = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    return pasteDecision(generation, saved.processIdentifier, front, deadline - CACurrentMediaTime());
}
static void pasteAfterActivation(NSRunningApplication *saved, NSInteger generation, CFTimeInterval deadline) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        PasteDecision state = activationState(saved, generation, deadline);
        if (state == PasteWait) {
            pasteAfterActivation(saved, generation, deadline);
        } else if (state != PasteDeliver || !postPaste(saved, generation)) {
            emit([NSString stringWithFormat:@"paste-cancelled:%ld", (long)generation]);
        }
    });
}
static BOOL paste(NSInteger generation) {
    if (testing || !isCurrentPaste(generation) || !allowedDestination(target))
        return NO;
    CFTimeInterval deadline = CACurrentMediaTime() + 0.024;
    NSRunningApplication *saved = target;
    if (!pinned)
        hideWindow();
    PasteDecision state = activationState(saved, generation, deadline);
    if (state == PasteDeliver)
        return postPaste(saved, generation);
    if (state == PasteCancel || ![saved activateWithOptions:NSApplicationActivateIgnoringOtherApps])
        return NO;
    pasteAfterActivation(saved, generation, deadline);
    return YES;
}

static NSData *imageBytes(NSDictionary *clip) {
    for (NSDictionary *item in clip[@"items"]) {
        for (NSDictionary *f in item[@"formats"]) {
            NSString *type = f[@"uti"];
            if ([type hasPrefix:@"public."] || [type hasPrefix:@"com."] || [type hasPrefix:@"image/"]) {
                NSData *d = [[NSData alloc] initWithBase64EncodedString:f[@"data"] options:0];
                CGImageSourceRef src = CGImageSourceCreateWithData((__bridge CFDataRef)d, NULL);
                if (src) {
                    CFRelease(src);
                    return d;
                }
            }
        }
    }
    return nil;
}
#import "markup.h"
static NSData *editImage(NSDictionary *args) {
    NSData *input = imageBytes(args[@"clip"]);
    if (!input)
        return nil;
    CGImageSourceRef src = CGImageSourceCreateWithData((__bridge CFDataRef)input, NULL);
    if (!src)
        return nil;
    NSUInteger max = [args[@"max"] unsignedIntegerValue];
    NSDictionary *opts = @{
        (__bridge id)kCGImageSourceCreateThumbnailFromImageAlways : @YES,
        (__bridge id)kCGImageSourceCreateThumbnailWithTransform : @YES,
        (__bridge id)kCGImageSourceThumbnailMaxPixelSize : @(max ?: 8192)
    };
    CGImageRef image = CGImageSourceCreateThumbnailAtIndex(src, 0, (__bridge CFDictionaryRef)opts);
    CFRelease(src);
    if (!image)
        return nil;
    CGFloat width = CGImageGetWidth(image), height = CGImageGetHeight(image);
    NSArray *r = args[@"crop"];
    if (r.count == 4) {
        CGRect rect = CGRectIntersection(
            CGRectMake(0, 0, width, height),
            CGRectIntegral(CGRectMake([r[0] doubleValue] * width / 100, [r[1] doubleValue] * height / 100,
                                      [r[2] doubleValue] * width / 100, [r[3] doubleValue] * height / 100)));
        if (CGRectIsEmpty(rect)) {
            CGImageRelease(image);
            return nil;
        }
        CGImageRef part = CGImageCreateWithImageInRect(image, rect);
        CGImageRelease(image);
        image = part;
        if (!part)
            return nil;
    }
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithCGImage:image];
    NSString *label = args[@"label"];
    if (label.length || [args[@"marks"] count]) {
        CGSize sz = CGSizeMake(rep.pixelsWide, rep.pixelsHigh);
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef bitmap = CGBitmapContextCreate(NULL, rep.pixelsWide, rep.pixelsHigh, 8, 0, space,
                                                    (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (!bitmap) {
            CGImageRelease(image);
            return nil;
        }
        [NSGraphicsContext saveGraphicsState];
        [NSGraphicsContext setCurrentContext:[NSGraphicsContext graphicsContextWithCGContext:bitmap
                                                                                     flipped:NO]];
        CGContextDrawImage(bitmap, CGRectMake(0, 0, sz.width, sz.height), image);
        fillMarks(bitmap, sz, args[@"marks"], NO);
        CGFloat fontSize = MAX(12, MIN(sz.width, sz.height) * 0.055);
        NSDictionary *attrs = @{
            NSFontAttributeName : [NSFont boldSystemFontOfSize:fontSize],
            NSForegroundColorAttributeName : NSColor.whiteColor,
            NSBackgroundColorAttributeName : [NSColor.blackColor colorWithAlphaComponent:0.68]
        };
        [label drawInRect:NSMakeRect(sz.width * 0.04, sz.height * 0.04, sz.width * 0.92, fontSize * 2.6)
            withAttributes:attrs];
        [NSGraphicsContext restoreGraphicsState];
        CGImageRef result = CGBitmapContextCreateImage(bitmap);
        CGContextRelease(bitmap);
        if (!result) {
            CGImageRelease(image);
            return nil;
        }
        rep = [[NSBitmapImageRep alloc] initWithCGImage:result];
        CGImageRelease(result);
    }
    CGImageRelease(image);
    return [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
}
#import "preview.h"
static id invoke(NSString *op, NSDictionary *args) {
    if ([op isEqual:@"draft-check"])
        return @(checkDraft(args));
    if ([op isEqual:@"draft-speak"])
        return @(speakDraft(args[@"text"]));
    if ([op isEqual:@"draft-stop"]) {
        stopSpeech();
        return @YES;
    }
    if ([op isEqual:@"cloud-account"])
        return cloudAccount(args[@"expected"]);
    if ([op isEqual:@"plist-preview"])
        return plistPreview(args);
    if ([op isEqual:@"rtf-preview"])
        return rtfPreview(args);
    if ([op isEqual:@"pdf-preview"])
        return pdfPreview(args);
    if ([op isEqual:@"init"]) {
        testing = [args[@"testing"] boolValue];
        configure(args);
        return @YES;
    }
    if ([op isEqual:@"config"]) {
        configure(args);
        return @YES;
    }
    if ([op isEqual:@"fast-display"]) {
        // Only the main panel owns this option. Pinned previews keep GPUI's default.
        BOOL synchronized = ![args[@"enabled"] boolValue];
        for (NSView *view in panel.contentView.subviews) {
            if ([view.layer isKindOfClass:CAMetalLayer.class]) {
                CAMetalLayer *layer = (CAMetalLayer *)view.layer;
                if (layer.displaySyncEnabled != synchronized)
                    layer.displaySyncEnabled = synchronized;
            }
        }
        return @YES;
    }
    if ([op isEqual:@"test-fast-display"] && testing) {
        for (NSView *view in panel.contentView.subviews)
            if ([view.layer isKindOfClass:CAMetalLayer.class])
                return ((CAMetalLayer *)view.layer).displaySyncEnabled ? @NO : @YES;
        return nil;
    }
    if ([op isEqual:@"board-access"]) {
        if ([board respondsToSelector:NSSelectorFromString(@"accessBehavior")])
            return [board valueForKey:@"accessBehavior"];
        return @(-1);
    }
    if ([op isEqual:@"board-settings"]) {
        if (!testing)
            [NSWorkspace.sharedWorkspace
                openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?"
                                             @"Privacy_Pasteboard"]];
        return @YES;
    }
    if ([op isEqual:@"dvorak-layout"]) {
        TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource();
        BOOL ok = dvorakPasteKey(source);
        if (source)
            CFRelease(source);
        return @(ok);
    }
    if ([op isEqual:@"test-dvorak-layout"] && testing) {
        for (NSString *name in @[@"com.apple.keylayout.Dvorak", @"com.apple.keylayout.US"]) {
            NSDictionary *filter = @{(__bridge NSString *)kTISPropertyInputSourceID : name};
            NSArray *sources = CFBridgingRelease(TISCreateInputSourceList((__bridge CFDictionaryRef)filter, true));
            if (!sources.count || dvorakPasteKey((__bridge TISInputSourceRef)sources[0]) != [name hasSuffix:@"Dvorak"])
                return @NO;
        }
        return @YES;
    }
    if ([op isEqual:@"focus-permission"]) {
        if (testing)
            return @NO;
        INFocusStatusCenter *center = INFocusStatusCenter.defaultCenter;
        if (center.authorizationStatus == INFocusStatusAuthorizationStatusAuthorized)
            return @YES;
        [center requestAuthorizationWithCompletionHandler:^(INFocusStatusAuthorizationStatus value) {
            dispatch_async(dispatch_get_main_queue(), ^{
                emit(value == INFocusStatusAuthorizationStatusAuthorized ? @"focus-granted"
                                                                         : @"focus-denied");
            });
        }];
        return @NO;
    }
    if ([op isEqual:@"inspect-zone"])
        return @(inspectorZone(args));
    if ([op isEqual:@"read-drop"]) {
        NSDictionary *value = pendingDrop;
        pendingDrop = nil;
        return value;
    }
    if ([op isEqual:@"test-drop"] && testing)
        return @([dropTarget collect:board notify:NO]);
    if ([op isEqual:@"header"])
        return header(board);
    if ([op isEqual:@"read"])
        return capture(board, args);
    if ([op isEqual:@"clear"]) {
        [board clearContents];
        return @(board.changeCount);
    }
    if ([op isEqual:@"write"]) {
        NSArray *objs = writers(args);
        if (!objs.count)
            return nil;
        [board clearContents];
        if (![board writeObjects:objs])
            return nil;
        return @(board.changeCount);
    }
    if ([op isEqual:@"hotkey"])
        return (testing || bindKey([args[@"id"] integerValue], args[@"key"])) ? @YES : @NO;
    if ([op isEqual:@"remember"]) {
        remember();
        return @YES;
    }
    if ([op isEqual:@"paste-app"])
        return testing || !target || target.terminated ? @"" : (target.localizedName ?: @"");
    if ([op isEqual:@"paste"])
        return @(paste([args[@"generation"] integerValue]));
    if ([op isEqual:@"test-paste-generation"] && testing)
        return @(isCurrentPaste([args[@"generation"] integerValue]));
    if ([op isEqual:@"test-paste-focus"] && testing) {
        NSInteger gen = [args[@"generation"] integerValue];
        pid_t destination = getpid() + 1;
        BOOL passed = pasteDecision(gen, destination, getpid(), .020) == PasteWait &&
                      pasteDecision(gen, destination, 0, .014) == PasteWait &&
                      pasteDecision(gen, destination, destination, .005) == PasteDeliver &&
                      pasteDecision(gen, destination, destination + 1, .013) == PasteCancel &&
                      pasteDecision(gen, destination, destination, 0) == PasteCancel &&
                      pasteDecision(gen - 1, destination, destination, .010) == PasteCancel;
        return @(passed);
    }
    if ([op isEqual:@"test-paste-permissions"] && testing) {
        NSString *one = @"app.tap2v.qa.one";
        NSString *two = @"app.tap2v.qa.two";
        NSDictionary *check = pasteAccessOptions(one, NO);
        NSDictionary *prompt = pasteAccessOptions(one, YES);
        if ([check[(__bridge id)kAXTrustedCheckOptionPrompt] boolValue] ||
            ![prompt[(__bridge id)kAXTrustedCheckOptionPrompt] boolValue] ||
            !matchingBundle(one, one) || matchingBundle(one, two) || matchingBundle(@"", @"") ||
            matchingBundle(one, nil) || allowedDestination(NSRunningApplication.currentApplication))
            return @NO;
#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 270300
        if (@available(macOS 27.3, *)) {
            id key = (__bridge id)kAXTrustedCheckOptionTargetBundleIdentifier;
            id all = (__bridge id)kAXTrustedCheckTargetAllApplications;
            return (granularAccess() && [check[key] isEqual:one] && [prompt[key] isEqual:one] &&
                     [pasteAccessOptions(two, NO)[key] isEqual:two] &&
                     [pasteAccessOptions(nil, YES)[key] isEqual:all] &&
                     [pasteAccessOptions(@"", NO)[key] isEqual:all]) ? @YES : @NO;
        }
#endif
        return (!granularAccess() && check.count == 1 && prompt.count == 1) ? @YES : @NO;
    }
    if ([op isEqual:@"paste-scope"])
        return accessScope();
    if ([op isEqual:@"trusted"])
        return (target ? allowedDestination(target) : pasteAccess(nil, NO)) ? @YES : @NO;
    if ([op isEqual:@"access-target"]) {
        NSString *bundle = args[@"bundle"];
        if (testing || !granularAccess() || ![bundle isKindOfClass:[NSString class]] ||
            !target || target.terminated || !matchingBundle(bundle, target.bundleIdentifier))
            return @NO;
        // A prompt is asynchronous. Its immediate result is not a grant.
        if (pasteAccess(bundle, NO))
            showAccessSettings();
        else
            pasteAccess(bundle, YES);
        return @YES;
    }
    if ([op isEqual:@"access"]) {
        if (!testing) {
            pasteAccess(nil, YES);
            showAccessSettings();
        }
        return @YES;
    }
    if ([op isEqual:@"login"]) {
        if (testing)
            return @NO;
        SMAppService *svc = SMAppService.mainAppService;
        if (args[@"enabled"]) {
            BOOL flag = [args[@"enabled"] boolValue];
            if (flag && svc.status != SMAppServiceStatusEnabled)
                [svc registerAndReturnError:nil];
            if (!flag && svc.status == SMAppServiceStatusEnabled)
                [svc unregisterAndReturnError:nil];
            if (svc.status == SMAppServiceStatusRequiresApproval)
                [SMAppService openSystemSettingsLoginItems];
        }
        return svc.status == SMAppServiceStatusEnabled ? @YES : @NO;
    }
    if ([op isEqual:@"fetch-title"])
        return @(fetchTitle(args));
    if ([op isEqual:@"stop-titles"]) {
        for (NSURLSession *session in titleSessions.copy)
            [session invalidateAndCancel];
        return @YES;
    }
    if ([op isEqual:@"test-position"] && testing) {
        NSRect frame = NSMakeRect(30, 80, 818, 542);
        NSRect left = NSMakeRect(-1440, -240, 1440, 870);
        NSRect below = NSMakeRect(200, -900, 1080, 840);
        NSPoint mouse = NSMakePoint(-1380, -200);
        NSRect near = panelFrame(@"cursor", frame, left, mouse, NSZeroRect);
        NSRect centered = panelFrame(@"remember", frame, below, mouse, NSZeroRect);
        NSRect menuBar = NSMakeRect(-755, 630, 22, 20);
        NSRect under = panelFrame(@"menu", frame, left, mouse, menuBar);
        NSRect small = NSMakeRect(10, 20, 640, 480);
        NSRect fit = panelFrame(@"cursor", frame, small, NSMakePoint(645, 490), NSZeroRect);
        return (NSContainsRect(left, near) && NSMinY(near) > mouse.y && NSContainsRect(below, centered) &&
                NSMidX(centered) == NSMidX(below) && NSMidY(centered) == NSMidY(below) &&
                NSMidX(under) == NSMidX(menuBar) && NSMaxY(under) == NSMaxY(left) - 6 &&
                NSEqualRects(fit, NSInsetRect(small, 6, 6)) &&
                NSEqualRects(under, panelFrame(@"remember", under, left, mouse, NSZeroRect)))
                   ? @YES
                   : @NO;
    }
    if ([op isEqual:@"test-paste-events"] && testing)
        return @(preparePasteEvents(nil));
    if ([op isEqual:@"test-activation"] && testing) {
        // Dispatch a Carbon notification only to this process, never synthesize
        // system input. It traverses the same event queue as a real hotkey.
        EventRef evt = NULL;
        if (CreateEvent(NULL, kEventClassKeyboard, kEventHotKeyPressed, GetCurrentEventTime(), 0, &evt) !=
            noErr)
            return @NO;
        EventHotKeyID idKey = {'Tp2V', 0};
        OSStatus result =
            SetEventParameter(evt, kEventParamDirectObject, typeEventHotKeyID, sizeof(idKey), &idKey);
        if (result == noErr)
            result = SendEventToEventTarget(evt, GetApplicationEventTarget());
        ReleaseEvent(evt);
        return result == noErr ? @YES : @NO;
    }
    if ([op isEqual:@"test-markers"] && testing) {
        NSPasteboardItem *entry = [NSPasteboardItem new];
        [entry setString:@"Tap2V test" forType:NSPasteboardTypeString];
        [entry setString:@"example.test" forType:@"org.nspasteboard.source"];
        [entry setString:@"test-origin" forType:@"com.apple.is-remote-clipboard"];
        [board clearContents];
        [board writeObjects:@[ entry ]];
        return @(board.changeCount);
    }
    if ([op isEqual:@"test-pdf"] && testing) {
        NSMutableData *out = [NSMutableData data];
        CGDataConsumerRef writer = CGDataConsumerCreateWithCFData((__bridge CFMutableDataRef)out);
        CGRect box = CGRectMake(0, 0, 240, 120);
        CGContextRef page = CGPDFContextCreate(writer, &box, NULL);
        CGDataConsumerRelease(writer);
        if (!page)
            return nil;
        CGPDFContextBeginPage(page, NULL);
        CGContextSetRGBFillColor(page, 0.2, 0.5, 0.9, 1);
        CGContextFillRect(page, box);
        CGPDFContextEndPage(page);
        CGPDFContextClose(page);
        CGContextRelease(page);
        return [out base64EncodedStringWithOptions:0];
    }
    if ([op isEqual:@"title-test"] && testing) {
        NSData *page = [@"<title>中文📋</title><body>📋" dataUsingEncoding:NSUTF8StringEncoding];
        for (NSUInteger cut = 1; cut <= 3; ++cut) {
            NSData *partial = [page subdataWithRange:NSMakeRange(0, page.length - cut)];
            if (![pageTitle(partial) isEqual:@"中文📋"])
                return @NO;
        }
        if (pageTitle([@"<title>尚未读完" dataUsingEncoding:NSUTF8StringEncoding]) ||
            ![pageTitle([@"<title>Café</title>" dataUsingEncoding:NSISOLatin1StringEncoding]) isEqual:@"Café"])
            return @NO;
        NSString *s = pageTitle([@"<html><TITLE>  Test &#39;  标题  &amp;  sample  </title>"
            dataUsingEncoding:NSUTF8StringEncoding]);
        return ([s isEqual:@"Test ' 标题 & sample"] &&
                !permittedTitleURL([NSURL URLWithString:@"https://127.0.0.1/a"]) &&
                !permittedTitleURL([NSURL URLWithString:@"https://example.org/?code=1"]) &&
                permittedTitleURL([NSURL URLWithString:@"https://example.org/help"]))
                   ? @YES
                   : @NO;
    }
    if ([op isEqual:@"note-visible"] && testing) {
        for (NSWindow *w in NSApp.windows)
            if (w.visible && w != panel && [w.title hasPrefix:@"Tap2V · "] && w.level > NSFloatingWindowLevel)
                return @YES;
        return @NO;
    }
    if ([op isEqual:@"float"]) {
        for (NSWindow *w in NSApp.windows) {
            if (w != panel && [w.title isEqual:args[@"title"]]) {
                w.level = NSFloatingWindowLevel + 2;
                w.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                                       NSWindowCollectionBehaviorFullScreenAuxiliary;
                w.hasShadow = YES;
                w.contentView.wantsLayer = YES;
                w.contentView.layer.cornerRadius = 14;
                w.contentView.layer.masksToBounds = YES;
                w.opaque = NO;
                w.backgroundColor = NSColor.clearColor;
                [w orderFrontRegardless];
                return @YES;
            }
        }
        return @NO;
    }
    if ([op isEqual:@"capture-frame"])
        return requestCaptureFrame() ? @YES : @NO;
    if ([op isEqual:@"retry-display"]) {
        if (panel.visible && !panel.miniaturized) {
            for (NSView *view in panel.contentView.subviews) {
                if ([view.layer isKindOfClass:CAMetalLayer.class])
                    [view.layer setNeedsDisplay];
            }
        }
        return @YES;
    }
    if ([op isEqual:@"show"]) {
        showWindow();
        return @YES;
    }
    if ([op isEqual:@"hide"]) {
        hideWindow();
        return @YES;
    }
    if ([op isEqual:@"visible"])
        return @(findPanel().visible);
    if ([op isEqual:@"test-hidden-panel"] && testing)
        return panel && !panel.visible && !panel.keyWindow && !NSApp.keyWindow &&
                       NSApp.activationPolicy == NSApplicationActivationPolicyAccessory &&
                       handler && board && !status
                   ? @YES
                   : @NO;
    if ([op isEqual:@"window-id"])
        return @(findPanel().windowNumber);
    if ([op isEqual:@"move"]) {
        if (NSApp.currentEvent.type == NSEventTypeLeftMouseDown)
            [findPanel() performWindowDragWithEvent:NSApp.currentEvent];
        return @YES;
    }
    if ([op isEqual:@"edit-image"]) {
        return [editImage(args) base64EncodedStringWithOptions:0];
    }
    if ([op isEqual:@"drag"]) {
        NSEvent *event = NSApp.currentEvent;
        if (!event || (event.type != NSEventTypeLeftMouseDragged && event.type != NSEventTypeLeftMouseDown))
            return @NO;
        NSArray *objects = writers(args);
        NSMutableArray *items = [NSMutableArray array];
        NSView *view = findPanel().contentView;
        NSPoint p = [view convertPoint:event.locationInWindow fromView:nil];
        for (id obj in objects) {
            NSDraggingItem *drag = [[NSDraggingItem alloc] initWithPasteboardWriter:obj];
            [drag setDraggingFrame:NSMakeRect(p.x, p.y, 32, 32)
                          contents:[NSImage imageWithSystemSymbolName:@"doc.on.doc.fill"
                                             accessibilityDescription:@"Tap2V"]];
            [items addObject:drag];
        }
        if (items.count)
            [view beginDraggingSessionWithItems:items event:event source:handler];
        return items.count ? @YES : @NO;
    }
    if ([op isEqual:@"share"] || ([op isEqual:@"test-share"] && testing)) {
        NSMutableArray *items = [NSMutableArray array];
        for (NSDictionary *entry in args[@"items"]) {
            for (NSString *path in entry[@"files"])
                [items addObject:[NSURL fileURLWithPath:path]];
            id rich = nil;
            BOOL document = NO;
            for (NSDictionary *format in entry[@"formats"]) {
                NSString *uti = format[@"uti"];
                if ([uti isEqual:NSPasteboardTypePDF] || [uti isEqual:@"application/pdf"]) {
                    NSData *pdf = [[NSData alloc] initWithBase64EncodedString:format[@"data"] options:0];
                    NSPasteboardItem *item = [NSPasteboardItem new];
                    if (pdf.length && [item setData:pdf forType:NSPasteboardTypePDF]) {
                        [items addObject:item];
                        document = YES;
                    }
                } else if ([uti isEqual:NSPasteboardTypeRTF] || [uti isEqual:@"text/rtf"]) {
                    NSData *data = [[NSData alloc] initWithBase64EncodedString:format[@"data"] options:0];
                    if (data.length)
                        rich = [[NSAttributedString alloc] initWithRTF:data documentAttributes:nil];
                }
            }
            if (rich)
                [items addObject:rich];
            else if ([entry[@"text"] length])
                [items addObject:entry[@"text"]];
            if (!document) {
                NSData *raw = imageBytes(@{@"items" : @[ entry ]});
                NSImage *image = raw ? [[NSImage alloc] initWithData:raw] : nil;
                if (image)
                    [items addObject:image];
            }
        }
        if (testing)
            return @(items.count);
        if (!items.count)
            return @NO;
        NSSharingServicePicker *picker = [[NSSharingServicePicker alloc] initWithItems:items];
        NSView *view = findPanel().contentView;
        [picker showRelativeToRect:view.bounds ofView:view preferredEdge:NSRectEdgeMaxY];
        return @YES;
    }
    if ([op isEqual:@"reveal"]) {
        [NSWorkspace.sharedWorkspace
            activateFileViewerSelectingURLs:@[ [NSURL fileURLWithPath:args[@"path"]] ]];
        return @YES;
    }
    if ([op isEqual:@"open-url"]) {
        NSURL *url = [NSURL URLWithString:args[@"url"]];
        if (![@[ @"https", @"http" ] containsObject:url.scheme.lowercaseString])
            return @NO;
        return @([NSWorkspace.sharedWorkspace openURL:url]);
    }
    if ([op isEqual:@"choose"]) {
        BOOL save = [args[@"save"] boolValue];
        NSSavePanel *p = save ? NSSavePanel.savePanel : NSOpenPanel.openPanel;
        if (save)
            p.nameFieldStringValue = args[@"name"] ?: @"Tap2V.json";
        else if ([args[@"application"] boolValue]) {
            p.allowedContentTypes = @[ UTTypeApplicationBundle ];
            p.directoryURL = [NSURL fileURLWithPath:@"/Applications" isDirectory:YES];
        } else if ([args[@"directory"] boolValue]) {
            ((NSOpenPanel *)p).canChooseDirectories = YES;
            ((NSOpenPanel *)p).canChooseFiles = NO;
        }
        modalDepth++;
        NSModalResponse result = [p runModal];
        modalDepth--;
        if (result != NSModalResponseOK)
            return nil;
        if ([args[@"application"] boolValue])
            return [NSBundle bundleWithURL:p.URL].bundleIdentifier;
        return p.URL.path;
    }
    if ([op isEqual:@"notify"]) {
        if (testing)
            return @YES;
        if (quietFocus) {
            INFocusStatusCenter *center = INFocusStatusCenter.defaultCenter;
            if (center.authorizationStatus != INFocusStatusAuthorizationStatusAuthorized ||
                [center.focusStatus.isFocused boolValue])
                return @YES;
        }
        NSBeep();
        return @YES;
    }
    if ([op isEqual:@"shutdown"]) {
        stopSpeech();
        for (NSURLSession *s in titleSessions.copy)
            [s invalidateAndCancel];
        if (testing)
            [board releaseGlobally];
        if (status)
            [NSStatusBar.systemStatusBar removeStatusItem:status];
        for (int i = 0; i < TVGlobalKeyCount; i++)
            if (keys[i]) {
                UnregisterEventHotKey(keys[i]);
                keys[i] = NULL;
            }
        return @YES;
    }
    return nil;
}
char *tv_call(const char *op, const char *json) {
    @autoreleasepool {
        @try {
            NSData *data = [NSData dataWithBytesNoCopy:(void *)json length:strlen(json) freeWhenDone:NO];
            id args = [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL];
            if (![args isKindOfClass:NSDictionary.class])
                return NULL;
            id result = invoke([NSString stringWithUTF8String:op], args);
            NSData *bytes = [NSJSONSerialization dataWithJSONObject:result ?: NSNull.null
                                                            options:NSJSONWritingFragmentsAllowed
                                                              error:NULL];
            if (!bytes)
                return NULL;
            return strndup((const char *)bytes.bytes, bytes.length);
        } @catch (NSException *exception) {
            return NULL;
        }
    }
}
long long tv_generation(void) {
    @autoreleasepool {
        return board.changeCount;
    }
}
char *tv_event(void) {
    @autoreleasepool {
        if (!events.count)
            return NULL;
        NSString *name = events.firstObject;
        [events removeObjectAtIndex:0];
        return strdup(name.UTF8String);
    }
}
void tv_free(char *ptr) { free(ptr); }
