#import <AppKit/AppKit.h>

bool alula_prefers_chinese(void) {
    NSString *language = NSLocale.preferredLanguages.firstObject;
    return language && [[[NSLocale componentsFromLocaleIdentifier:language]
        objectForKey:NSLocaleLanguageCode] isEqualToString:@"zh"];
}

void alula_install_window_menu(const char *title, bool bindMinimize) {
    NSString *name = [NSString stringWithUTF8String:title];
    NSMenu *menu = [NSApp.mainMenu itemWithTitle:name].submenu;
    // GPUI already registers "Window" with AppKit before we add the actions.
    if (!menu || [menu indexOfItemWithTarget:nil andAction:@selector(performMiniaturize:)] != -1) return;
    bool english = [name isEqualToString:@"Window"];

    // Use the responder chain for standard actions. Alula dispatches its
    // configurable full-screen shortcut, including after a rebind.
    [menu addItemWithTitle:(english ? @"Minimize" : @"最小化") action:@selector(performMiniaturize:)
             keyEquivalent:bindMinimize ? @"m" : @""];
    [menu addItemWithTitle:(english ? @"Zoom" : @"缩放") action:@selector(performZoom:) keyEquivalent:@""];
    [menu addItemWithTitle:(english ? @"Enter Full Screen" : @"进入全屏幕") action:@selector(toggleFullScreen:) keyEquivalent:@""];
    [menu addItem:NSMenuItem.separatorItem];
    [menu addItemWithTitle:(english ? @"Bring All to Front" : @"排在前面") action:@selector(arrangeInFront:) keyEquivalent:@""];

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
