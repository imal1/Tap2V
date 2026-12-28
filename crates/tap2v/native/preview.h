#pragma once
#import <TargetConditionals.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ImageIO/ImageIO.h>

// Preview only. The original RTF bytes never pass through an encoder.
static NSArray *rtfPreview(NSDictionary *args) {
    NSData *data = [[NSData alloc] initWithBase64EncodedString:args[@"data"] options:0];
    if (!data.length || data.length > 2097152)
        return nil;
    NSAttributedString *s =
        [[NSAttributedString alloc] initWithData:data
                                         options:@{NSDocumentTypeDocumentAttribute : NSRTFTextDocumentType}
                              documentAttributes:nil
                                           error:nil];
    if (!s.length || s.length > 100000)
        return nil;
    NSMutableArray *pieces = [NSMutableArray array];
    [s enumerateAttributesInRange:NSMakeRange(0, s.length)
                          options:0
                       usingBlock:^(NSDictionary *attrs, NSRange range, BOOL *stop) {
                           if (pieces.count >= 2048) {
                               *stop = YES;
                               return;
                           }
                           NSNumber *color = nil;
                           BOOL bold = NO, italic = NO;
                           CGFloat r = 0, g = 0, b = 0;
#if TARGET_OS_OSX
                           NSFont *font = attrs[NSFontAttributeName];
                           bold = (font.fontDescriptor.symbolicTraits & NSFontDescriptorTraitBold) != 0;
                           italic = (font.fontDescriptor.symbolicTraits & NSFontDescriptorTraitItalic) != 0;
                           NSColor *ink = [attrs[NSForegroundColorAttributeName]
                               colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
                           if (ink) {
                               [ink getRed:&r green:&g blue:&b alpha:NULL];
#else
            UIFont *font = attrs[NSFontAttributeName];
            bold = (font.fontDescriptor.symbolicTraits & UIFontDescriptorTraitBold) != 0;
            italic = (font.fontDescriptor.symbolicTraits & UIFontDescriptorTraitItalic) != 0;
            UIColor *ink = attrs[NSForegroundColorAttributeName];
            if ([ink getRed:&r green:&g blue:&b alpha:NULL]) {
#endif
                               color = @(((int)round(r * 255) & 255) << 16 |
                                         ((int)round(g * 255) & 255) << 8 | ((int)round(b * 255) & 255));
                           }
                           [pieces addObject:@{
                               @"text" : [s.string substringWithRange:range],
                               @"color" : color ?: NSNull.null,
                               @"bold" : @(bold),
                               @"italic" : @(italic),
                               @"underline" : [attrs[NSUnderlineStyleAttributeName] integerValue] ? @YES
                                                                                                  : @NO,
                               @"strike" : [attrs[NSStrikethroughStyleAttributeName] integerValue] ? @YES
                                                                                                   : @NO
                           }];
                       }];
    return pieces.count >= 2048 ? nil : pieces;
}

// Render the first PDF page from the captured representation. Never open a
// file path found in clipboard content.
static NSString *pdfPreview(NSDictionary *args) {
    NSData *data = [[NSData alloc] initWithBase64EncodedString:args[@"data"] options:0];
    if (!data.length)
        return nil;
    CGDataProviderRef provider = CGDataProviderCreateWithCFData((__bridge CFDataRef)data);
    if (!provider)
        return nil;
    CGPDFDocumentRef doc = CGPDFDocumentCreateWithProvider(provider);
    CGDataProviderRelease(provider);
    if (!doc)
        return nil;
    CGPDFPageRef page = CGPDFDocumentGetPage(doc, 1);
    if (!page) {
        CGPDFDocumentRelease(doc);
        return nil;
    }
    CGRect pageSize = CGPDFPageGetBoxRect(page, kCGPDFCropBox);
    CGFloat w = pageSize.size.width, h = pageSize.size.height;
    if (CGPDFPageGetRotationAngle(page) % 180) {
        CGFloat tmp = w;
        w = h;
        h = tmp;
    }
    if (!isfinite(w) || !isfinite(h) || w <= 0 || h <= 0) {
        CGPDFDocumentRelease(doc);
        return nil;
    }
    CGFloat max = MIN(2048, MAX(64, [args[@"max"] doubleValue] ?: 1100));
    CGFloat scale = max / MAX(w, h);
    size_t width = MAX(1, round(w * scale)), height = MAX(1, round(h * scale));
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGContextRef ctx =
        CGBitmapContextCreate(NULL, width, height, 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    if (!ctx) {
        CGPDFDocumentRelease(doc);
        return nil;
    }
    CGRect bounds = CGRectMake(0, 0, width, height);
    CGContextSetRGBFillColor(ctx, 1, 1, 1, 1);
    CGContextFillRect(ctx, bounds);
    CGContextConcatCTM(ctx, CGPDFPageGetDrawingTransform(page, kCGPDFCropBox, bounds, 0, true));
    CGContextDrawPDFPage(ctx, page);
    CGImageRef image = CGBitmapContextCreateImage(ctx);
    CGContextRelease(ctx);
    CGPDFDocumentRelease(doc);
    if (!image)
        return nil;
    NSMutableData *png = [NSMutableData data];
    CGImageDestinationRef dest =
        CGImageDestinationCreateWithData((__bridge CFMutableDataRef)png, CFSTR("public.png"), 1, NULL);
    BOOL ok = NO;
    if (dest) {
        CGImageDestinationAddImage(dest, image, NULL);
        ok = CGImageDestinationFinalize(dest);
        CFRelease(dest);
    }
    CGImageRelease(image);
    return ok ? [png base64EncodedStringWithOptions:0] : nil;
}

// Inspect property lists as inert values. Never instantiate keyed archive objects.
// Also bound tree expansion: multiple references to one node in a binary plist
// could otherwise create a very large XML document.
static BOOL plistWithinBudget(id value, NSUInteger depth, NSInteger *remaining) {
    if (depth > 24 || (*remaining -= 32) < 0)
        return NO;
    if ([value isKindOfClass:NSArray.class]) {
        for (id child in value)
            if (!plistWithinBudget(child, depth + 1, remaining))
                return NO;
    } else if ([value isKindOfClass:NSDictionary.class]) {
        for (id key in value) {
            if (!plistWithinBudget(key, depth + 1, remaining) ||
                !plistWithinBudget(value[key], depth + 1, remaining))
                return NO;
        }
    } else if ([value isKindOfClass:NSString.class] || [value isKindOfClass:NSData.class]) {
        *remaining -= (NSInteger)[value length];
    } else if (![value isKindOfClass:NSNumber.class] && ![value isKindOfClass:NSDate.class]) {
        return NO;
    }
    return *remaining >= 0;
}
static NSString *plistPreview(NSDictionary *args) {
    NSData *data = [[NSData alloc] initWithBase64EncodedString:args[@"data"] options:0];
    if (!data.length || data.length > 262144)
        return nil;
    NSPropertyListFormat format = 0;
    id value = [NSPropertyListSerialization propertyListWithData:data options:0 format:&format error:nil];
    if (format != NSPropertyListXMLFormat_v1_0 && format != NSPropertyListBinaryFormat_v1_0)
        return nil;
    NSInteger remaining = 65536;
    if (!value || !plistWithinBudget(value, 0, &remaining))
        return nil;
    NSData *pretty = [NSPropertyListSerialization dataWithPropertyList:value
                                                                format:NSPropertyListXMLFormat_v1_0
                                                               options:0
                                                                 error:nil];
    return pretty ? [[NSString alloc] initWithData:pretty encoding:NSUTF8StringEncoding] : nil;
}
