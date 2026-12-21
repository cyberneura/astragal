//! ⌘Q asks before quitting (macOS only; ported from cyberneura/dagscape's `quit.rs` by way of
//! cyberneura/flashcap).
//!
//! - ⌘Q shows a "Quit Astragal?" sheet on the main window (shown first if it is hidden, also when
//!   ⌘Q was pressed in the popover). Quit, or a second ⌘Q in the main window while the sheet is up,
//!   quits. Every terminal session ends with the app, so a slip of the finger next to ⌘W must not
//!   take them all down.
//! - Choosing `Quit Astragal` in the app menu with the mouse quits without asking.
//!
//! The Dock's Quit, logging out and shutting down go through `terminate:` and are not affected.

use std::ptr::{null_mut, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSWindow};
use tauri::menu::MenuItem;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

pub const MENU_ID: &str = "app_menu_quit";

/// kVK_ANSI_Q: the Q position, which is Q in the QWERTY layer that non-Latin layouts switch to
/// while ⌘ is held
const KEY_CODE_Q: u16 = 12;

/// Replaces the predefined Quit item, which sends `terminate:` straight to NSApp and cannot tell
/// a click from ⌘Q. It has no shortcut on purpose: a ⌘Q the monitor below does not see (a menu
/// being tracked, a monitor that failed to install) then does nothing instead of quitting
/// without asking.
pub fn menu_item(app: &AppHandle) -> tauri::Result<MenuItem<tauri::Wry>> {
    let label = format!("Quit {}", app.package_info().name);
    MenuItem::with_id(app, MENU_ID, label, true, None::<&str>)
}

/// Must run on the main thread. AppKit calls local monitors from `-[NSApplication sendEvent:]`,
/// on the main thread and before key equivalents reach the menu or the WebView, and returning
/// nil drops the event (so the terminal never sees ⌘Q either; it had no binding for it).
pub fn watch_command_q(app: &AppHandle) {
    let asking = Arc::new(AtomicBool::new(false));
    let app = app.clone();
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit hands the monitor a valid event for the duration of the call
        let key = unsafe { event.as_ref() };
        if !is_command_q(key) {
            return event.as_ptr();
        }
        // Holding ⌘Q must not answer the question it has just asked
        if key.isARepeat() {
            return null_mut();
        }
        let Some(main) = app.get_webview_window("main") else {
            // main is hidden, never destroyed; without it there is nowhere to ask
            return null_mut();
        };
        if asking.load(Ordering::Acquire) {
            // main was hidden (Cmd+H) with the question on it: bring it back with its sheet
            // instead of leaving a ⌘Q that does nothing
            if !main.is_visible().unwrap_or(true) {
                let _ = crate::present_window(&main);
                return null_mut();
            }
            // The answer to the sheet reaches `ask`'s callback on another thread after the sheet
            // has closed. A ⌘Q in between must not count as agreeing to a sheet the user has just
            // cancelled, so the second ⌘Q quits only while the sheet is still on main, and only
            // when it was pressed in main or its sheet (a ⌘Q in the popover has not seen it)
            if has_sheet(&main) == Some(true) && sent_to(key, &main) {
                app.exit(0);
            }
        } else if has_sheet(&main) != Some(true) {
            // A sheet that is already up (a save panel) would hide this one behind it, and a
            // second ⌘Q would then quit without the question ever being seen
            asking.store(true, Ordering::Release);
            ask(&app, &main, asking.clone());
        }
        null_mut()
    });
    // SAFETY: called on the main thread (from setup); the handler returns the event or nil
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler)
    };
    match monitor {
        // The monitor has to live as long as the app, so its token is never released
        Some(monitor) => std::mem::forget(monitor),
        None => eprintln!("astragal: could not watch for ⌘Q; only the Quit menu items quit"),
    }
}

/// Reads the character ⌘ produces, as the menu does: without modifiers, "Dvorak - QWERTY ⌘" gives
/// `'` on the Q key and `q` on the X key. Layouts whose ⌘ layer is not ASCII are matched by position.
fn is_command_q(event: &NSEvent) -> bool {
    let held = event.modifierFlags()
        & (NSEventModifierFlags::Command
            | NSEventModifierFlags::Shift
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Control);
    // Shift-⌘Q is the system's Log Out and Option-⌘Q is AppKit's Quit and Keep Windows
    if held != NSEventModifierFlags::Command {
        return false;
    }
    match event.characters().map(|chars| chars.to_string()) {
        Some(chars) if chars.is_ascii() => chars.eq_ignore_ascii_case("q"),
        _ => event.keyCode() == KEY_CODE_Q,
    }
}

/// Whether the key event went to the window or to a sheet on it
fn sent_to(event: &NSEvent, window: &WebviewWindow) -> bool {
    // The monitor runs on the main thread (see `watch_command_q`)
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Ok(pointer) = window.ns_window() else {
        return false;
    };
    let Some(target) = event.window(mtm) else {
        return false;
    };
    let is_window = |w: &NSWindow| std::ptr::eq(w as *const NSWindow, pointer as *const NSWindow);
    is_window(&*target)
        || target
            .sheetParent()
            .is_some_and(|parent| is_window(&*parent))
}

/// Whether the window has a sheet on it
pub fn has_sheet(window: &WebviewWindow) -> Option<bool> {
    let pointer = window.ns_window().ok()?;
    // SAFETY: ns_window() returns the window's live NSWindow, and this runs on the main thread
    let window = unsafe { &*(pointer as *const NSWindow) };
    Some(window.attachedSheet().is_some())
}

fn ask(app: &AppHandle, main: &WebviewWindow, asking: Arc<AtomicBool>) {
    // Shown (and put in the Dock) before the dialog is made: rfd notes the activation policy when
    // it makes the sheet and puts that one back when the sheet closes
    if crate::present_window(main).is_err() {
        asking.store(false, Ordering::Release);
        return;
    }
    let _ = main.unminimize();
    let name = app.package_info().name.clone();
    let app = app.clone();
    app.dialog()
        .message("All terminal sessions will end. Press ⌘Q again to quit.")
        .title(format!("Quit {name}?"))
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Quit".into(),
            "Cancel".into(),
        ))
        // A sheet on main; without a parent rfd shows a system alert that is not tied to the
        // window and can open on another display
        .parent(main)
        .show({
            let app = app.clone();
            move |quit| {
                // After Quit, `asking` stays set while the app exits, so a ⌘Q on the way does
                // not open the sheet again
                if quit {
                    app.exit(0);
                    return;
                }
                asking.store(false, Ordering::Release);
                // rfd has put back the policy from when the sheet opened; main may have been
                // hidden meanwhile, so follow main's visibility again
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if let Some(main) = handle.get_webview_window("main") {
                        let shown = main.is_visible().unwrap_or(false);
                        crate::dock_follows(&main, shown);
                    }
                });
            }
        });
}
