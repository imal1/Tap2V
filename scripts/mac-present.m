// Used only in the isolated macOS measurement build. Share the same command
// buffer observer as the iOS diagnostic and also track the exact drawable.
#ifndef TV_STANDALONE_RECEIVER
#import "ios-metal.m"

static _Atomic(double) marks[kMax][3];
static _Atomic(double) presented[kMax], notified[kMax];

#ifdef TV_FOLLOW_DRAWS
// Optional diagnostic only. After a tagged paint, subsequent Metal submissions
// to that same layer still show the current selection until the next event.
// No extra draw is requested and the original drawable keeps its own outcome.
enum { kMore = 64 };
typedef struct {
    _Atomic(double) encoded, display, notice;
} TVDraw;
static TVDraw draws[kMax][kMore];
static _Atomic unsigned activeDraw, extraCount[kMax];
static _Atomic(uintptr_t) drawLayer[kMax];

static uintptr_t layerIdentity(const void *surface) {
    return (uintptr_t)(__bridge void *)((__bridge id<CAMetalDrawable>)surface).layer;
}

static void observeAgain(const void *surface) {
    unsigned token = atomic_load(&activeDraw);
    if (!token || token > kMax)
        return;
    unsigned i = token - 1;
    if (atomic_load(&presented[i]) > 0 || !atomic_load(&drawLayer[i]) ||
        layerIdentity(surface) != atomic_load(&drawLayer[i]))
        return;
    unsigned n = atomic_fetch_add(&extraCount[i], 1);
    if (n >= kMore)
        return; // Report truncation to the reader and fail the run.
    double start = atomic_load(&frameStart[i]);
    TVDraw *draw = &draws[i][n];
    atomic_store(&draw->encoded, (CACurrentMediaTime() - start) * 1000);
    [(__bridge id<MTLDrawable>)surface addPresentedHandler:^(id<MTLDrawable> frame) {
      double now = CACurrentMediaTime(), time = frame.presentedTime;
      if (time > 0)
          atomic_store(&draw->display, (time - start) * 1000);
      atomic_store(&draw->notice, (now - start) * 1000);
    }];
}

// Dispatch the next command only after observing a visible drawable or the
// normal timeout. Do not charge the callback's delivery time as display time.
int tv_visible_done(unsigned i, int expired) {
    if (i >= kMax)
        return 0;
    unsigned count = atomic_load(&extraCount[i]);
    BOOL ready = expired || atomic_load(&presented[i]) > 0;
    for (unsigned n = 0; !ready && n < count && n < kMore; n++) {
        if (!atomic_load(&draws[i][n].notice))
            break;
        ready = atomic_load(&draws[i][n].display) > 0;
    }
    if (ready) {
        unsigned token = i + 1;
        atomic_compare_exchange_strong(&activeDraw, &token, 0);
    }
    return ready;
}

int tv_visible_read(unsigned i, unsigned n, double *values) {
    if (i >= kMax || atomic_load(&extraCount[i]) > kMore)
        return -1;
    if (n >= atomic_load(&extraCount[i]))
        return 0;
    TVDraw *draw = &draws[i][n];
    values[0] = atomic_load(&draw->encoded);
    values[2] = atomic_load(&draw->notice);
    values[1] = values[2] ? atomic_load(&draw->display) : 0;
    return 1;
}
#endif

void tv_present_stage(unsigned stage) {
    unsigned token = atomic_load(&frameToken);
    if (token && token <= kMax && stage < 3) {
        unsigned i = token - 1;
        double zero = 0, start = atomic_load(&frameStart[i]);
        if (start > 0)
            atomic_compare_exchange_strong(&marks[i][stage], &zero, (CACurrentMediaTime() - start) * 1000);
    }
}

void tv_present_observe(const void *commands, const void *surface) {
    unsigned token = atomic_load(&frameToken);
#ifdef TV_FOLLOW_DRAWS
    if (!token)
        observeAgain(surface);
#endif
    if (!token || token > kMax)
        return;
    unsigned i = token - 1;
    BOOL first = atomic_load(&frameValues[i][0]) == 0;
    tv_timing_observe(commands);
#ifdef TV_FOLLOW_DRAWS
    // A retained GPUI canvas can replay its old tag during another paint.
    // Only count it while the same operation still owns the layer.
    if (!first && atomic_load(&activeDraw) == token)
        observeAgain(surface);
#endif
    if (!first || atomic_load(&frameValues[i][0]) == 0)
        return;
#ifdef TV_FOLLOW_DRAWS
    atomic_store(&drawLayer[i], layerIdentity(surface));
    atomic_store(&activeDraw, token);
#endif
    double start = atomic_load(&frameStart[i]);
    id<MTLDrawable> drawable = (__bridge id<MTLDrawable>)surface;
    [drawable addPresentedHandler:^(id<MTLDrawable> frame) {
      double callback = CACurrentMediaTime();
      double time = frame.presentedTime;
      // A zero timestamp is an unpresented frame, never a latency of 0 ms.
      if (time > 0)
          atomic_store(&presented[i], (time - start) * 1000);
      atomic_store(&notified[i], (callback - start) * 1000);
    }];
}

double tv_present_value(unsigned i, unsigned channel) {
    if (i >= kMax)
        return 0;
    if (channel >= 7 && channel <= 9)
        return atomic_load(&marks[i][channel-7]);
    if (channel == 5)
        return atomic_load(&presented[i]);
    if (channel == 6)
        return atomic_load(&notified[i]);
    return tv_timing_value(i, channel);
}

int tv_present_ready(unsigned i) {
    return i < kMax && atomic_load(&notified[i]) > 0 && atomic_load(&frameValues[i][4]) != 0;
}
#endif
