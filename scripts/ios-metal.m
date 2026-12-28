// Included in the temporary simulator workload only. Never reads the clipboard or frame pixels.
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <stdatomic.h>

enum { kMax = 3000 };
static _Atomic(double) frameStart[kMax];
static _Atomic(double) frameValues[kMax][5];
static _Atomic unsigned frameToken;

void tv_timing_begin(unsigned i, double elapsed) {
    if (i < kMax)
        atomic_store(&frameStart[i], CACurrentMediaTime() - elapsed);
}

// Arm at GPUI paint, not when the key or clipboard event is issued.
void tv_timing_arm(unsigned i) {
    if (i < kMax)
        atomic_store(&frameToken, i + 1);
}

void tv_timing_observe(const void *commands) {
    unsigned token = atomic_exchange(&frameToken, 0);
    if (token < 1 || token > kMax)
        return;
    unsigned i = token - 1;
    double start = atomic_load(&frameStart[i]);
    double expected = 0;
    if (start == 0 || !atomic_compare_exchange_strong(&frameValues[i][0], &expected,
                                                       (CACurrentMediaTime() - start) * 1000))
        return;
    id<MTLCommandBuffer> buffer = (__bridge id<MTLCommandBuffer>)commands;
    [buffer addCompletedHandler:^(id<MTLCommandBuffer> completed) {
      double dt = (CACurrentMediaTime() - start) * 1000;
      atomic_store(&frameValues[i][1], dt);
      double begin = completed.GPUStartTime;
      double end = completed.GPUEndTime;
      if (begin > 0)
          atomic_store(&frameValues[i][2], (begin - start) * 1000);
      if (end > 0)
          atomic_store(&frameValues[i][3], (end - start) * 1000);
      atomic_store(&frameValues[i][4], (double)completed.status);
    }];
}

double tv_timing_value(unsigned i, unsigned channel) {
    if (i >= kMax || channel >= 5)
        return 0;
    return atomic_load(&frameValues[i][channel]);
}
