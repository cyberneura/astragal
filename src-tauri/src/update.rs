//! Check for Updates… (tauri-plugin-updater, all in Rust: the webview has no updater permission).
//!
//! There is no automatic check. The item sits in the tray menu (macOS and Windows) and in the macOS
//! app menu; both are kept in step, since either can be open while an update runs.

#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tauri::menu::MenuItem;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogBuilder, MessageDialogButtons, MessageDialogKind,
};
use tauri_plugin_updater::UpdaterExt;

pub const MENU_ID: &str = "check_for_updates";
const IDLE_LABEL: &str = "Check for Updates…";
// The plugin has no timeout by default, so a stalled connection leaves the menu disabled for good.
// reqwest's timeout covers the whole request until the body is read, so the download one is long
// enough to finish on a slow line
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// The menu items double as the progress display: nothing else is on screen during the download,
/// and keeping them disabled stops a second run from starting
#[derive(Default)]
struct UpdateMenu {
    items: Mutex<Vec<MenuItem<tauri::Wry>>>,
    busy: AtomicBool,
}

/// Queued to the main thread without waiting. `set_text` from another thread waits for the main
/// thread, and while the tray menu is open (`popup_tray_menu` runs inside the event loop's
/// callback) that wait would hold up the download until the menu closes
fn show(app: &AppHandle, text: &str, enabled: bool) {
    let Some(state) = app.try_state::<UpdateMenu>() else {
        return;
    };
    let Ok(items) = state.items.lock().map(|items| items.clone()) else {
        return;
    };
    let text = text.to_string();
    let _ = app.run_on_main_thread(move || {
        for item in &items {
            let _ = item.set_text(&text);
            let _ = item.set_enabled(enabled);
        }
    });
}

fn finish(app: &AppHandle) {
    show(app, IDLE_LABEL, true);
    app.state::<UpdateMenu>()
        .busy
        .store(false, Ordering::Release);
}

/// The bundle to start again once the process has exited (set after an install)
#[cfg(target_os = "macos")]
static RELAUNCH: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn menu_item(app: &AppHandle) -> tauri::Result<MenuItem<tauri::Wry>> {
    let item = MenuItem::with_id(app, MENU_ID, IDLE_LABEL, true, None::<&str>)?;
    if app.try_state::<UpdateMenu>().is_none() {
        app.manage(UpdateMenu::default());
    }
    if let Ok(mut items) = app.state::<UpdateMenu>().items.lock() {
        items.push(item.clone());
    }
    Ok(item)
}

pub fn check(app: &AppHandle) {
    let Some(state) = app.try_state::<UpdateMenu>() else {
        return;
    };
    // Clicks queued before the items were disabled must not start a second run
    if state.busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // The items stay disabled until the result has been read, so a second check cannot queue
        // another sheet behind it
        let (title, text, kind) = match run(&app).await {
            Ok(None) => {
                finish(&app);
                return;
            }
            Ok(Some(text)) => ("You're up to date", text, MessageDialogKind::Info),
            Err(text) => ("Could not update Astragal", text, MessageDialogKind::Error),
        };
        show(&app, IDLE_LABEL, false);
        message(&app, text).title(title).kind(kind).show({
            let app = app.clone();
            move |_| {
                follow_main_after_dialog(&app);
                finish(&app);
            }
        });
    });
}

/// A sheet on main, like the ⌘Q question (quit.rs): main is shown first, also when the item was
/// chosen from the tray with main hidden. Without a parent, macOS shows a CFUserNotification system
/// alert that is not tied to any window (and can open on another display). main is put in the Dock
/// before the dialog is made, because rfd notes the activation policy when it makes the sheet and
/// puts that one back when the sheet closes
fn message(app: &AppHandle, text: String) -> MessageDialogBuilder<tauri::Wry> {
    let builder = app.dialog().message(text);
    match present_main(app) {
        Some(main) => builder.parent(&main),
        None => builder,
    }
}

fn present_main(app: &AppHandle) -> Option<WebviewWindow> {
    let main = app.get_webview_window("main")?;
    let (done, shown) = std::sync::mpsc::channel();
    let target = main.clone();
    // Runs inline when already on the main thread, so waiting here cannot deadlock
    app.run_on_main_thread(move || {
        let _ = crate::present_window(&target);
        let _ = target.unminimize();
        let _ = done.send(());
    })
    .ok()?;
    shown.recv().ok()?;
    Some(main)
}

/// rfd has put back the activation policy from when the sheet opened; main may have been hidden
/// meanwhile
fn follow_main_after_dialog(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || crate::follow_main_in_dock(&handle));
}

/// `Ok(Some(text))` is the "up to date" message; `Ok(None)` needs no dialog
async fn run(app: &AppHandle) -> Result<Option<String>, String> {
    show(app, "Checking for Updates…", false);

    // Outside a bundle (a dev run) the plugin would treat the executable's folder as the app and
    // replace it
    #[cfg(target_os = "macos")]
    let bundle = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok())
        .and_then(|exe| crate::cli::app_bundle(&exe))
        .ok_or("Updates can only be installed into Astragal.app.")?;

    // The installer starts the app again with its launch arguments, which cannot be replaced. A
    // command given with -e would run again unasked, so then Astragal is only closed
    #[cfg(windows)]
    let restarts = !launched_with_command();
    #[cfg(not(windows))]
    let restarts = true;

    let builder = app.updater_builder().timeout(CHECK_TIMEOUT);
    // The plugin starts the NSIS installer and calls process::exit itself, so the app's own
    // RunEvent::Exit cleanup never runs
    #[cfg(windows)]
    let builder = {
        let handle = app.clone();
        builder
            .on_before_exit(move || crate::agent_process::stop_all_and_wait(&handle))
            .restart_after_install(restarts)
    };
    let update = builder
        .build()
        .map_err(|e| format!("Could not check for updates: {e}"))?
        .check()
        .await
        .map_err(|e| format!("Could not check for updates: {e}"))?;
    let Some(mut update) = update else {
        let current = app.package_info().version.to_string();
        return Ok(Some(format!("Astragal {current} is the newest version.")));
    };

    let (question, button) = if restarts {
        (
            "Download it, install it and restart Astragal now? All terminal sessions will end.",
            "Install and Restart",
        )
    } else {
        (
            "Download it and install it now? Astragal closes and all terminal sessions end. \
             It does not restart on its own, because it was started with a command (-e).",
            "Install and Quit",
        )
    };
    let dialog = message(
        app,
        format!(
            "Astragal {} is available. You have {}.\n\n{question}",
            update.version, update.current_version
        ),
    )
    .title("A new version of Astragal is available")
    .buttons(MessageDialogButtons::OkCancelCustom(
        button.into(),
        "Later".into(),
    ));
    let install = tauri::async_runtime::spawn_blocking(move || dialog.blocking_show())
        .await
        .unwrap_or(false);
    follow_main_after_dialog(app);
    if !install {
        return Ok(None);
    }

    update.timeout = Some(DOWNLOAD_TIMEOUT);
    show(app, "Downloading Update…", false);
    let mut received: u64 = 0;
    let mut shown_percent = None;
    // On Windows this does not return when the installer starts (see `on_before_exit` above)
    update
        .download_and_install(
            |chunk, total| {
                received += chunk as u64;
                let Some(total) = total.filter(|t| *t > 0) else {
                    return;
                };
                let percent = (received * 100 / total).min(100);
                if shown_percent != Some(percent) {
                    shown_percent = Some(percent);
                    show(app, &format!("Downloading Update… {percent}%"), false);
                }
            },
            || show(app, "Installing Update…", false),
        )
        .await
        .map_err(|e| format!("Could not install Astragal {}: {e}", update.version))?;

    // restart() relaunches with the launch arguments: a command given with -e would run again
    // unasked, and a launch at login would come back hidden in the menu bar. Exit through the
    // event loop instead (the agents are stopped on the way), then start the bundle again without
    // arguments (`relaunch_after_exit`)
    #[cfg(target_os = "macos")]
    if let Ok(mut relaunch) = RELAUNCH.lock() {
        *relaunch = Some(bundle);
        app.exit(0);
        return Ok(None);
    }
    app.restart();
}

#[cfg(windows)]
fn launched_with_command() -> bool {
    crate::cli::parse(std::env::args()).is_ok_and(|parsed| parsed.exec.is_some())
}

/// Called from RunEvent::Exit, after the agents have stopped. LaunchServices starts the updated
/// bundle as a new process (a child of this one would look like a launch from a terminal to `cli`)
#[cfg(target_os = "macos")]
pub fn relaunch_after_exit(app: &AppHandle) {
    let Some(bundle) = RELAUNCH
        .lock()
        .ok()
        .and_then(|mut relaunch| relaunch.take())
    else {
        return;
    };
    // The plugin keeps the single-instance socket until after this handler; the new process would
    // hand its launch to this exiting one and quit
    tauri_plugin_single_instance::destroy(app);
    if let Err(e) = std::process::Command::new("/usr/bin/open")
        .arg("-n")
        .arg("-a")
        .arg(&bundle)
        .spawn()
    {
        eprintln!("astragal: could not start {} again: {e}", bundle.display());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn relaunch_after_exit(_app: &AppHandle) {}
