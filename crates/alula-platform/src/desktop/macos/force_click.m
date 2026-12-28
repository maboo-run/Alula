// GPUI 0.2 does not forward NSEvent pressure. Observe only the current
// app-local press, and let the normal GPUI mouse-up perform one action.
#import <AppKit/AppKit.h>

static id monitor;
static bool deep;
static void disarm(void) {
    if (monitor) [NSEvent removeMonitor:monitor];
    monitor = nil;
}

void alula_begin_pressure(void) {
    disarm();
    deep = false;
    NSEvent *down = NSApp.currentEvent;
    if (down.type != NSEventTypeLeftMouseDown || !down.window) return;
    NSInteger window = down.windowNumber;
    [[[NSPressureConfiguration alloc] initWithPressureBehavior:NSPressureBehaviorPrimaryDeepClick] set];
    NSEventMask mask = NSEventMaskPressure | (1ULL << NSEventTypeQuickLook)
        | NSEventMaskLeftMouseDown | NSEventMaskLeftMouseUp;
    monitor = [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent *(NSEvent *e) {
        if (e.type == NSEventTypeLeftMouseDown || e.type == NSEventTypeLeftMouseUp) {
            if (e.type == NSEventTypeLeftMouseDown || e.windowNumber != window) deep = false;
            disarm();
        } else if (e.windowNumber == window &&
                   (e.type == NSEventTypeQuickLook || (e.type == NSEventTypePressure && e.stage >= 2))) {
            deep = true;
            return nil;
        }
        return e;
    }];
}

bool alula_take_pressure(void) {
    disarm();
    bool result = deep;
    deep = false;
    return result;
}
