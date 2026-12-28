// Only the current page is rasterized. The caller owns both buffers.
// ImageIO downsamples during decode, before allocating a full-size bitmap.
#include <CoreGraphics/CoreGraphics.h>
#include <ImageIO/ImageIO.h>
#include <math.h>
#include <string.h>

size_t alula_preview(const void *bytes, size_t len, bool pdf, size_t page,
                       unsigned char *out, int edge, size_t *width, size_t *height) {
    CGDataProviderRef provider = CGDataProviderCreateWithData(NULL, bytes, len, NULL);
    if (!provider) return 0;
    CGImageSourceRef src = NULL;
    CGImageRef image = NULL;
    CGPDFDocumentRef doc = NULL;
    CGPDFPageRef sheet = NULL;
    CGContextRef ctx = NULL;
    size_t count = 0;
    if (pdf) {
        doc = CGPDFDocumentCreateWithProvider(provider);
        if (!doc || !CGPDFDocumentIsUnlocked(doc)) goto done;
        sheet = CGPDFDocumentGetPage(doc, page);
        if (!sheet) goto done;
        CGRect box = CGPDFPageGetBoxRect(sheet, kCGPDFCropBox);
        CGFloat w = box.size.width, h = box.size.height;
        if (!isfinite(w) || !isfinite(h) || w <= 0 || h <= 0) goto done;
        if (CGPDFPageGetRotationAngle(sheet) % 180) {
            CGFloat t = h; h = w; w = t;
        }
        *width = fmax(1, round(w / fmax(w,h) * edge));
        *height = fmax(1, round(h / fmax(w,h) * edge));
    } else {
        src = CGImageSourceCreateWithDataProvider(provider, NULL);
        if (!src || !CGImageSourceGetCount(src)) goto done;
        CFNumberRef max = CFNumberCreate(NULL, kCFNumberIntType, &edge);
        if (!max) goto done;
        const void *keys[] = {kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize};
        const void *values[] = {kCFBooleanTrue, kCFBooleanTrue, max};
        CFDictionaryRef opts = CFDictionaryCreate(NULL, keys, values, 3, NULL, NULL);
        if (opts) {
            image = CGImageSourceCreateThumbnailAtIndex(src, 0, opts);
            CFRelease(opts);
        }
        CFRelease(max);
        if (!image) goto done;
        *width = CGImageGetWidth(image);
        *height = CGImageGetHeight(image);
    }
    if (!*width || !*height || *width > (size_t)edge || *height > (size_t)edge) goto done;
    CGColorSpaceRef rgb = CGColorSpaceCreateDeviceRGB();
    if (!rgb) goto done;
    ctx = CGBitmapContextCreate(out, *width, *height, 8, *width * 4, rgb,
                                kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst);
    CGColorSpaceRelease(rgb);
    if (!ctx) goto done;
    CGRect dest = CGRectMake(0, 0, *width, *height);
    if (sheet) {
        CGContextSetRGBFillColor(ctx, 1, 1, 1, 1);
        CGContextFillRect(ctx, dest);
        CGContextConcatCTM(ctx, CGPDFPageGetDrawingTransform(sheet, kCGPDFCropBox, dest, 0, true));
        CGContextDrawPDFPage(ctx, sheet);
        count = CGPDFDocumentGetNumberOfPages(doc);
    } else {
        CGContextDrawImage(ctx, dest, image);
        count = 1;
    }
done:
    if (ctx) CGContextRelease(ctx);
    if (image) CGImageRelease(image);
    if (src) CFRelease(src);
    if (doc) CGPDFDocumentRelease(doc);
    CGDataProviderRelease(provider);
    return count;
}
