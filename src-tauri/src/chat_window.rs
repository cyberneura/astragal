use std::sync::Mutex;
use tauri::{LogicalSize, Manager, WebviewWindow};

/// チャットペインを開いている間だけ Some。中身は開いた時に実際に広げた幅で、閉じる時はちょうど
/// その分だけ狭める。閉じる時のチャットの幅 (CSS で縮んだ幅やドラッグ後の幅) を使うと、
/// 開いた時と基準が揃わず、開閉を繰り返すたびにウインドウの幅がずれていく
#[derive(Default)]
pub struct ChatWindowState(Mutex<Option<f64>>);

/// チャットを閉じる時にこれより狭くしない。tauri.conf.json の minWidth と揃える
const MIN_WINDOW_WIDTH: f64 = 480.0;

/// チャットペインの開閉に合わせてウインドウの幅を変える。開く時は `width` (チャットの幅) だけ
/// 広げ (画面の幅まで)、閉じる時は開いた時に広げた分だけ狭めて、開く前の幅に戻す。
/// 開いている間の境界線のドラッグはウインドウの中の配分だけを変える。`width` は開く時だけ使う。
/// 最大化・フルスクリーン中は幅を変えない (その間に開いたら、閉じる時も狭めない)。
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
