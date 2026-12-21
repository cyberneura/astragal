// Catches Objective-C exceptions that AppKit throws while handling events. The caller is `objc_exception.rs`.
//
// tao overrides -sendEvent: of TaoApp (a subclass of NSApplication) and TaoWindow (a subclass of
// NSWindow) with Rust `extern "C"` functions, and calls [super sendEvent:] from inside them. In a normal
// Cocoa app, an NSException that AppKit throws while handling an event is just caught and reported by
// -[NSApplication run], but here Rust aborts the moment it tries to cross tao's Rust frames
// ("panic in a function that cannot unwind").
//
// This replaces the implementations of NSApplication and NSWindow themselves, where tao's super calls
// land, and catches the exception here before it reaches the Rust frames. After catching it, it logs
// the exception and lets the event loop continue.
// NSWindow is wrapped too because TaoWindow's -sendEvent:, and the path where TaoApp sends Cmd keyUp
// events straight to the window with [keyWindow sendEvent:], do not go through NSApplication's
// -sendEvent:.
//
// Only exceptions that reach the replaced implementation without passing through Rust frames can be
// caught. An exception thrown by AppKit called from a Rust callback in between (an objc2 method etc.)
// aborts in that frame before it gets here (release uses panic = "abort", so it aborts even in the
// `extern "C-unwind"` methods that objc2's define_class! generates).
//
// objc2::exception::catch is not used. It calls the closure through a Rust trampoline, so Rust frames
// sit between the thrower and the catcher (a panic = "abort" build aborts there).

#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static IMP original_app_send_event = NULL;
static IMP original_window_send_event = NULL;
static char *log_path = NULL;

// Rewrite the file once it grows beyond this (so that an exception thrown repeatedly without
// crashing does not fill the disk)
static const unsigned long long LOG_LIMIT_BYTES = 1024 * 1024;

static void report(NSString *where, NSString *name, NSString *reason, NSArray *symbols) {
    NSString *version =
        [[NSBundle mainBundle] objectForInfoDictionaryKey:@"CFBundleShortVersionString"] ?: @"?";
    NSString *entry = [NSString
        stringWithFormat:@"%@ Astragal %@: uncaught %@ in -[%@ sendEvent:]: %@\n%@\n\n", [NSDate date],
                         version, name, where, reason, [symbols componentsJoinedByString:@"\n"]];
    // -reportException: is not used. With NSApplicationCrashOnExceptions enabled, it crashes there
    NSLog(@"%@", entry);

    if (log_path == NULL) {
        return;
    }
    @try {
        NSString *dir = [[NSString stringWithUTF8String:log_path] stringByDeletingLastPathComponent];
        [[NSFileManager defaultManager] createDirectoryAtPath:dir
                                  withIntermediateDirectories:YES
                                                   attributes:nil
                                                        error:NULL];
        // NSFileManager's createFileAtPath: replaces the file through a temporary file, so it is not
        // used (some environments cannot create one)
        struct stat st;
        bool too_large = stat(log_path, &st) == 0 && (unsigned long long)st.st_size > LOG_LIMIT_BYTES;
        int fd = open(log_path, O_WRONLY | O_CREAT | O_CLOEXEC | (too_large ? O_TRUNC : O_APPEND), 0644);
        if (fd < 0) {
            return;
        }
        const char *bytes = [entry UTF8String];
        size_t left = strlen(bytes);
        while (left > 0) {
            ssize_t written = write(fd, bytes, left);
            if (written < 0) {
                if (errno == EINTR) {
                    continue;
                }
                break;
            }
            bytes += written;
            left -= (size_t)written;
        }
        close(fd);
    } @catch (id ignored) {
        // Failing to write the log must not stop the event loop
    }
}

static void call_guarded(NSString *where, IMP original, id self, SEL cmd, NSEvent *event) {
    @try {
        ((void (*)(id, SEL, NSEvent *))original)(self, cmd, event);
    } @catch (NSException *exception) {
        report(where, [exception name], [exception reason], [exception callStackSymbols]);
    } @catch (id other) {
        report(where, NSStringFromClass([other class]), [other description], [NSThread callStackSymbols]);
    }
}

static void guarded_app_send_event(id self, SEL cmd, NSEvent *event) {
    call_guarded(@"NSApplication", original_app_send_event, self, cmd, event);
}

static void guarded_window_send_event(id self, SEL cmd, NSEvent *event) {
    call_guarded(@"NSWindow", original_window_send_event, self, cmd, event);
}

static bool replace(Class cls, IMP *original, IMP guarded) {
    if (*original != NULL) {
        return true;
    }
    Method method = class_getInstanceMethod(cls, @selector(sendEvent:));
    if (method == NULL) {
        return false;
    }
    *original = method_setImplementation(method, guarded);
    return *original != NULL;
}

// Called once from the main thread at startup. Later calls do nothing. If log_file is NULL, output goes
// only to NSLog
bool astragal_guard_send_event(const char *log_file) {
    if (log_file != NULL && log_path == NULL) {
        log_path = strdup(log_file);
    }
    bool app = replace([NSApplication class], &original_app_send_event, (IMP)guarded_app_send_event);
    bool window = replace([NSWindow class], &original_window_send_event, (IMP)guarded_window_send_event);
    return app && window;
}
