// Shows a user notification and reports a click on it. The caller is `notify.rs`.
//
// NSUserNotificationCenter is deprecated. Its successor, UNUserNotificationCenter, throws in a process
// without a bundle and needs permission to be asked for first. This one is still what
// tauri-plugin-notification uses (through mac-notification-sys). That crate only reports a click to a
// thread blocked for as long as the notification stays in Notification Center, polling it meanwhile.
//
// Built without ARC, like exception_guard.m.

#import <AppKit/AppKit.h>
#include <stdbool.h>

#pragma clang diagnostic ignored "-Wdeprecated-declarations"

typedef void (*astragal_click_handler)(const char *identifier);

static astragal_click_handler click_handler = NULL;

@interface AstragalNotificationDelegate : NSObject <NSUserNotificationCenterDelegate>
@end

@implementation AstragalNotificationDelegate

// Shown also while Astragal is in front: the tab may be in a window that is hidden
- (BOOL)userNotificationCenter:(NSUserNotificationCenter *)center
     shouldPresentNotification:(NSUserNotification *)notification {
    return YES;
}

- (void)userNotificationCenter:(NSUserNotificationCenter *)center
       didActivateNotification:(NSUserNotification *)notification {
    const char *identifier = [notification.identifier UTF8String];
    if (identifier != NULL && click_handler != NULL) {
        click_handler(identifier);
    }
    [center removeDeliveredNotification:notification];
}

@end

// Called on the main thread. Returns false when there is no notification center (no bundle).
bool astragal_notify(const char *identifier, const char *title, const char *body,
                     astragal_click_handler clicked) {
    @autoreleasepool {
        if ([[NSBundle mainBundle] bundleIdentifier] == nil) {
            return false;
        }
        NSUserNotificationCenter *center = [NSUserNotificationCenter defaultUserNotificationCenter];
        if (center == nil) {
            return false;
        }
        click_handler = clicked;
        // The center does not retain its delegate, so it is never released
        static AstragalNotificationDelegate *delegate = nil;
        if (delegate == nil) {
            delegate = [[AstragalNotificationDelegate alloc] init];
        }
        center.delegate = delegate;

        NSString *name = [NSString stringWithUTF8String:identifier];
        // Delivering an identifier again only updates the old one in place, without a banner
        for (NSUserNotification *old in center.deliveredNotifications) {
            if ([old.identifier isEqualToString:name]) {
                [center removeDeliveredNotification:old];
            }
        }
        NSUserNotification *notification = [[[NSUserNotification alloc] init] autorelease];
        notification.identifier = name;
        notification.title = [NSString stringWithUTF8String:title];
        notification.informativeText = [NSString stringWithUTF8String:body];
        notification.hasActionButton = NO;
        [center deliverNotification:notification];
        return true;
    }
}
