#import <AppKit/AppKit.h>

// Finder can advertise the file name as text before the file URL. Only
// inspect real file items on a user paste, never parse arbitrary text as a path.
void alula_pasted_files(void *context, void (*visit)(void *, const char *)) {
    @autoreleasepool {
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        if (![board.types containsObject:NSPasteboardTypeFileURL]) return;
        NSArray *files = [board readObjectsForClasses:@[NSURL.class]
                                             options:@{NSPasteboardURLReadingFileURLsOnlyKey: @YES}];
        for (NSURL *file in files) {
            const char *path = file.fileSystemRepresentation;
            if (path) visit(context, path);
        }
    }
}
