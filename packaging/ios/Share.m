#import "providers.h"
extern bool tv_share(const char *root, const uint8_t *data, size_t size);

@interface TapShare : UIViewController
@property(nonatomic, strong) UILabel *message;
@property(nonatomic, strong) UIButton *save;
@property(nonatomic, strong) UIButton *cancelButton;
@property(nonatomic) BOOL cancelled;
@property(nonatomic) BOOL committing;
@end
@implementation TapShare
- (BOOL)zh {
    return [NSLocale.preferredLanguages.firstObject hasPrefix:@"zh"];
}
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    UILabel *title = [UILabel new];
    title.text = @"Tap2V";
    title.font = [UIFont boldSystemFontOfSize:24];
    self.message = [UILabel new];
    self.message.numberOfLines = 0;
    self.message.textAlignment = NSTextAlignmentCenter;
    self.message.text = self.zh ? @"保存到剪贴板历史？" : @"Save to clipboard history?";
    self.save = [UIButton buttonWithType:UIButtonTypeSystem];
    self.save.accessibilityIdentifier = @"tap2v-share-save";
    self.save.configuration = UIButtonConfiguration.filledButtonConfiguration;
    [self.save setTitle:self.zh ? @"保存" : @"Save" forState:UIControlStateNormal];
    [self.save addTarget:self action:@selector(accept) forControlEvents:UIControlEventTouchUpInside];
    UIButton *cancel = [UIButton buttonWithType:UIButtonTypeSystem];
    self.cancelButton = cancel;
    cancel.accessibilityIdentifier = @"tap2v-share-cancel";
    [cancel setTitle:self.zh ? @"取消" : @"Cancel" forState:UIControlStateNormal];
    [cancel addTarget:self action:@selector(cancel) forControlEvents:UIControlEventTouchUpInside];
    UIStackView *stack =
        [[UIStackView alloc] initWithArrangedSubviews:@[ title, self.message, self.save, cancel ]];
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    stack.axis = UILayoutConstraintAxisVertical;
    stack.alignment = UIStackViewAlignmentCenter;
    stack.spacing = 22;
    [self.view addSubview:stack];
    [NSLayoutConstraint activateConstraints:@[
        [stack.centerXAnchor constraintEqualToAnchor:self.view.centerXAnchor],
        [stack.centerYAnchor constraintEqualToAnchor:self.view.centerYAnchor],
        [stack.widthAnchor constraintLessThanOrEqualToAnchor:self.view.widthAnchor multiplier:0.9]
    ]];
}
- (void)dismiss {
    [self.extensionContext completeRequestReturningItems:@[] completionHandler:nil];
}
- (void)cancel {
    if (self.cancelled || self.committing)
        return;
    self.cancelled = YES;
    [self.extensionContext cancelRequestWithError:[NSError errorWithDomain:NSCocoaErrorDomain
                                                                      code:NSUserCancelledError
                                                                  userInfo:nil]];
}
- (void)accept {
    if (self.cancelled || !self.save.enabled)
        return;
    NSURL *root = tvGroupRoot();
    if (!root) {
        self.message.text = self.zh ? @"共享容器不可用" : @"App Group is unavailable";
        return;
    }
    self.save.enabled = NO;
    self.modalInPresentation = YES;
    self.message.text = self.zh ? @"正在读取分享内容…" : @"Reading shared content…";
    NSMutableArray *providers = [NSMutableArray array];
    for (NSExtensionItem *item in self.extensionContext.inputItems)
        if (item.attachments)
            [providers addObjectsFromArray:item.attachments];
    importProviders(providers, root.path, @"ios.share", ^(NSDictionary *capture) {
        // Completion and cancellation are serialized on the main thread.
        // A late item-provider callback cannot persist a cancelled request.
        if (self.cancelled || !self.view.window)
            return;
        self.committing = YES;
        self.cancelButton.enabled = NO;
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            NSData *raw =
                capture ? [NSJSONSerialization dataWithJSONObject:capture options:0 error:nil] : nil;
            BOOL ok = raw && tv_share(root.fileSystemRepresentation, raw.bytes, raw.length);
            dispatch_async(dispatch_get_main_queue(), ^{
                if (ok)
                    [self dismiss];
                else {
                    self.message.text = self.zh ? @"无法保存，请检查格式、大小和隐私规则。"
                                                : @"Check the format, size and privacy settings.";
                    self.committing = NO;
                    self.modalInPresentation = NO;
                    self.cancelButton.enabled = YES;
                    self.save.enabled = YES;
                }
            });
        });
    });
}
@end
