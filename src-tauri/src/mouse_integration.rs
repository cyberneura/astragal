//! Mouse integration ON / OFF (CYBERNEURA-DEV-1262).
//!
//! When ON (the default), clicks and drags are sent to the application when vim / tmux etc. request
//! mouse reporting (as xterm does by default). When OFF, the mouse is not sent to the application,
//! and dragging selects a range that can be copied. The frontend (`src/mouse-integration.ts`) is what
//! actually stops mouse reporting; this module holds the single app-wide state and the menu check
//! marks.
//!
//! The state is kept in memory only (it goes back to ON on restart), because the intended use is to
//! turn it off temporarily only when you want to select a range.
//!
//! It can be toggled from three places: the tab bar button (`set_mouse_integration`), the tray menu
//! and the macOS app menu (View). All of them go through `set`, which keeps the check marks and the
//! notification to all windows (main / small) in sync.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

use tauri::{menu::CheckMenuItem, AppHandle, Emitter, Manager, Wry};

/// Event sent to all windows when the state changes. The payload is the new state (bool)
pub const CHANGED_EVENT: &str = "mouse-integration-changed";

/// Id of the tray menu item
pub const TRAY_MENU_ID: &str = "mouse_integration";

/// Id of the app menu (View) item. It is separate from the tray's because the menu event handler
/// receives events from both the app menu and the tray menu (with the same id, a single selection
/// would toggle twice and end up back where it was)
#[cfg(target_os = "macos")]
pub const APP_MENU_ID: &str = "app_mouse_integration";

pub const MENU_LABEL: &str = "Mouse Integration";

pub struct MouseIntegrationState {
    enabled: AtomicBool,
    /// Menu items whose check marks are kept in sync (tray). The app menu item is looked up by `set`
    /// from `AppHandle::menu` (the app menu may be created before the State)
    items: Mutex<Vec<CheckMenuItem<Wry>>>,
}

impl Default for MouseIntegrationState {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            items: Mutex::new(Vec::new()),
        }
    }
}

pub fn is_enabled(app: &AppHandle) -> bool {
    app.try_state::<MouseIntegrationState>()
        .is_none_or(|state| state.enabled.load(Ordering::SeqCst))
}

/// Adds a menu item to the items whose check mark is kept in sync
pub fn register_item(app: &AppHandle, item: CheckMenuItem<Wry>) {
    if let Some(state) = app.try_state::<MouseIntegrationState>() {
        if let Ok(mut items) = state.items.lock() {
            items.push(item);
        }
    }
}

pub fn set(app: &AppHandle, enabled: bool) {
    let Some(state) = app.try_state::<MouseIntegrationState>() else {
        return;
    };
    state.enabled.store(enabled, Ordering::SeqCst);
    // A check item flips its own check mark on click, so bring all of them, including the selected one,
    // back in line with the state
    if let Ok(items) = state.items.lock() {
        for item in items.iter() {
            let _ = item.set_checked(enabled);
        }
    }
    #[cfg(target_os = "macos")]
    sync_app_menu(app, enabled);
    if let Err(e) = app.emit(CHANGED_EVENT, enabled) {
        eprintln!("astragal: failed to notify the mouse integration change: {e}");
    }
}

pub fn toggle(app: &AppHandle) {
    set(app, !is_enabled(app));
}

#[cfg(target_os = "macos")]
fn sync_app_menu(app: &AppHandle, enabled: bool) {
    let Some(menu) = app.menu() else {
        return;
    };
    let Ok(items) = menu.items() else {
        return;
    };
    for item in items {
        if let Some(found) = item.as_submenu().and_then(|sub| sub.get(APP_MENU_ID)) {
            if let Some(check) = found.as_check_menuitem() {
                let _ = check.set_checked(enabled);
            }
        }
    }
}

#[tauri::command]
pub fn mouse_integration(app: AppHandle) -> bool {
    is_enabled(&app)
}

#[tauri::command]
pub fn set_mouse_integration(app: AppHandle, enabled: bool) {
    set(&app, enabled);
}
