#import <AppKit/AppKit.h>

void alula_install_window_menu(const char *title, bool bindMinimize) {
    NSString *name = [NSString stringWithUTF8String:title];
    NSMenu *menu = [NSApp.mainMenu itemWithTitle:name].submenu;
    if (!menu || NSApp.windowsMenu == menu) return;

    // Use the responder chain for standard actions. Alula dispatches its
    // configurable full-screen shortcut, including after a rebind.
    [menu addItemWithTitle:@"最小化" action:@selector(performMiniaturize:)
             keyEquivalent:bindMinimize ? @"m" : @""];
    [menu addItemWithTitle:@"缩放" action:@selector(performZoom:) keyEquivalent:@""];
    [menu addItemWithTitle:@"进入全屏幕" action:@selector(toggleFullScreen:) keyEquivalent:@""];
    [menu addItem:NSMenuItem.separatorItem];
    [menu addItemWithTitle:@"排在前面" action:@selector(arrangeInFront:) keyEquivalent:@""];

    // AppKit manages display and tiling commands. A menu rebuild can also
    // happen after the current window has already received its title.
    NSApp.windowsMenu = menu;
    for (NSWindow *window in NSApp.windows) {
        if ((window.visible || window.miniaturized) && !window.excludedFromWindowsMenu &&
            window.title.length) {
            [NSApp addWindowsItem:window title:window.title filename:NO];
        }
    }
}
