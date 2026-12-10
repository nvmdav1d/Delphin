#import <AppKit/AppKit.h>
#import <FinderSync/FinderSync.h>

@interface DelphinFinderSync : FIFinderSync
@end

@implementation DelphinFinderSync

- (instancetype)init {
    self = [super init];
    if (self) {
        NSURL *root = [NSURL fileURLWithPath:@"/"];
        [FIFinderSyncController defaultController].directoryURLs = [NSSet setWithObject:root];
    }
    return self;
}

- (NSMenu *)menuForMenuKind:(FIMenuKind)menuKind {
    switch (menuKind) {
        case FIMenuKindContextualMenuForContainer:
        case FIMenuKindContextualMenuForItems:
        case FIMenuKindToolbarItemMenu: {
            NSMenu *menu = [[NSMenu alloc] initWithTitle:@""];
            NSMenuItem *openTab = [[NSMenuItem alloc] initWithTitle:@"Open in Delphin"
                                                             action:@selector(openFolderInDelphin:)
                                                      keyEquivalent:@""];
            [menu addItem:openTab];

            NSMenuItem *openWin = [[NSMenuItem alloc] initWithTitle:@"New Delphin Window Here"
                                                             action:@selector(openWindowInDelphin:)
                                                      keyEquivalent:@""];
            [menu addItem:openWin];
            return menu;
        }
        default:
            return nil;
    }
}

- (NSURL *)resolvedTargetDirectory {
    FIFinderSyncController *ctrl = [FIFinderSyncController defaultController];
    NSArray<NSURL *> *selected = [ctrl selectedItemURLs];
    NSURL *candidate = (selected.count > 0) ? selected.firstObject : [ctrl targetedURL];
    if (!candidate) {
        return nil;
    }
    BOOL isDir = NO;
    if ([[NSFileManager defaultManager] fileExistsAtPath:candidate.path isDirectory:&isDir] && !isDir) {
        return [candidate URLByDeletingLastPathComponent];
    }
    return candidate;
}

- (void)dispatchDelphinAction:(NSString *)host {
    NSURL *dir = [self resolvedTargetDirectory];
    if (!dir || !dir.path) {
        return;
    }
    NSURLComponents *comps = [[NSURLComponents alloc] init];
    comps.scheme = @"delphin";
    comps.host = host;
    comps.queryItems = @[ [NSURLQueryItem queryItemWithName:@"dir" value:dir.path] ];
    if (comps.URL) {
        [[NSWorkspace sharedWorkspace] openURL:comps.URL];
    }
}

- (IBAction)openFolderInDelphin:(id)sender {
    (void)sender;
    [self dispatchDelphinAction:@"open"];
}

- (IBAction)openWindowInDelphin:(id)sender {
    (void)sender;
    [self dispatchDelphinAction:@"new-window"];
}

@end
