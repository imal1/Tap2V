#import "providers.h"
#import <ImageIO/ImageIO.h>
static NSMutableArray<NSString *> *events;
static BOOL zh;
static UIPasteboard *board;
static NSString *clipDirectory;
static NSInteger lastOffered = -1;
extern void tap2v_wake(void);
static void emit(NSString *s) {
    if (!events)
        events = [NSMutableArray array];
    if (s.length && events.count < 256) {
        [events addObject:s];
        tap2v_wake();
    }
}
#import "ubiquity.h"
static UIViewController *presenter(void) {
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class] ||
            scene.activationState != UISceneActivationStateForegroundActive)
            continue;
        UIWindowScene *s = (UIWindowScene *)scene;
        UIViewController *root = s.keyWindow.rootViewController;
        while (root.presentedViewController)
            root = root.presentedViewController;
        if (root)
            return root;
    }
    return nil;
}
@interface TapPaste : UIViewController
@end
@implementation TapPaste
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    self.pasteConfiguration =
        [[UIPasteConfiguration alloc] initWithAcceptableTypeIdentifiers:supportedTypes()];
    UIPasteControlConfiguration *config = [UIPasteControlConfiguration new];
    config.displayMode = UIPasteControlDisplayModeIconAndLabel;
    UIPasteControl *control = [[UIPasteControl alloc] initWithConfiguration:config];
    control.target = self;
    UILabel *label = [UILabel new];
    label.text = zh ? @"将剪贴板内容保存到 Tap2V" : @"Save clipboard to Tap2V";
    label.font = [UIFont preferredFontForTextStyle:UIFontTextStyleHeadline];
    UIButton *cancel = [UIButton buttonWithType:UIButtonTypeSystem];
    [cancel setTitle:zh ? @"取消" : @"Cancel" forState:UIControlStateNormal];
    [cancel addTarget:self action:@selector(cancel) forControlEvents:UIControlEventTouchUpInside];
    UIStackView *stack = [[UIStackView alloc] initWithArrangedSubviews:@[ label, control, cancel ]];
    stack.axis = UILayoutConstraintAxisVertical;
    stack.spacing = 24;
    stack.alignment = UIStackViewAlignmentCenter;
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:stack];
    [NSLayoutConstraint activateConstraints:@[
        [stack.centerXAnchor constraintEqualToAnchor:self.view.centerXAnchor],
        [stack.centerYAnchor constraintEqualToAnchor:self.view.centerYAnchor]
    ]];
}
- (void)cancel {
    [self dismissViewControllerAnimated:YES completion:nil];
}
- (void)pasteItemProviders:(NSArray<NSItemProvider *> *)providers {
    lastOffered = board.changeCount;
    importProviders(providers, clipDirectory, @"ios.clipboard", ^(NSDictionary *capture) {
        NSData *data = capture ? [NSJSONSerialization dataWithJSONObject:capture options:0 error:nil] : nil;
        emit(data
                 ? [@"incoming:" stringByAppendingString:[[NSString alloc] initWithData:data
                                                                               encoding:NSUTF8StringEncoding]]
                 : @"cannot-import");
        [self cancel];
    });
}
@end

@interface TapFiles : NSObject <UIDocumentPickerDelegate>
@property(nonatomic, copy) NSString *event;
@property(nonatomic, strong) NSURL *temporary;
@end
@implementation TapFiles
- (void)cleanup {
    if (self.temporary)
        [NSFileManager.defaultManager removeItemAtURL:self.temporary error:nil];
    self.temporary = nil;
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)controller {
    [self cleanup];
}
- (void)documentPicker:(UIDocumentPickerViewController *)controller
    didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    if (self.temporary) {
        [self cleanup];
        return;
    }
    NSURL *url = urls.firstObject;
    if (!url.isFileURL)
        return;
    NSURL *tmp = [NSURL
        fileURLWithPath:[NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString]];
    if ([NSFileManager.defaultManager copyItemAtURL:url toURL:tmp error:nil])
        emit([self.event stringByAppendingString:tmp.path]);
    else
        emit(@"cannot-import");
}
@end
static TapFiles *picker;
static NSArray *writers(NSDictionary *clip) {
    NSMutableArray *result = [NSMutableArray array];
    for (NSDictionary *item in clip[@"items"]) {
        NSMutableDictionary *entry = [NSMutableDictionary dictionary];
        for (NSDictionary *f in item[@"formats"]) {
            NSData *d = [[NSData alloc] initWithBase64EncodedString:f[@"data"] options:0];
            if (d)
                entry[f[@"uti"]] = d;
        }
        NSString *text = item[@"text"];
        if (text.length)
            entry[@"public.utf8-plain-text"] = [text dataUsingEncoding:NSUTF8StringEncoding];
        NSArray<NSString *> *paths = item[@"files"];
        if (paths.firstObject.length)
            entry[@"public.file-url"] = [NSURL fileURLWithPath:paths.firstObject];
        if (entry.count)
            [result addObject:entry];
        // A pasteboard item has at most one representation per type.
        for (NSUInteger i = 1; i < paths.count; i++)
            if (paths[i].length)
                [result addObject:@{@"public.file-url" : [NSURL fileURLWithPath:paths[i]]}];
    }
    return result;
}
static UIImage *imageIn(NSDictionary *clip, NSInteger max) {
    for (NSDictionary *item in clip[@"items"])
        for (NSDictionary *f in item[@"formats"]) {
            if (![[UTType typeWithIdentifier:f[@"uti"]] conformsToType:UTTypeImage] &&
                ![f[@"uti"] hasPrefix:@"image/"])
                continue;
            NSData *d = [[NSData alloc] initWithBase64EncodedString:f[@"data"] options:0];
            if (!d.length)
                continue;
            CGImageSourceRef src = CGImageSourceCreateWithData((__bridge CFDataRef)d, NULL);
            if (!src)
                continue;
            NSDictionary *opts = @{
                (__bridge NSString *)kCGImageSourceCreateThumbnailFromImageAlways : @YES,
                (__bridge NSString *)kCGImageSourceCreateThumbnailWithTransform : @YES,
                (__bridge NSString *)kCGImageSourceThumbnailMaxPixelSize : @(max > 0 ? max : 8192)
            };
            CGImageRef ref = CGImageSourceCreateThumbnailAtIndex(src, 0, (__bridge CFDictionaryRef)opts);
            CFRelease(src);
            if (!ref)
                continue;
            UIImage *image = [UIImage imageWithCGImage:ref];
            CGImageRelease(ref);
            return image;
        }
    return nil;
}
#import "markup.h"
static NSString *editImage(NSDictionary *args) {
    UIImage *img = imageIn(args[@"clip"], [args[@"max"] integerValue]);
    if (!img)
        return nil;
    NSArray *crop = args[@"crop"];
    if (crop.count == 4) {
        CGSize sz = img.size;
        CGImageRef ref = CGImageCreateWithImageInRect(
            img.CGImage,
            CGRectMake([crop[0] doubleValue] * sz.width / 100, [crop[1] doubleValue] * sz.height / 100,
                       [crop[2] doubleValue] * sz.width / 100, [crop[3] doubleValue] * sz.height / 100));
        if (!ref)
            return nil;
        img = [UIImage imageWithCGImage:ref];
        CGImageRelease(ref);
    }
    NSString *label = args[@"label"];
    if (label.length || [args[@"marks"] count]) {
        UIGraphicsImageRendererFormat *fmt = [UIGraphicsImageRendererFormat defaultFormat];
        fmt.scale = 1;
        UIGraphicsImageRenderer *r = [[UIGraphicsImageRenderer alloc] initWithSize:img.size format:fmt];
        img = [r imageWithActions:^(__unused UIGraphicsImageRendererContext *context) {
            [img drawAtPoint:CGPointZero];
            fillMarks(context.CGContext, img.size, args[@"marks"], YES);
            CGFloat fontSize = MAX(12, MIN(img.size.width, img.size.height) * 0.055);
            [label drawInRect:CGRectMake(img.size.width * 0.04, img.size.height * 0.96 - fontSize * 1.4,
                                         img.size.width * 0.92, fontSize * 1.4)
                withAttributes:@{
                    NSFontAttributeName : [UIFont boldSystemFontOfSize:fontSize],
                    NSForegroundColorAttributeName : UIColor.whiteColor,
                    NSBackgroundColorAttributeName : [UIColor.blackColor colorWithAlphaComponent:0.68]
                }];
        }];
    }
    return [UIImagePNGRepresentation(img) base64EncodedStringWithOptions:0];
}
#import "preview.h"
static id invoke(NSString *op, NSDictionary *args) {
    if ([op isEqual:@"cloud-account"])
        return cloudAccount(args[@"expected"]);
    if ([op isEqual:@"plist-preview"])
        return plistPreview(args);
    if ([op isEqual:@"rtf-preview"])
        return rtfPreview(args);
    if ([op isEqual:@"pdf-preview"])
        return pdfPreview(args);
    if ([op isEqual:@"home"]) {
        NSURL *root = tvGroupRoot();
        if (!root)
            root = [[NSFileManager.defaultManager URLsForDirectory:NSApplicationSupportDirectory
                                                         inDomains:NSUserDomainMask]
                        .firstObject URLByAppendingPathComponent:@"Tap2V"
                                                     isDirectory:YES];
        return root.path;
    }
    if ([op isEqual:@"edit-image"])
        return editImage(args);
    if ([op isEqual:@"init"] || [op isEqual:@"config"]) {
        zh = [args[@"zh"] boolValue];
        clipDirectory = args[@"directory"];
        if (![args[@"testing"] boolValue])
            watchUbiquity();
        if (!board)
            board = [args[@"testing"] boolValue] ? [UIPasteboard pasteboardWithUniqueName]
                                                 : UIPasteboard.generalPasteboard;
        if ([op isEqual:@"init"] && ![args[@"testing"] boolValue]) {
            [NSNotificationCenter.defaultCenter addObserverForName:UIApplicationDidBecomeActiveNotification
                                                            object:nil
                                                             queue:NSOperationQueue.mainQueue
                                                        usingBlock:^(__unused NSNotification *n) {
                                                            emit(@"foreground");
                                                        }];
            if (presenter())
                emit(@"foreground");
        }
        NSString *theme = args[@"theme"];
        presenter().view.window.overrideUserInterfaceStyle =
            [theme isEqual:@"light"]  ? UIUserInterfaceStyleLight
            : [theme isEqual:@"dark"] ? UIUserInterfaceStyleDark
                                      : UIUserInterfaceStyleUnspecified;
        return @YES;
    }
    if ([op isEqual:@"test-private-board"])
        return board.name.length && ![board.name isEqual:UIPasteboardNameGeneral] ? @YES : @NO;
    if ([op isEqual:@"keyboard-settings"]) {
        NSURL *settings = [NSURL URLWithString:UIApplicationOpenSettingsURLString];
        if (!presenter() || !settings)
            return @NO;
        [UIApplication.sharedApplication openURL:settings options:@{} completionHandler:nil];
        return @YES;
    }
    if ([op isEqual:@"visible"])
        return presenter() ? @YES : @NO;
    if ([op isEqual:@"import-active"]) {
        NSInteger gen = [args[@"generation"] integerValue];
        if (gen == lastOffered || gen != board.changeCount || !presenter())
            return @NO;
        // Mark before invoking the paste permission prompt. Becoming active
        // again after a denial must not repeatedly ask for the same clip.
        lastOffered = gen;
        importProviders(board.itemProviders, clipDirectory, @"ios.clipboard", ^(NSDictionary *capture) {
            if (!capture || gen != board.changeCount || !presenter())
                return;
            NSData *data = [NSJSONSerialization dataWithJSONObject:capture options:0 error:nil];
            if (data)
                emit([@"automatic:"
                    stringByAppendingString:[[NSString alloc] initWithData:data
                                                                  encoding:NSUTF8StringEncoding]]);
        });
        return @YES;
    }
    if ([op isEqual:@"import"]) {
        TapPaste *control = [TapPaste new];
        control.modalPresentationStyle = UIModalPresentationPageSheet;
        control.sheetPresentationController.detents = @[ UISheetPresentationControllerDetent.mediumDetent ];
        [presenter() presentViewController:control animated:YES completion:nil];
        return @YES;
    }
    if ([op isEqual:@"header"]) {
        // pasteboardTypes describes the first item only. A later item may
        // carry the privacy marker that disallows reading the entire group.
        NSInteger generation = board.changeCount;
        NSMutableOrderedSet *types = [NSMutableOrderedSet orderedSet];
        for (NSArray<NSString *> *item in [board pasteboardTypesForItemSet:nil])
            [types addObjectsFromArray:item];
        if (generation != board.changeCount)
            return nil;
        return @{
            @"app" : @"iOS",
            @"source" : @"ios.clipboard",
            @"generation" : @(generation),
            @"types" : types.array
        };
    }
    if ([op isEqual:@"read"]) {
        NSInteger gen = [args[@"generation"] integerValue];
        if (gen != board.changeCount || !presenter())
            return nil;
        NSMutableArray *items = [NSMutableArray array];
        for (NSDictionary *values in board.items) {
            NSDictionary *item = makeItem(values);
            if (item)
                [items addObject:item];
        }
        if (gen != board.changeCount || !items.count)
            return nil;
        return @{@"source" : @"ios.clipboard", @"app" : @"iOS", @"items" : items};
    }
    if ([op isEqual:@"clear"]) {
        board.items = @[];
        return @(board.changeCount);
    }
    if ([op isEqual:@"write"]) {
        NSArray *items = writers(args);
        if (!items.count)
            return nil;
        NSMutableDictionary *options = [NSMutableDictionary dictionary];
        for (NSDictionary *item in items) {
            if (item[@"org.nspasteboard.ConcealedType"] || item[@"app.tap2v.private"]) {
                options[UIPasteboardOptionLocalOnly] = @YES;
                options[UIPasteboardOptionExpirationDate] = [NSDate dateWithTimeIntervalSinceNow:90];
#if defined(__IPHONE_27_3) && __IPHONE_OS_VERSION_MAX_ALLOWED >= __IPHONE_27_3
                if (@available(iOS 27.3, *))
                    options[UIPasteboardOptionConcealed] = @YES;
#endif
                break;
            }
        }
        [board setItems:items options:options];
        lastOffered = board.changeCount;
        return @(board.changeCount);
    }
    if ([op isEqual:@"open-url"]) {
        NSURL *url = [NSURL URLWithString:args[@"url"]];
        if (!url.host || ![@[ @"http", @"https" ] containsObject:url.scheme.lowercaseString])
            return @NO;
        [UIApplication.sharedApplication openURL:url options:@{} completionHandler:nil];
        return @YES;
    }
    if ([op isEqual:@"share"]) {
        NSMutableArray *items = [NSMutableArray array];
        for (NSDictionary *item in args[@"items"]) {
            if ([item[@"text"] length])
                [items addObject:item[@"text"]];
            UIImage *img = imageIn(@{@"items" : @[ item ]}, 0);
            if (img)
                [items addObject:img];
            for (NSDictionary *f in item[@"formats"])
                if ([f[@"uti"] isEqual:@"com.adobe.pdf"])
                    [items addObject:[[NSData alloc] initWithBase64EncodedString:f[@"data"] options:0]];
        }
        if (!items.count)
            return @NO;
        UIActivityViewController *share = [[UIActivityViewController alloc] initWithActivityItems:items
                                                                            applicationActivities:nil];
        UIViewController *root = presenter();
        share.popoverPresentationController.sourceView = root.view;
        share.popoverPresentationController.sourceRect =
            CGRectMake(root.view.bounds.size.width / 2, root.view.bounds.size.height - 60, 1, 1);
        [root presentViewController:share animated:YES completion:nil];
        return @YES;
    }
    if ([op isEqual:@"export-file"] || [op isEqual:@"import-file"]) {
        picker = [TapFiles new];
        UIDocumentPickerViewController *view;
        if ([op isEqual:@"export-file"]) {
            picker.temporary = [NSURL fileURLWithPath:args[@"path"]];
            view = [[UIDocumentPickerViewController alloc] initForExportingURLs:@[ picker.temporary ]
                                                                         asCopy:YES];
        } else {
            view = [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[ UTTypeJSON ]
                                                                               asCopy:YES];
            picker.event = [args[@"rules"] boolValue] ? @"import-rules:" : @"import-archive:";
        }
        view.delegate = picker;
        [presenter() presentViewController:view animated:YES completion:nil];
        return @YES;
    }
    if ([op isEqual:@"notify"]) {
        [[UIImpactFeedbackGenerator new] impactOccurred];
        return @YES;
    }
    if ([op isEqual:@"shutdown"] || [op isEqual:@"remember"] || [op isEqual:@"show"])
        return @YES;
    return @NO;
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
