// Compile this file twice. The standalone receiver links only AppKit.
// The QA host includes the same adapter code as the distribution build.
#ifdef TV_STANDALONE_RECEIVER
#import <AppKit/AppKit.h>
#else
#import "../crates/tap2v/native/macos.m"
#endif

static int consumeFixture(NSPasteboard *input, unsigned sample, const char *fixtureRoot) {
    @autoreleasepool {
        if (!input || ![input.name hasPrefix:@"app.tap2v.qa."] || !NSThread.isMainThread)
            return 1;
        NSInteger generation = input.changeCount;
        if (sample == 3) {
            NSArray<NSURL *> *files =
                [input readObjectsForClasses:@[NSURL.class] options:@{NSPasteboardURLReadingFileURLsOnlyKey : @YES}];
            if (files.count != 2 || !files[0].isFileURL || !files[1].isFileURL ||
                ![files[0].lastPathComponent isEqual:@"第一 项.txt"] ||
                ![files[1].lastPathComponent isEqual:@"Second 🦀.pdf"])
                return 2;
            NSString *directory = [NSString stringWithUTF8String:fixtureRoot];
            for (NSURL *url in files) {
                NSString *path = [directory stringByAppendingPathComponent:url.lastPathComponent];
                if (![url.path isEqual:path])
                    return 9;
                NSData *actual = [NSData dataWithContentsOfURL:url];
                if (![actual isEqual:[url.lastPathComponent dataUsingEncoding:NSUTF8StringEncoding]])
                    return 10;
            }
            return generation == input.changeCount ? 0 : 3;
        }
        NSTextView *view = [[NSTextView alloc] initWithFrame:NSMakeRect(0, 0, 400, 120)];
        view.richText = YES;
        view.smartInsertDeleteEnabled = NO;
        view.string = @"前旧值后";
        view.selectedRange = NSMakeRange(1, 2);
        if (sample == 1 && ([input.types containsObject:NSPasteboardTypeRTF] ||
                            [input.types containsObject:NSPasteboardTypeHTML]))
            return 4;
        // Exercise native type negotiation for RTF and plain text. The HTML
        // case specifically emulates a destination requesting public.html.
        BOOL inserted = sample == 2 ? [view readSelectionFromPasteboard:input type:NSPasteboardTypeHTML]
                                    : [view readSelectionFromPasteboard:input];
        if (!inserted)
            return 5;
        if (![view.string isEqual:sample == 2 ? @"前中文 Bold 🦀后" : @"前Tap2V Bold后"])
            return 6;
        NSRange word = [view.string rangeOfString:@"Bold"];
        NSFontManager *fonts = NSFontManager.sharedFontManager;
        for (NSUInteger i = 1; i < NSMaxRange(word); i++) {
            NSFont *font = [view.textStorage attribute:NSFontAttributeName atIndex:i effectiveRange:NULL];
            BOOL bold = font && ([fonts traitsOfFont:font] & NSBoldFontMask);
            if (bold != (sample != 1 && NSLocationInRange(i, word)))
                return 7;
        }
        return generation == input.changeCount ? 0 : 8;
    }
}

#ifdef TV_STANDALONE_RECEIVER
// The pipe carries sequence numbers only. The text must cross NSPasteboard
// in both directions. Reject skipped, duplicate and out-of-order requests.
static int runStream(NSPasteboard *input) {
    if (![input.name hasPrefix:@"app.tap2v.qa."] || !NSThread.isMainThread)
        return 14;
    NSTextView *view = [[NSTextView alloc] initWithFrame:NSMakeRect(0, 0, 400, 120)];
    view.richText = NO;
    view.smartInsertDeleteEnabled = NO;
    view.allowsUndo = NO;
    NSInteger previous = input.changeCount;
    for (uint32_t next = 0; next < 4000; next = next == 0 ? 1000 : next == 1999 ? 3000 : next + 1) {
        @autoreleasepool {
            uint32_t token;
            if (fread(&token, sizeof(token), 1, stdin) != 1 || CFSwapInt32LittleToHost(token) != next)
                return 15;
            if (next != 0) {
                unsigned source = next < 2000 ? next : 1999 - next % 9;
                NSString *seed = [NSString stringWithFormat:@"fixture %07u", source];
                NSString *text = [seed stringByPaddingToLength:1024 withString:@"x" startingAtIndex:0];
                if (next < 2000) {
                    [input clearContents];
                    if (![input writeObjects:@[text]])
                        return 16;
                } else {
                    // A pipe message can arrive before this process sees
                    // the new pasteboard generation. Both the wait and the
                    // first insertion attempt are inside the measured interval.
                    for (unsigned attempt = 0; input.changeCount == previous; ++attempt) {
                        if (attempt >= 5000)
                            return 20;
                        [NSThread sleepForTimeInterval:0.0001];
                    }
                    NSInteger generation = input.changeCount;
                    view.string = @"前后";
                    view.selectedRange = NSMakeRange(1, 0);
                    BOOL inserted = [view readSelectionFromPasteboard:input type:NSPasteboardTypeString];
                    BOOL exact = [view.string isEqual:[NSString stringWithFormat:@"前%@后", text]];
                    BOOL stable = generation == input.changeCount;
                    if (!inserted || !exact || !stable) {
                        // Never log clipboard bytes or the text of either control.
                        BOOL boardMatches = [[input stringForType:NSPasteboardTypeString] isEqual:text];
                        fprintf(stderr, "AppKit stream %u inserted=%d exact=%d unchanged=%d matches=%d\n",
                                next, inserted, exact, stable, boardMatches);
                        return 17;
                    }
                }
            }
            previous = input.changeCount;
            if (fwrite(&token, sizeof(token), 1, stdout) != 1 || fflush(stdout) != 0)
                return 18;
        }
    }
    return 0;
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        if (argc != 4)
            return 11;
        NSString *name = [NSString stringWithUTF8String:argv[1]];
        if (![name hasPrefix:@"app.tap2v.qa."])
            return 12;
        [NSApplication.sharedApplication setActivationPolicy:NSApplicationActivationPolicyProhibited];
        NSPasteboard *input = [NSPasteboard pasteboardWithName:name];
        if (strcmp(argv[2], "--stream") == 0)
            return strcmp(argv[3], "1") == 0 ? runStream(input) : 19;
        return consumeFixture(input, (unsigned)atoi(argv[2]), argv[3]);
    }
}
#else
static NSPasteboard *original;
int tv_qa_capture_pacing(void) {
    NSWindowOcclusionState visible = NSWindowOcclusionStateVisible;
    return !canPresentCapture(2., 1., 1., 75, 0) &&
           !canPresentCapture(2., 1.95, 1., 75, visible) &&
           !canPresentCapture(2., 1., 1.990, 75, visible) &&
           canPresentCapture(2., 1., 1.986, 75, visible) &&
           canPresentCapture(2., 1., 1.990, 120, visible) &&
           !canPresentCapture(2., 1., 1.990, 0, visible) &&
           canPresentCapture(2., 1., 1.980, 0, visible);
}

const char *tv_qa_destination_name(void) {
    if (!testing || original || !board || [board.name isEqual:NSPasteboardNameGeneral])
        return NULL;
    original = board;
    NSString *name = [@"app.tap2v.qa." stringByAppendingString:NSUUID.UUID.UUIDString];
    board = [NSPasteboard pasteboardWithName:name];
    return board.name.UTF8String;
}

void tv_qa_end_destination(void) {
    if (testing && original) {
        [board releaseGlobally];
        board = original;
        original = nil;
    }
}

int tv_qa_consume(unsigned sample, const char *fixtureRoot) {
    return testing && original ? consumeFixture(board, sample, fixtureRoot) : 13;
}
#endif
