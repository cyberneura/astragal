//! Keeps Objective-C exceptions that AppKit throws while handling events from crashing the app (macOS).
//!
//! tao overrides `-[TaoApp sendEvent:]` and `-[TaoWindow sendEvent:]` with Rust `extern "C"` functions and
//! calls `[super sendEvent:]` from inside them. When an NSException thrown by AppKit tries to cross this frame,
//! Rust aborts with "panic in a function that cannot unwind". In a normal Cocoa app it is an exception that
//! `-[NSApplication run]` just catches and reports.
//!
//! The catching is done by `macos/exception_guard.m` (Objective-C `@try`). The reason is at the top of that file.
//! Caught exceptions are recorded in the file chosen by `crash_log.rs`
//! (`~/Library/Logs/Astragal/exceptions.log`) and in Console.app.

use std::path::Path;

extern "C" {
    fn astragal_guard_send_event(log_file: *const std::ffi::c_char) -> bool;
}

/// Replaces `-sendEvent:` of NSApplication and NSWindow with implementations that catch exceptions.
/// Called from the main thread before the event loop starts. If log_file is None, output goes only to Console.app
pub fn guard_send_event(log_file: Option<&Path>) {
    use std::os::unix::ffi::OsStrExt;
    let path = log_file.and_then(|p| std::ffi::CString::new(p.as_os_str().as_bytes()).ok());
    // SAFETY: called from the main thread right after startup. Later calls do nothing. Strings are copied inside
    let installed = unsafe { astragal_guard_send_event(path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr())) };
    if !installed {
        eprintln!("astragal: could not install the Objective-C exception guard");
    }
}

#[cfg(test)]
mod tests {
    // Rust cannot verify that exceptions are caught (that needs an NSApplication that dispatches events).
    // This only checks that the .m is linked and that the replacement methods can be found
    #[test]
    fn guard_send_event_installs_on_nsapplication_and_nswindow() {
        // Arrange / Act
        let installed = unsafe { super::astragal_guard_send_event(std::ptr::null()) };

        // Assert
        assert!(installed);
    }
}
