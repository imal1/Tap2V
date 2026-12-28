#import <UIKit/UIKit.h>
extern char *tv_keyboard(const char *root, const char *active);
extern void tv_keyboard_free(char *);
@interface TapKeyboard : UIInputViewController <UITableViewDataSource, UITableViewDelegate>
@property(nonatomic, strong) UITableView *table;
@property(nonatomic, strong) NSArray<NSString *> *items;
@property(nonatomic, strong) UIButton *heading;
@property(nonatomic, strong) UIStackView *toolbar;
@property(nonatomic, strong) UIStackView *layout;
@property(nonatomic, strong) NSLayoutConstraint *height;
@property(nonatomic, strong) NSLayoutConstraint *barHeight;
@property(nonatomic, copy) NSString *active;
@property(nonatomic) NSUInteger revision;
@end
@implementation TapKeyboard
- (BOOL)zh {
    return [NSLocale.preferredLanguages.firstObject hasPrefix:@"zh"];
}
- (UIButton *)key:(NSString *)label action:(SEL)selector {
    UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
    [button setTitle:label forState:UIControlStateNormal];
    button.accessibilityIdentifier = [@"tap2v-key-" stringByAppendingString:NSStringFromSelector(selector)];
    if (selector == @selector(backspace))
        button.accessibilityLabel = self.zh ? @"退格" : @"Delete";
    if (selector == @selector(newline))
        button.accessibilityLabel = self.zh ? @"换行" : @"Return";
    if (selector == @selector(refreshRows))
        button.accessibilityLabel = self.zh ? @"刷新" : @"Refresh";
    [button addTarget:self action:selector forControlEvents:UIControlEventTouchUpInside];
    NSLayoutConstraint *width = [button.widthAnchor constraintGreaterThanOrEqualToConstant:44];
    width.priority = UILayoutPriorityDefaultHigh;
    width.active = YES;
    return button;
}
- (void)viewDidLoad {
    [super viewDidLoad];
    self.table = [[UITableView alloc] initWithFrame:CGRectZero style:UITableViewStylePlain];
    self.table.delegate = self;
    self.table.dataSource = self;
    self.table.rowHeight = 42;
    self.heading = [UIButton buttonWithType:UIButtonTypeSystem];
    [self.heading setTitle:@"Tap2V" forState:UIControlStateNormal];
    self.heading.titleLabel.font = [UIFont boldSystemFontOfSize:14];
    self.heading.titleLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    self.heading.showsMenuAsPrimaryAction = YES;
    [self.heading setContentHuggingPriority:UILayoutPriorityDefaultLow - 1
                                    forAxis:UILayoutConstraintAxisHorizontal];
    [self.heading setContentCompressionResistancePriority:UILayoutPriorityDefaultLow
                                                  forAxis:UILayoutConstraintAxisHorizontal];
    self.active = @"";
    UIButton *globe = [UIButton buttonWithType:UIButtonTypeSystem];
    [globe setImage:[UIImage systemImageNamed:@"globe"] forState:UIControlStateNormal];
    [globe.widthAnchor constraintEqualToConstant:46].active = YES;
    [globe addTarget:self
                  action:@selector(handleInputModeListFromView:withEvent:)
        forControlEvents:UIControlEventAllTouchEvents];
    UIStackView *toolbar = [[UIStackView alloc] initWithArrangedSubviews:@[
        globe, self.heading, [self key:@"↻" action:@selector(refreshRows)],
        [self key:@"⌫" action:@selector(backspace)], [self key:@"↵" action:@selector(newline)]
    ]];
    self.toolbar = toolbar;
    self.barHeight = [toolbar.heightAnchor constraintEqualToConstant:42];
    self.barHeight.active = YES;
    UIStackView *layout = [[UIStackView alloc] initWithArrangedSubviews:@[ toolbar, self.table ]];
    self.layout = layout;
    layout.axis = UILayoutConstraintAxisVertical;
    layout.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:layout];
    [NSLayoutConstraint activateConstraints:@[
        [layout.topAnchor constraintEqualToAnchor:self.view.topAnchor],
        [layout.bottomAnchor constraintEqualToAnchor:self.view.bottomAnchor],
        [layout.leadingAnchor constraintEqualToAnchor:self.view.leadingAnchor],
        [layout.trailingAnchor constraintEqualToAnchor:self.view.trailingAnchor]
    ]];
    NSLayoutConstraint *height = [self.view.heightAnchor constraintEqualToConstant:248];
    height.priority = UILayoutPriorityDefaultHigh;
    self.height = height;
    height.active = YES;
}
- (void)backspace {
    [self.textDocumentProxy deleteBackward];
}
- (void)newline {
    [self.textDocumentProxy insertText:@"\n"];
}
- (void)viewWillAppear:(BOOL)animated {
    [super viewWillAppear:animated];
    [self refreshRows];
}
- (void)viewDidDisappear:(BOOL)animated {
    [super viewDidDisappear:animated];
    self.revision++;
    self.heading.menu = nil;
    [self.heading setTitle:@"Tap2V" forState:UIControlStateNormal];
    self.items = @[];
    [self.table reloadData];
}
- (void)showPage:(NSDictionary *)page {
    BOOL compact = [page[@"compact"] boolValue];
    BOOL zh = page[@"zh"] ? [page[@"zh"] boolValue] : self.zh;
    self.active = page[@"active"] ?: @"";
    self.items = page[@"items"] ?: @[];
    self.barHeight.active = !compact;
    self.layout.axis = compact ? UILayoutConstraintAxisHorizontal : UILayoutConstraintAxisVertical;
    self.height.constant = compact ? 148 : 248;
    for (UIView *v in self.toolbar.arrangedSubviews)
        if (v != self.toolbar.arrangedSubviews.firstObject)
            v.hidden = compact;
    NSString *label = zh ? @"历史" : @"History";
    NSMutableArray *groups = [NSMutableArray arrayWithObject:@[ @"", label ]];
    [groups addObjectsFromArray:page[@"lists"] ?: @[]];
    NSMutableArray *options = [NSMutableArray array];
    __weak TapKeyboard *weak = self;
    for (NSArray<NSString *> *group in groups) {
        if (group.count != 2)
            continue;
        NSString *identifier = group.firstObject;
        UIAction *action = [UIAction actionWithTitle:group.lastObject
                                               image:nil
                                          identifier:nil
                                             handler:^(__unused UIAction *a) {
                                                 weak.active = identifier;
                                                 [weak refreshRows];
                                             }];
        if ([identifier isEqual:self.active]) {
            label = group.lastObject;
            action.state = UIMenuElementStateOn;
        }
        [options addObject:action];
    }
    self.heading.menu = [UIMenu menuWithChildren:options];
    [self.heading setTitle:[label stringByAppendingString:@" ▾"] forState:UIControlStateNormal];
    UILabel *empty = [UILabel new];
    empty.text = page ? (zh ? @"没有可粘贴的文本" : @"No text to paste")
                      : (zh ? @"请先打开 Tap2V，再刷新" : @"Open Tap2V, then refresh");
    empty.textAlignment = NSTextAlignmentCenter;
    empty.textColor = UIColor.secondaryLabelColor;
    empty.font = [UIFont systemFontOfSize:14];
    self.table.backgroundView = self.items.count ? nil : empty;
    [self.table reloadData];
}
- (void)refreshRows {
    NSUInteger token = ++self.revision;
    NSString *active = self.active ?: @"";
    NSString *group = [NSBundle.mainBundle objectForInfoDictionaryKey:@"Tap2VGroup"];
    NSURL *url = [NSFileManager.defaultManager containerURLForSecurityApplicationGroupIdentifier:group];
    NSURL *root = [url URLByAppendingPathComponent:@"Tap2V" isDirectory:YES];
    if (!root) {
        self.items = @[];
        [self.table reloadData];
        [self.heading setTitle:self.zh ? @"共享容器不可用" : @"App Group unavailable"
                      forState:UIControlStateNormal];
        return;
    }
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        char *raw = tv_keyboard(root.fileSystemRepresentation, active.UTF8String);
        NSDictionary *values =
            raw ? [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:raw length:strlen(raw)]
                                                  options:0
                                                    error:nil]
                : nil;
        tv_keyboard_free(raw);
        dispatch_async(dispatch_get_main_queue(), ^{
            if (token == self.revision && self.view.window)
                [self showPage:values];
        });
    });
}
- (NSInteger)tableView:(UITableView *)table numberOfRowsInSection:(NSInteger)section {
    return self.items.count;
}
- (UITableViewCell *)tableView:(UITableView *)table cellForRowAtIndexPath:(NSIndexPath *)position {
    UITableViewCell *cell = [table dequeueReusableCellWithIdentifier:@"clip"];
    if (!cell)
        cell = [[UITableViewCell alloc] initWithStyle:UITableViewCellStyleDefault reuseIdentifier:@"clip"];
    UIListContentConfiguration *content = cell.defaultContentConfiguration;
    content.text = self.items[position.row];
    content.textProperties.numberOfLines = 1;
    cell.contentConfiguration = content;
    return cell;
}
- (void)tableView:(UITableView *)table didSelectRowAtIndexPath:(NSIndexPath *)position {
    [table deselectRowAtIndexPath:position animated:YES];
    if (position.row < self.items.count)
        [self.textDocumentProxy insertText:self.items[position.row]];
}
@end
