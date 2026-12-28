#import <AppKit/AppKit.h>

// GPUIView declines implicit window drags. Only a press on the title bar's
// empty space hands the original event to AppKit, never a drag across it.
void alula_drag_from_space(void *nativeView) {
    NSView *view = (__bridge NSView *)nativeView;
    NSWindow *window = view.window;
    NSEvent *event = NSApp.currentEvent;
    if (!window || event.window != window || event.type != NSEventTypeLeftMouseDown) return;
    // Do not reenter GPUI while its mouse callback still borrows the view.
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!(NSEvent.pressedMouseButtons & 1) || !window.visible ||
            (window.styleMask & NSWindowStyleMaskFullScreen)) return;
        [window performWindowDragWithEvent:event];
    });
}
