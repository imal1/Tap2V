// User-initiated macOS services. No clipboard access, system dictionary export
// or learning of typed words. The Rust draft is the only editable document.
#import <AVFAudio/AVFAudio.h>

static AVSpeechSynthesizer *speaker;
static NSUInteger speechGeneration;
static void stopSpeech(void) {
    speechGeneration++;
    [speaker stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    speaker = nil;
}
static BOOL speakDraft(NSString *text) {
    if (!text.length || testing)
        return NO;
    stopSpeech();
    NSUInteger generation = speechGeneration;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (generation != speechGeneration)
            return;
        speaker = [AVSpeechSynthesizer new];
        AVSpeechUtterance *utterance = [AVSpeechUtterance speechUtteranceWithString:text];
        utterance.voice = [AVSpeechSynthesisVoice voiceWithLanguage:AVSpeechSynthesisVoice.currentLanguageCode];
        [speaker speakUtterance:utterance];
    });
    return YES;
}

// Return one issue at a time. The result carries UTF-16 offsets relative to the
// explicitly selected fragment, never a copy of the full document.
static NSArray *firstIssue(NSString *text, NSArray<NSTextCheckingResult *> *results,
                           NSInteger tag, NSOrthography *orthography) {
    for (NSTextCheckingResult *match in results) {
        NSRange r = match.range;
        if (!r.length || r.location >= text.length || r.length > text.length - r.location)
            continue;
        NSArray *options = nil;
        if (match.resultType == NSTextCheckingTypeSpelling) {
            options = [NSSpellChecker.sharedSpellChecker guessesForWordRange:r
                                                                   inString:text
                                                                   language:orthography.dominantLanguage
                                                     inSpellDocumentWithTag:tag];
        } else if (match.resultType == NSTextCheckingTypeGrammar) {
            NSDictionary *detail = match.grammarDetails.firstObject;
            NSValue *offset = detail[NSGrammarRange];
            if (offset) {
                NSRange sub = offset.rangeValue;
                if (!sub.length || sub.location >= r.length || sub.length > r.length - sub.location)
                    continue;
                r = NSMakeRange(r.location + sub.location, sub.length);
            }
            options = detail[NSGrammarCorrections];
        } else if (match.replacementString) {
            options = @[ match.replacementString ];
        } else {
            continue;
        }
        NSMutableArray *choices = [NSMutableArray array];
        for (NSString *suggestion in options) {
            if (suggestion.length <= 4096 && ![suggestion isEqualToString:[text substringWithRange:r]] &&
                ![choices containsObject:suggestion])
                [choices addObject:suggestion];
            if (choices.count == 3)
                break;
        }
        return @[ @(r.location), @(r.length), choices ];
    }
    return @[];
}
static BOOL checkDraft(NSDictionary *args) {
    NSString *text = args[@"text"];
    NSNumber *token = args[@"token"];
    if (!text.length || !token)
        return NO;
    NSTextCheckingTypes types = [args[@"substitute"] boolValue]
                                    ? NSTextCheckingTypeReplacement | NSTextCheckingTypeQuote |
                                          NSTextCheckingTypeDash
                                    : NSTextCheckingTypeSpelling | NSTextCheckingTypeGrammar;
    // Let the editor repaint before connecting to the system spell checker.
    dispatch_async(dispatch_get_main_queue(), ^{
        NSSpellChecker *checker = NSSpellChecker.sharedSpellChecker;
        NSInteger tag = NSSpellChecker.uniqueSpellDocumentTag;
        [checker requestCheckingOfString:text
                                   range:NSMakeRange(0, text.length)
                                   types:types
                                 options:nil
                   inSpellDocumentWithTag:tag
                       completionHandler:^(NSInteger request, NSArray<NSTextCheckingResult *> *matches,
                                           NSOrthography *orthography, NSInteger count) {
            dispatch_async(dispatch_get_main_queue(), ^{
                NSArray *issue = firstIssue(text, matches, tag, orthography);
                [checker closeSpellDocumentWithTag:tag];
                NSData *data = [NSJSONSerialization dataWithJSONObject:@[ token, issue.count ? issue : NSNull.null ]
                                                                options:0 error:NULL];
                if (data)
                    emit([@"writing:" stringByAppendingString:[[NSString alloc] initWithData:data
                                                                                     encoding:NSUTF8StringEncoding]]);
            });
        }];
    });
    return YES;
}
