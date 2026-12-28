// Feed the shipping URL delegate synthetic responses. Never resume a network task.
#import "../crates/tap2v/native/macos.m"

void tap2v_wake(void) {}
bool tap2v_drop_allowed(const void *bytes, size_t len) { return false; }

static BOOL accepts(TitleRequest *delegate, NSURLSession *session, NSURLSessionDataTask *task,
                    NSInteger code, NSString *mime) {
    NSHTTPURLResponse *response =
        [[NSHTTPURLResponse alloc] initWithURL:[NSURL URLWithString:delegate.link]
                                    statusCode:code
                                   HTTPVersion:@"HTTP/1.1"
                                  headerFields:@{@"Content-Type" : mime}];
    __block NSInteger result = -1;
    [delegate URLSession:session dataTask:task didReceiveResponse:response
       completionHandler:^(NSURLSessionResponseDisposition value) {
           result = value;
       }];
    return result == NSURLSessionResponseAllow;
}

static BOOL checkTail(TitleRequest *delegate, NSUInteger tail) {
    NSData *start = [@"<title>测试 &amp; 📋</title><body>" dataUsingEncoding:NSUTF8StringEncoding];
    NSData *emoji = [@"📋" dataUsingEncoding:NSUTF8StringEncoding];
    NSMutableData *page = start.mutableCopy;
    NSUInteger bodyLength = 65536 - start.length - tail;
    [page appendData:[[@"" stringByPaddingToLength:bodyLength withString:@"x" startingAtIndex:0]
                         dataUsingEncoding:NSUTF8StringEncoding]];
    [page appendData:emoji];
    [page appendData:[@"</body>" dataUsingEncoding:NSUTF8StringEncoding]];
    // Split in the first Chinese character, then deliver past the requested range.
    NSURLSession *session = [NSURLSession sessionWithConfiguration:NSURLSessionConfiguration.ephemeralSessionConfiguration];
    NSURLSessionDataTask *transfer = [session dataTaskWithURL:[NSURL URLWithString:delegate.link]];
    delegate.buffer = [NSMutableData data];
    for (NSData *chunk in @[ [page subdataWithRange:NSMakeRange(0, 8)],
                             [page subdataWithRange:NSMakeRange(8, page.length - 8)] ])
        [delegate URLSession:session dataTask:transfer didReceiveData:chunk];
    if (delegate.buffer.length != 65536 ||
        (transfer.state != NSURLSessionTaskStateCanceling && transfer.state != NSURLSessionTaskStateCompleted))
        return NO;
    events = [NSMutableArray array];
    [delegate URLSession:session task:transfer didCompleteWithError:nil];
    if (events.count != 1 || ![events.firstObject hasPrefix:@"title:"])
        return NO;
    NSData *payload = [[events.firstObject substringFromIndex:6] dataUsingEncoding:NSUTF8StringEncoding];
    NSArray *result = [NSJSONSerialization JSONObjectWithData:payload options:0 error:nil];
    return [result isEqual:@[ delegate.identifier, delegate.link, @"测试 & 📋" ]];
}

int main(void) {
    @autoreleasepool {
        TitleRequest *delegate = [TitleRequest new];
        delegate.identifier = @"fixture";
        delegate.link = @"https://fixture.example/help";
        NSURL *url = [NSURL URLWithString:delegate.link];
        NSURLSession *session = [NSURLSession sessionWithConfiguration:NSURLSessionConfiguration.ephemeralSessionConfiguration];
        NSURLSessionDataTask *task = [session dataTaskWithURL:url];
        if (!accepts(delegate, session, task, 200, @"text/html; charset=UTF-8") ||
            !accepts(delegate, session, task, 206, @"application/xhtml+xml") ||
            accepts(delegate, session, task, 401, @"text/html") || accepts(delegate, session, task, 302, @"text/html") ||
            accepts(delegate, session, task, 200, @"application/json"))
            return 1;
        puts("test title_http_response_filter ... ok");
        __block BOOL refused = NO;
        NSURLRequest *next = [NSURLRequest requestWithURL:[NSURL URLWithString:@"https://next.example/"]];
        NSHTTPURLResponse *redirect = [[NSHTTPURLResponse alloc] initWithURL:url statusCode:302 HTTPVersion:@"HTTP/1.1"
                                                               headerFields:@{@"Location" : next.URL.absoluteString}];
        [delegate URLSession:session task:task willPerformHTTPRedirection:redirect newRequest:next
           completionHandler:^(NSURLRequest *request) {
               refused = request == nil;
           }];
        [session invalidateAndCancel];
        if (!refused)
            return 2;
        puts("test title_redirect_not_followed ... ok");
        for (NSUInteger n = 0; n < 4; ++n) {
            if (!checkTail(delegate, n))
                return 3;
            printf("test title_range_with_%lu_trailing_utf8_bytes ... ok\n", (unsigned long)n);
        }
        puts("Title response checks complete");
    }
    return 0;
}
