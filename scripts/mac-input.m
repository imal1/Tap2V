// Only linked by the QA feature. Operates exclusively on Tap2V's own GPUI
// input client, with no synthetic events, clipboard access or focus changes.
#import <AppKit/AppKit.h>

static id<NSTextInputClient> inputClient(NSView *view) {
    if ([view conformsToProtocol:@protocol(NSTextInputClient)])
        return (id<NSTextInputClient>)view;
    for (NSView *child in view.subviews) {
        id<NSTextInputClient> client = inputClient(child);
        if (client)
            return client;
    }
    return nil;
}

static int compose(id<NSTextInputClient> client) {
    if (!client)
        return 3;
    NSRange current = NSMakeRange(NSNotFound, 0);
    if (!NSEqualRanges(client.selectedRange, NSMakeRange(0, 0)))
        return 4;
    NSRect rect = [client firstRectForCharacterRange:NSMakeRange(0, 0) actualRange:NULL];
    if (rect.size.height <= 0 || rect.size.width <= 0) {
        NSLog(@"Tap2V input rectangle %@", NSStringFromRect(rect));
        return 5;
    }
    [client insertText:@"A🦀" replacementRange:current];
    if (!NSEqualRanges(client.selectedRange, NSMakeRange(3, 0)))
        return 6;
    [client setMarkedText:@"pin" selectedRange:NSMakeRange(3, 0) replacementRange:current];
    if (!client.hasMarkedText || !NSEqualRanges(client.markedRange, NSMakeRange(3, 3)))
        return 7;
    [client setMarkedText:[[NSAttributedString alloc] initWithString:@"pinyin"]
            selectedRange:NSMakeRange(6, 0)
         replacementRange:current];
    if (!NSEqualRanges(client.selectedRange, NSMakeRange(9, 0)) ||
        !NSEqualRanges(client.markedRange, NSMakeRange(3, 6)))
        return 8;
    [client insertText:[[NSAttributedString alloc] initWithString:@"拼音"] replacementRange:current];
    if (client.hasMarkedText || !NSEqualRanges(client.selectedRange, NSMakeRange(5, 0)))
        return 9;
    [client insertText:@"首" replacementRange:NSMakeRange(0, 1)];
    NSRange actual = current;
    // gpui-fast updates actualRange when the requested range needs clipping.
    NSAttributedString *value = [client attributedSubstringForProposedRange:NSMakeRange(0, 8)
                                                                 actualRange:&actual];
    if (![value.string isEqualToString:@"首🦀拼音"] || !NSEqualRanges(actual, NSMakeRange(0, 5)))
        return 10;
    return 1;
}

// Defer until GPUI returns its mutable borrows to the main run loop.
int tv_qa_ime(int64_t number) {
    static int result;
    if (!NSThread.isMainThread)
        return 11;
    if (number < 0)
        return result;
    NSWindow *window = [NSApp windowWithWindowNumber:(NSInteger)number];
    if (!window || ![window.title isEqualToString:@"Tap2V"])
        return 2;
    result = 0;
    dispatch_async(dispatch_get_main_queue(), ^{
        result = compose(inputClient(window.contentView));
    });
    return 0;
}
