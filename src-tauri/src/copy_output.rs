//! Copy Last Output (CYBERNEURA-DEV-1769): copies the output of the last finished command.
//!
//! The frontend knows where that output is (`src/command-marks.ts`). This module has the menu items' side,
//! which has to pick a window, and the writing to the clipboard.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager, WebviewWindow, WindowEvent};

/// Event that asks one window to copy from its active tab. The payload is the time in milliseconds since 1970: macOS
/// suspends the page of a window hidden for long, and a copy made when it wakes up would replace a newer clipboard
const REQUESTED_EVENT: &str = "copy-last-output";

/// Id of the tray menu item
pub const TRAY_MENU_ID: &str = "copy_last_output";

/// Id of the app menu (View) item. Separate from the tray's, since the handlers receive the events of both menus
#[cfg(target_os = "macos")]
pub const APP_MENU_ID: &str = "app_copy_last_output";

pub const MENU_LABEL: &str = "Copy Last Output";

/// Whether the popover (small), not main, was the last terminal window to have the focus. The tray menu takes
/// the focus away (and the popover hides), so the window in use cannot be looked up when an item is chosen
#[derive(Default)]
pub struct CopyOutputState {
    small_was_last: AtomicBool,
}

/// Follows the focus of a terminal window (main or small)
pub fn track_focus(win: &WebviewWindow) {
    let app = win.app_handle().clone();
    let is_small = win.label() == "small";
    win.on_window_event(move |event| {
        if let WindowEvent::Focused(true) = event {
            app.state::<CopyOutputState>()
                .small_was_last
                .store(is_small, Ordering::Relaxed);
        }
    });
}

/// Asks the window the user was in last
pub fn request(app: &AppHandle) {
    let small = app
        .state::<CopyOutputState>()
        .small_was_last
        .load(Ordering::Relaxed);
    let label = if small { "small" } else { "main" };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    if let Err(e) = app.emit_to(label, REQUESTED_EVENT, now) {
        eprintln!("astragal: failed to request the last output: {e}");
    }
}

/// Writes to the clipboard from here, because the webview's Clipboard API refuses without a key press or click in
/// the page (WebKit) or without the focus (WebView2), and a menu item gives it neither.
#[tauri::command]
pub fn copy_text(window: WebviewWindow, text: String) -> Result<(), String> {
    if !matches!(window.label(), "main" | "small") {
        return Err("only a terminal window can copy".into());
    }
    arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.set_text(text))
        .map_err(|e| e.to_string())
}
