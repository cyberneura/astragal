use std::sync::Mutex;
use tauri::{LogicalSize, Manager, WebviewWindow};

/// Some only while the chat pane is open. It holds the width actually added when it was opened, and closing
/// narrows by exactly that much. Using the chat's width at close time (shrunk by CSS or changed by dragging)
/// would not match the basis used when opening, and the window width would drift with every open and close
#[derive(Default)]
pub struct ChatWindowState(Mutex<Option<f64>>);

/// Do not narrow below this when closing the chat. Keep in sync with minWidth in tauri.conf.json
const MIN_WINDOW_WIDTH: f64 = 480.0;

/// Changes the window width as the chat pane opens and closes. Opening widens it by `width` (the chat's
/// width, up to the screen width), and closing narrows it by exactly what opening added, returning it to the
/// width before opening. Dragging the divider while open only changes the split inside the window. `width`
/// is only used when opening. The width is not changed while maximized or full screen (if the pane was
/// opened then, closing does not narrow it either).
#[tauri::command]
pub fn set_chat_open(window: WebviewWindow, open: bool, width: f64) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Agent chat is only available in the main window".into());
    }
    if open && !(width.is_finite() && width > 0.0) {
        return Err(format!("Invalid chat width: {width}"));
    }
    let state = window.state::<ChatWindowState>();
    let mut added = state.0.lock().map_err(|e| e.to_string())?;
    if open == added.is_some() {
        return Ok(());
    }
    let fixed = window.is_maximized().map_err(|e| e.to_string())?
        || window.is_fullscreen().map_err(|e| e.to_string())?;
    if fixed {
        *added = open.then_some(0.0);
        return Ok(());
    }
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let target = if open {
        let max = window
            .current_monitor()
            .map_err(|e| e.to_string())?
            .map(|m| m.size().to_logical::<f64>(m.scale_factor()).width)
            .unwrap_or(f64::INFINITY);
        (size.width + width).min(max).max(size.width)
    } else {
        (size.width - added.unwrap_or(0.0)).max(MIN_WINDOW_WIDTH).min(size.width)
    };
    window
        .set_size(LogicalSize::new(target, size.height))
        .map_err(|e| e.to_string())?;
    *added = open.then_some(target - size.width);
    Ok(())
}
