#pragma once
#import <AppKit/AppKit.h>

// Only the visible drop strip receives native drags. The GPUI list keeps its
// own file, tab and item reordering interactions everywhere else.
extern bool tap2v_drop_allowed(const void *bytes, size_t len);
static NSDictionary *pendingDrop;
@interface TVInspectDrop : NSView <NSDraggingDestination>
@property(nonatomic, strong) NSDictionary *rules;
@property(nonatomic, strong) NSNumber *max;
- (BOOL)collect:(NSPasteboard *)input notify:(BOOL)notify;
@end
@implementation TVInspectDrop
- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender {
    return (sender.draggingSourceOperationMask & NSDragOperationCopy) ? NSDragOperationCopy
                                                                      : NSDragOperationNone;
}
- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    return [self collect:sender.draggingPasteboard notify:YES];
}
- (BOOL)collect:(NSPasteboard *)input notify:(BOOL)notify {
    @try {
        if (!self.rules || !input)
            return NO;
        NSDictionary *metadata = header(input);
        NSData *preflight = [NSJSONSerialization dataWithJSONObject:@[ self.rules, metadata ]
                                                            options:0
                                                              error:nil];
        if (!preflight || !tap2v_drop_allowed(preflight.bytes, preflight.length))
            return NO;
        NSDictionary *value = capture(input, @{@"max" : self.max, @"generation" : metadata[@"generation"]});
        if (!value)
            return NO;
        pendingDrop = value;
        if (notify)
            emit(@"inspect-drop");
        return YES;
    } @catch (__unused NSException *error) {
        return NO;
    }
}
@end

static TVInspectDrop *dropTarget;
static BOOL inspectorZone(NSDictionary *args) {
    [dropTarget removeFromSuperview];
    dropTarget = nil;
    pendingDrop = nil;
    if (![args[@"visible"] boolValue])
        return YES;
    NSView *parent = findPanel().contentView;
    if (!parent || !args[@"rules"] || !args[@"max"])
        return NO;
    NSRect area = parent.bounds;
    CGFloat height = 48;
    CGFloat top = parent.isFlipped ? 56 : area.size.height - 56 - height;
    dropTarget = [[TVInspectDrop alloc] initWithFrame:NSMakeRect(0, top, area.size.width, height)];
    dropTarget.autoresizingMask =
        NSViewWidthSizable | (parent.isFlipped ? NSViewMaxYMargin : NSViewMinYMargin);
    dropTarget.rules = args[@"rules"];
    dropTarget.max = args[@"max"];
    [dropTarget registerForDraggedTypes:@[
        NSPasteboardTypeString, NSPasteboardTypeRTF, NSPasteboardTypeRTFD, NSPasteboardTypeURL,
        NSPasteboardTypeFileURL, NSPasteboardTypeHTML, NSPasteboardTypePNG, NSPasteboardTypeTIFF,
        NSPasteboardTypePDF, NSPasteboardTypeColor, @"public.jpeg", @"com.apple.webarchive", @"public.data"
    ]];
    [parent addSubview:dropTarget positioned:NSWindowAbove relativeTo:nil];
    return YES;
}
