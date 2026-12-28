#pragma once
#import <CoreGraphics/CoreGraphics.h>

// Source-space rectangles have been clipped to the crop area by Rust.
static void fillMarks(CGContextRef ctx, CGSize size, NSArray *marks, BOOL down) {
    CGContextSaveGState(ctx);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextSetFillColorSpace(ctx, space);
    CGColorSpaceRelease(space);
    for (NSArray *mark in marks) {
        if (mark.count != 5)
            continue;
        CGFloat l = floor([mark[0] doubleValue] * size.width / 10000.);
        CGFloat t = floor([mark[1] doubleValue] * size.height / 10000.);
        CGFloat r = ceil([mark[2] doubleValue] * size.width / 10000.);
        CGFloat b = ceil([mark[3] doubleValue] * size.height / 10000.);
        uint32_t c = [mark[4] unsignedIntValue];
        CGFloat channels[] = {((c >> 16) & 255) / 255., ((c >> 8) & 255) / 255., (c & 255) / 255.,
                              (c >> 24) / 255.};
        CGContextSetFillColor(ctx, channels);
        CGContextFillRect(ctx, CGRectMake(l, down ? t : size.height - b, r - l, b - t));
    }
    CGContextRestoreGState(ctx);
}
