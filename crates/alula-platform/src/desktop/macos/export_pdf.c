// Core Text uses system fallback fonts for mixed Chinese and Latin text.
// This worker-only path never creates an AppKit view or opens a network URL.
#include <CoreGraphics/CoreGraphics.h>
#include <CoreText/CoreText.h>
#include <errno.h>
#include <unistd.h>

typedef struct {
    const UInt8 *bytes;
    size_t len;
    uint32_t style;
} TextRun;

typedef struct {
    int fd;
    size_t remaining;
    bool failed;
} Output;

static size_t write_pdf(void *context, const void *buffer, size_t count) {
    Output *output = context;
    if (output->failed || count > output->remaining) {
        output->failed = true;
        return 0;
    }
    size_t done = 0;
    while (done < count) {
        ssize_t n = write(output->fd, (const char *)buffer + done, count - done);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) {
            output->failed = true;
            break;
        }
        done += (size_t)n;
    }
    output->remaining -= done;
    return done;
}

static CTFramesetterRef layout(const TextRun *runs, size_t count) {
    // Keep this order in sync with PdfStyle in pdf.rs.
    const CFStringRef names[] = { CFSTR("Helvetica"), CFSTR("Helvetica-Bold"),
        CFSTR("Helvetica-Oblique"), CFSTR("Menlo"), CFSTR("Helvetica-Bold"),
        CFSTR("Helvetica-Bold"), CFSTR("Helvetica-Bold") };
    const CGFloat sizes[] = { 12, 12, 12, 11, 23, 18, 15 };
    const size_t styles = sizeof(sizes) / sizeof(sizes[0]);
    CTFontRef fonts[sizeof(sizes) / sizeof(sizes[0])] = {0};
    CFMutableAttributedStringRef text = CFAttributedStringCreateMutable(NULL, 0);
    if (!text) return NULL;
    CTFramesetterRef setter = NULL;
    CGFloat spacing = 4;
    CTParagraphStyleSetting setting = { kCTParagraphStyleSpecifierLineSpacingAdjustment,
        sizeof(spacing), &spacing };
    CTParagraphStyleRef paragraph = CTParagraphStyleCreate(&setting, 1);
    if (!paragraph) goto done;
    for (size_t i = 0; i < count; ++i) {
        const TextRun run = runs[i];
        if (run.style >= styles) goto done;
        if (!fonts[run.style])
            fonts[run.style] = CTFontCreateWithName(names[run.style], sizes[run.style], NULL);
        if (!fonts[run.style]) goto done;
        CFStringRef piece = CFStringCreateWithBytes(NULL, run.bytes, run.len, kCFStringEncodingUTF8, false);
        if (!piece) goto done;
        CFIndex end = CFAttributedStringGetLength(text);
        CFAttributedStringReplaceString(text, CFRangeMake(end, 0), piece);
        CFAttributedStringSetAttribute(text, CFRangeMake(end, CFStringGetLength(piece)),
                                       kCTFontAttributeName, fonts[run.style]);
        CFRelease(piece);
    }
    CFAttributedStringSetAttribute(text, CFRangeMake(0, CFAttributedStringGetLength(text)),
                                   kCTParagraphStyleAttributeName, paragraph);
    setter = CTFramesetterCreateWithAttributedString(text);
done:
    if (paragraph) CFRelease(paragraph);
    for (size_t i = 0; i < styles; ++i) if (fonts[i]) CFRelease(fonts[i]);
    CFRelease(text);
    return setter;
}

bool alula_pdf_export(int fd, const TextRun *runs, size_t count, size_t utf16_length) {
    Output output = {fd, 64 * 1024 * 1024, false};
    const CGDataConsumerCallbacks callbacks = {write_pdf, NULL};
    CGDataConsumerRef consumer = CGDataConsumerCreate(&output, &callbacks);
    if (!consumer) return false;
    CGRect paper = CGRectMake(0, 0, 595, 842);
    CGPathRef page = CGPathCreateWithRect(CGRectInset(paper, 52, 52), NULL);
    CTFramesetterRef setter = layout(runs, count);
    CGContextRef ctx = CGPDFContextCreate(consumer, &paper, NULL);
    size_t offset = 0;
    if (ctx) {
        for (unsigned i = 0; page && setter && !output.failed && i < 256 && offset < utf16_length; ++i) {
            CTFrameRef frame = CTFramesetterCreateFrame(setter, CFRangeMake(offset, 0), page, NULL);
            if (!frame) break;
            CFRange visible = CTFrameGetVisibleStringRange(frame);
            if (visible.length > 0) {
                CGPDFContextBeginPage(ctx, NULL);
                CGContextSetTextMatrix(ctx, CGAffineTransformIdentity);
                CTFrameDraw(frame, ctx);
                CGPDFContextEndPage(ctx);
                offset += visible.length;
            }
            CFRelease(frame);
            if (visible.length <= 0) break;
        }
        CGPDFContextClose(ctx);
        CGContextRelease(ctx);
    }
    if (setter) CFRelease(setter);
    if (page) CGPathRelease(page);
    CGDataConsumerRelease(consumer);
    return offset == utf16_length && !output.failed;
}
