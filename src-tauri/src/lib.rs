mod about;
mod activity;
mod agent_process;
mod ai;
mod ai_tools;
mod chat_window;
mod cli;
mod command_suggest;
mod config;
mod copy_output;
mod crash_log;
mod foreground;
mod mouse_integration;
mod notify;
#[cfg(target_os = "macos")]
mod objc_exception;
#[cfg(target_os = "macos")]
mod quit;
mod remote_drop;
mod settings;
mod shell_integration;
mod start_dir;
mod tab_summary;
mod update;

use base64::Engine;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{
    menu::{CheckMenuItem, CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewWindow,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

// ── Pty Session ──────────────────────────────────────────────────────────────

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Mutex<Box<dyn Write + Send>>,
    _child: Box<dyn ChildKiller + Send>,
    /// The PID the tab was started with (the shell)
    shell_pid: Option<u32>,
    /// Started with `-e`: the shell runs one command and exits, without ever showing a prompt
    #[cfg_attr(not(unix), allow(dead_code))]
    one_command: bool,
    /// The tab's name for notifications (`set_tab_name`)
    name: String,
    _integration: Option<shell_integration::Integration>,
}

struct AppState {
    sessions: Mutex<Vec<Option<PtySession>>>,
    next_tab_id: Mutex<u32>,
    config: config::LoadedConfig,
    /// The current font, theme and pane split. Saving in Settings replaces them without a restart
    /// (`config` stays as it was at startup; every other setting takes effect on restart)
    display: Mutex<config::DisplayConfig>,
    /// The config_override_command written in the file at startup (changing it needs a restart)
    startup_override_command: Option<String>,
    /// Warnings found after startup (such as failing to register a hotkey). Shown in the
    /// terminal together with the config warnings.
    warnings: Mutex<Vec<String>>,
    /// The position of the tray icon from its last event (physical pixels)
    tray_anchor: Mutex<Option<TrayAnchor>>,
    /// When the small window was hidden by blur. Used to decide the toggle on a tray click.
    blur_hidden_at: Mutex<Option<Instant>>,
    /// When a notification was last clicked (`reveal_tab`). Read on macOS only
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    notification_clicked_at: Mutex<Option<Instant>>,
    /// A flag to keep the blur caused by our own hide() out of the record.
    suppress_blur_record: AtomicBool,
    /// The last arrow position sent. Resent when the front end subscribed too late.
    last_anchor: Mutex<Option<PopoverAnchor>>,
    /// Requests from the command line (`-e` etc.) that have not become tabs yet.
    /// main's front end takes them out by passing the id to `create_terminal`
    launch_requests: Mutex<Vec<cli::LaunchRequest>>,
    next_launch_id: Mutex<u32>,
}

/// The tray icon's center x and its top and bottom y (global logical points)
#[derive(Debug, Clone, Copy)]
struct TrayAnchor {
    center_x: f64,
    top: f64,
    bottom: f64,
}

/// Which side of the tray icon the popover was shown on. Tells the front end which way the arrow points.
///
/// The macOS menu bar is at the top of the screen, so it is always `Below`. The Windows taskbar is
/// at the bottom by default, and then the popover goes above the icon (below it would run off the screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum PopoverSide {
    Below,
    Above,
}

/// The popover's position and its arrow position. Sent to the front end on every show, and resent if missed.
#[derive(Debug, Clone, Copy, Serialize)]
struct PopoverAnchor {
    /// The distance from the window's left edge to the tray icon's center (logical pixels)
    arrow_x: f64,
    /// The edge the arrow is on: the top edge for `Below`, the bottom edge for `Above`
    side: PopoverSide,
}

/// On Windows, how long the output must have been quiet before reporting that the shell exited.
/// If the reader thread has sent nothing for this long, the remaining output is taken as sent
const EXIT_OUTPUT_QUIET: Duration = Duration::from_millis(200);
/// The limit after which the exit is reported even if output has not stopped (for grandchild
/// processes that keep writing after the exit)
const EXIT_DRAIN_LIMIT: Duration = Duration::from_secs(5);
/// The menu bar height used when the tray icon position is unavailable (logical pixels)
const MENU_BAR_HEIGHT: f64 = 24.0;
/// The margin that keeps windows off the screen edges (logical pixels)
const SCREEN_EDGE_MARGIN: f64 = 8.0;
/// The grace period during which a show request right after a blur hide counts as "closing"
const BLUR_HIDE_GUARD: Duration = Duration::from_millis(250);
/// The allowed drift between the recorded tray event position and the current cursor (logical pixels).
/// Beyond it the cursor is taken to have moved after the event, and the anchor is not updated.
const CURSOR_DRIFT_TOLERANCE: f64 = 8.0;
/// The event sent to main / small when that window is shown
const WINDOW_SHOWN_EVENT: &str = "window-shown";
/// The event sent to main when a request to open a tab arrives from the command line
const LAUNCH_REQUESTED_EVENT: &str = "launch-requested";
use cli::MINIMIZED_ARG;

/// Whether to start resident in the menu bar only (launch at login).
/// A `--minimized` after `-e` is an argument of the command, so it does not count. If a request to
/// open a tab comes with it, main is shown so that the tab can be seen
fn launched_minimized<I: IntoIterator<Item = S>, S: AsRef<str>>(args: I) -> bool {
    cli::parse(args).is_ok_and(|parsed| parsed.minimized && !parsed.opens_tab())
}

// ── Commands ─────────────────────────────────────────────────────────────────

/// The config passed to the front end. Window settings are already applied on the Rust side, so
/// they are left out.
#[derive(Serialize)]
struct FrontendConfig {
    font: config::FontConfig,
    terminal: config::TerminalConfig,
    theme: BTreeMap<String, String>,
    /// The file name of the command to launch, used for tab labels
    shell_name: String,
    config_path: String,
    warning: Option<String>,
    /// Whether to offer Ask AI (Cmd+I). The other ai settings, such as the API key, are not passed
    /// to the webview
    ai_enabled: bool,
    /// Automatic tab names and summaries. The provider and API key are not passed to the webview
    tab_summary: FrontendTabSummary,
    /// Command suggestions on the Down key. The provider and API key are not passed to the webview
    command_suggest: FrontendCommandSuggest,
    agent_chat: config::AgentChatConfig,
    panes: config::PanesConfig,
    home_directory: String,
}

#[derive(Serialize)]
struct FrontendCommandSuggest {
    enabled: bool,
    context_turns: usize,
}

#[derive(Serialize)]
struct FrontendTabSummary {
    enabled: bool,
    display: config::TabSummaryDisplay,
    interval_seconds: u64,
}

#[tauri::command]
fn get_config(app: AppHandle) -> FrontendConfig {
    let state = app.state::<AppState>();
    let loaded = &state.config;
    let shell = loaded.config.shell.resolve_command();

    let mut warnings: Vec<String> = loaded.warning.clone().into_iter().collect();
    if let Ok(runtime) = state.warnings.lock() {
        warnings.extend(runtime.iter().cloned());
    }

    // Reopened windows (such as a reload after saving in Settings) also start with the current values
    let display = state
        .display
        .lock()
        .map(|display| display.clone())
        .unwrap_or_else(|_| config::DisplayConfig::from_config(&loaded.config));

    FrontendConfig {
        font: display.font,
        terminal: loaded.config.terminal.clone(),
        theme: display.theme,
        shell_name: shell_label(&shell),
        config_path: loaded.path.display().to_string(),
        warning: (!warnings.is_empty()).then(|| warnings.join("\n")),
        ai_enabled: loaded.config.ai.enabled,
        agent_chat: loaded.config.agent_chat.clone(),
        panes: display.panes,
        home_directory: dirs::home_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        command_suggest: FrontendCommandSuggest {
            enabled: loaded.config.command_suggest.enabled,
            context_turns: loaded
                .config
                .command_suggest
                .context_turns
                .min(command_suggest::MAX_TURNS),
        },
        tab_summary: FrontendTabSummary {
            enabled: loaded.config.tab_summary.enabled,
            display: loaded.config.tab_summary.display,
            interval_seconds: loaded.config.tab_summary.interval_seconds,
        },
    }
}

/// The config the AI features use, and the shell for launching the CLIs through a login shell.
/// State cannot be held across an await, so it is cloned out first
fn app_config(app: &AppHandle) -> (config::Config, std::path::PathBuf) {
    let state = app.state::<AppState>();
    let config = state.config.config.clone();
    let shell = config.shell.resolve_command();
    (config, shell)
}

/// Makes a tab name and summary (tab_summary.rs). `content` is the tab's last lines cut out by the
/// front end, `other_titles` the other tabs' current names (so that the names do not collide).
#[tauri::command]
async fn tab_summary_generate(
    app: AppHandle,
    content: String,
    other_titles: Vec<String>,
) -> Result<tab_summary::TabSummary, String> {
    // State cannot be held across an await, so the values used are taken out first
    let (config, shell) = app_config(&app);
    tab_summary::generate(&config, &shell, &content, &other_titles).await
}

/// The command suggestion on the Down key (command_suggest.rs). `turns` are the recent completed
/// commands and output chosen by the front end (turns with secret-looking words are excluded), `cwd`
/// is the current directory from OSC 7. The front end does the pasting; nothing is executed.
#[tauri::command]
async fn command_suggest_generate(
    app: AppHandle,
    cwd: Option<String>,
    turns: Vec<String>,
) -> Result<Option<String>, String> {
    let (config, shell) = app_config(&app);
    command_suggest::suggest(&config, &shell, cwd.as_deref(), &turns).await
}

/// Ask AI: has a one-line shell command made from a request. The front end does the pasting, and
/// nothing is executed (see the top of ai.rs).
#[tauri::command]
async fn ai_suggest_command(
    app: AppHandle,
    request: String,
    selection: Option<String>,
) -> Result<ai::Suggestion, String> {
    let (config, shell_path) = app_config(&app);
    let shell = shell_label(&shell_path);
    let host_os = if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        std::env::consts::OS
    };
    let (os, shell) = ai_environment(host_os, &shell);
    ai::suggest_command(
        &config,
        &shell_path,
        &os,
        &shell,
        &request,
        selection.as_deref(),
    )
    .await
}

/// The OS and shell told to Ask AI. With `shell.command: wsl.exe` on Windows (a setup the README
/// describes) the pty runs a Linux shell, so telling it the host is Windows brings back PowerShell
/// syntax and Windows paths. WSL's default shell differs per distro and cannot be seen from
/// outside, so it only says "the default shell".
fn ai_environment(host_os: &str, shell: &str) -> (String, String) {
    if host_os == "Windows" && shell.eq_ignore_ascii_case("wsl") {
        return (
            "Linux (a WSL distribution on Windows; Windows drives are under /mnt)".to_string(),
            "the distribution's default shell (usually bash)".to_string(),
        );
    }
    (host_os.to_string(), shell.to_string())
}

/// The name of the command to launch, used for tab labels. Windows executables lose their `.exe`
/// (`powershell 1` reads better than `powershell.exe 1`).
fn shell_label(shell: &std::path::Path) -> String {
    let is_exe = shell
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
    let name = if is_exe {
        shell.file_stem()
    } else {
        shell.file_name()
    };
    name.map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "shell".to_string())
}

/// `start_dir` is where the shell starts when the command line did not name a directory
fn shell_command(
    shell: &config::ShellConfig,
    launch: Option<&cli::LaunchRequest>,
    start_dir: Option<std::path::PathBuf>,
) -> CommandBuilder {
    let program = shell.resolve_command();
    let mut cmd = CommandBuilder::new(&program);
    for arg in &shell.args {
        cmd.arg(arg);
    }
    if let Some(command) = launch.and_then(|launch| launch.exec.as_deref()) {
        for arg in cli::shell_exec_args(&program) {
            cmd.arg(arg);
        }
        cmd.arg(command);
    }
    cmd.env("TERM", "xterm-256color");
    // Apps launched from Finder / open have no LANG. Left unset, the shell and other commands
    // do not treat output as UTF-8, and Japanese text gets garbled.
    if std::env::var_os("LANG").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
    for (key, value) in &shell.env {
        cmd.env(key, value);
    }
    let start_dir =
        start_dir.filter(|_| start_dir::found_from_anywhere(&program, cmd.get_env("PATH")));
    if let Some(dir) = &start_dir {
        // Shells take their path from PWD when it leads to the cwd. Without it, symbolic links are lost
        cmd.env("PWD", dir);
    }
    // The cwd of a GUI launch is /, so it cannot be used as the terminal's starting directory.
    if let Some(dir) = launch
        .and_then(|launch| launch.cwd.clone())
        .or(start_dir)
        .or_else(dirs::home_dir)
    {
        cmd.cwd(dir);
    }
    cmd
}

/// Queues a request to open a tab. If main's front end has not started yet, it picks it up with
/// `pending_launches` at startup
fn queue_launch(app: &AppHandle, args: &cli::CliArgs, caller_cwd: Option<&std::path::Path>) -> Option<LaunchInfo> {
    let state = app.state::<AppState>();
    let mut next_id = state.next_launch_id.lock().ok()?;
    let request = cli::launch_request(*next_id, args, caller_cwd)?;
    *next_id += 1;
    let info = LaunchInfo::from(&request);
    state.launch_requests.lock().ok()?.push(request);
    Some(info)
}

/// A request to open a tab, as passed to the front end. The command itself is passed only as a label
#[derive(Clone, Serialize)]
struct LaunchInfo {
    id: u32,
    label: Option<String>,
}

impl From<&cli::LaunchRequest> for LaunchInfo {
    fn from(request: &cli::LaunchRequest) -> Self {
        Self {
            id: request.id,
            label: request.exec.clone(),
        }
    }
}

/// Requests that have not become tabs yet. Given only to main (CLI tabs open in main)
#[tauri::command]
fn pending_launches(app: AppHandle, window: WebviewWindow) -> Vec<LaunchInfo> {
    if window.label() != "main" {
        return Vec::new();
    }
    let state = app.state::<AppState>();
    let requests = match state.launch_requests.lock() {
        Ok(requests) => requests,
        Err(_) => return Vec::new(),
    };
    requests.iter().map(LaunchInfo::from).collect()
}

/// The tab a new tab is opened from, as it was when the user asked for the new one
#[derive(serde::Deserialize)]
struct SourceTab {
    tab_id: u32,
    /// The directory its shell last reported (OSC 7)
    directory: Option<String>,
}

/// The directory of `source`, for `terminal.new_tab_directory: current`. `None` starts in the home
/// directory
fn source_directory(app: &AppHandle, source: SourceTab) -> Option<std::path::PathBuf> {
    let pids = {
        let app_state = app.state::<AppState>();
        let sessions = app_state.sessions.lock().ok()?;
        let session = sessions.get(source.tab_id as usize)?.as_ref()?;
        #[cfg(unix)]
        let foreground = session
            .master
            .process_group_leader()
            .and_then(|pid| u32::try_from(pid).ok());
        #[cfg(not(unix))]
        let foreground: Option<u32> = None;
        [session.shell_pid, foreground]
    };
    let processes: Vec<_> = pids
        .into_iter()
        .flatten()
        .filter_map(start_dir::process_directory)
        .collect();
    start_dir::resolve(source.directory.as_deref(), &processes)
}

#[tauri::command]
fn create_terminal(
    app: AppHandle,
    window: WebviewWindow,
    launch: Option<u32>,
    source: Option<SourceTab>,
) -> Result<u32, String> {
    let app_state = app.state::<AppState>();
    let launch = match launch {
        Some(id) => {
            let mut requests = app_state.launch_requests.lock().map_err(|e| e.to_string())?;
            let index = requests
                .iter()
                .position(|request| request.id == id)
                .ok_or_else(|| format!("No launch request {id}"))?;
            Some(requests.remove(index))
        }
        None => None,
    };
    let start_dir = match app_state.config.config.terminal.new_tab_directory {
        config::NewTabDirectory::Current if launch.is_none() => {
            source.and_then(|source| source_directory(&app, source))
        }
        _ => None,
    };
    let mut sessions = app_state.sessions.lock().map_err(|e| e.to_string())?;
    let mut next_id = app_state.next_tab_id.lock().map_err(|e| e.to_string())?;

    let tab_id = *next_id;
    *next_id += 1;

    // Spawn pty
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("Failed to open pty: {}", e))?;

    let config = &app_state.config.config;
    let mut cmd = shell_command(&config.shell, launch.as_ref(), start_dir.clone());
    // The OSC 133 boundaries are used by the chat's sharing scope and the Down command suggestions
    // (command-suggest.ts), both only in main, and to notice finished commands (activity.rs)
    let wants_boundaries = config.notifications.follows_commands()
        || (window.label() == "main"
            && (config.agent_chat.enabled || config.command_suggest.enabled));
    let mut integration = None;
    if wants_boundaries && launch.as_ref().and_then(|l| l.exec.as_ref()).is_none() {
        integration = shell_integration::install(&mut cmd, &config.shell).unwrap_or_else(|e| {
            // Better a plain shell than none (a full disk, say)
            eprintln!("astragal: failed to set up the shell integration: {e}");
            cmd = shell_command(&config.shell, launch.as_ref(), start_dir);
            None
        });
    }
    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("Failed to spawn shell: {}", e))?;

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("Failed to clone reader: {}", e))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("Failed to take writer: {}", e))?;

    let app_clone = app.clone();
    let session_id = tab_id;
    // Output goes only to the window that created the pty. Broadcast to every window, the other one
    // would keep accumulating output for a tab_id it does not know (with no way to discard it).
    let label = window.label().to_string();
    // When output was last sent. Used on Windows to make sure output has stopped before reporting
    // the exit (spawn_exit_waiter)
    let last_output = Arc::new(Mutex::new(Instant::now()));
    let last_output_reader = Arc::clone(&last_output);

    // Spawn reader thread: read from pty and send to frontend via events
    let notifications = config.notifications.clone();
    std::thread::spawn(move || {
        let mut scanner = activity::Scanner::new();
        let gate = Arc::new(Mutex::new(notify::Gate::default()));
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => {
                    let encoded =
                        base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                    let _ = app_clone.emit_to(
                        label.as_str(),
                        "terminal-output",
                        serde_json::json!({
                            "tab_id": session_id,
                            "data": encoded,
                        }),
                    );
                    if let Ok(mut last) = last_output_reader.lock() {
                        *last = Instant::now();
                    }
                    for activity in scanner.feed(&buf[..n], Instant::now()) {
                        report_activity(
                            &app_clone,
                            &label,
                            session_id,
                            activity,
                            &notifications,
                            &gate,
                        );
                    }
                }
                Ok(_) => {
                    // EOF
                    let _ = app_clone.emit_to(
                        label.as_str(),
                        "terminal-exit",
                        serde_json::json!({
                            "tab_id": session_id,
                        }),
                    );
                    break;
                }
                Err(e) => {
                    eprintln!("Pty read error: {}", e);
                    break;
                }
            }
        }
    });

    let shell_pid = child.process_id();

    // Windows' ConPTY does not close the output pipe when the shell exits, only when the pseudo
    // console is closed (portable-pty's ClosePseudoConsole runs when master is dropped).
    // Using the reader thread's EOF as the exit signal would leave exited tabs forever.
    // On Windows a separate thread waits for the child to exit and reports the exit from there.
    // Unix reports it on EOF as before (sending from both would deliver the exit twice).
    let child: Box<dyn ChildKiller + Send> = if cfg!(windows) {
        let killer = child.clone_killer();
        spawn_exit_waiter(
            child,
            app.clone(),
            window.label().to_string(),
            tab_id,
            last_output,
        );
        killer
    } else {
        child
    };

    let session = PtySession {
        master: pair.master,
        writer: Mutex::new(writer),
        _child: child,
        shell_pid,
        one_command: launch.as_ref().is_some_and(|l| l.exec.is_some()),
        name: String::new(),
        _integration: integration,
    };

    if (tab_id as usize) < sessions.len() {
        sessions[tab_id as usize] = Some(session);
    } else {
        sessions.resize_with(tab_id as usize + 1, || None);
        sessions[tab_id as usize] = Some(session);
    }

    Ok(tab_id)
}

/// A reopen this soon after a click on a notification is taken as part of the click
#[cfg(target_os = "macos")]
const NOTIFICATION_REOPEN_WINDOW: Duration = Duration::from_secs(1);

/// Sent to the front end for the dot on a tab that is not showing (tab-marks.ts)
#[derive(Clone, Serialize)]
struct TabActivity {
    tab_id: u32,
    kind: &'static str,
}

/// Tells about a finished command or a bell: the front end for the dot, the OS when the user is elsewhere.
/// Called on the thread that reads the pty
fn report_activity(
    app: &AppHandle,
    label: &str,
    tab_id: u32,
    activity: activity::Activity,
    config: &config::NotificationsConfig,
    gate: &Arc<Mutex<notify::Gate>>,
) {
    use activity::Activity;
    let mark = match activity {
        Activity::Bell => config.mark_bells.then_some("bell"),
        Activity::Finished { exit_code, .. } => config
            .mark_finished_commands
            .then_some(if exit_code.unwrap_or(0) == 0 { "finished" } else { "failed" }),
    };
    if let Some(kind) = mark {
        let _ = app.emit_to(label, "tab-activity", TabActivity { tab_id, kind });
    }
    let asks = gate
        .lock()
        .is_ok_and(|mut gate| gate.asks(activity, config, Instant::now()));
    if !asks {
        return;
    }
    let (handle, label, gate) = (app.clone(), label.to_string(), Arc::clone(gate));
    // Queued, not waited for (see `notify::Gate`)
    let queued = app.run_on_main_thread(move || {
        let away = user_is_away(&handle, &label);
        if let Ok(mut gate) = gate.lock() {
            gate.answer(activity, away, Instant::now());
        }
        if away {
            notify_activity(&handle, &label, tab_id, activity);
        }
    });
    if let Err(e) = queued {
        eprintln!("astragal: failed to notify about a tab: {e}");
    }
}

fn notify_activity(app: &AppHandle, label: &str, tab_id: u32, activity: activity::Activity) {
    let name = {
        let state = app.state::<AppState>();
        let Ok(sessions) = state.sessions.lock() else {
            return;
        };
        match sessions.get(tab_id as usize) {
            Some(Some(session)) => session.name.clone(),
            // Closed in the meantime: there is nothing to go back to
            _ => return,
        }
    };
    let (title, body) = notify::text(&name, activity);
    notify::show(app, label, tab_id, &title, &body);
}

/// Whether the user cannot be looking at the window: it is hidden, or another app is in front. Called on the
/// main thread (elsewhere it would wait for that thread)
fn user_is_away(app: &AppHandle, label: &str) -> bool {
    let visible = app
        .get_webview_window(label)
        .is_some_and(|win| win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(false));
    !visible
        || !app
            .webview_windows()
            .values()
            .any(|win| win.is_focused().unwrap_or(false))
}

/// Shows the tab a clicked notification is about (notify.rs). Called on the main thread
fn reveal_tab(app: &AppHandle, label: &str, tab_id: u32) {
    let Some(win) = app.get_webview_window(label) else {
        return;
    };
    if let Ok(mut clicked) = app.state::<AppState>().notification_clicked_at.lock() {
        *clicked = Some(Instant::now());
    }
    let _ = win.emit_to(label, "reveal-tab", tab_id);
    let shown = if label == "small" && !win.is_visible().unwrap_or(false) {
        // Also places it under the tray icon
        toggle_small_window(app.clone(), false)
    } else {
        let _ = win.unminimize();
        present_window(&win)
    };
    if let Err(e) = shown {
        eprintln!("astragal: failed to show the notified tab: {e}");
    }
}

/// The name a notification gives the tab. Never a name made from the command or the output
#[tauri::command]
fn set_tab_name(app: AppHandle, tab_id: u32, name: String) -> Result<(), String> {
    let app_state = app.state::<AppState>();
    let mut sessions = app_state.sessions.lock().map_err(|e| e.to_string())?;
    if let Some(Some(session)) = sessions.get_mut(tab_id as usize) {
        session.name = name;
    }
    Ok(())
}

/// Waits for the child process to exit and reports the exit to the front end (for Windows; see the
/// explanation above).
///
/// Output written just before the exit may still be on its way from the reader thread. Waiting a
/// fixed time would let the exit arrive before the tail of a large output, so this waits until the
/// reader thread has sent nothing for `EXIT_OUTPUT_QUIET`. Emits to the same window arrive in the
/// order sent, so `[Process exited]` and close_on_exit's tab disposal never come before the last
/// output.
fn spawn_exit_waiter(
    mut child: Box<dyn portable_pty::Child + Send + Sync>,
    app: AppHandle,
    label: String,
    tab_id: u32,
    last_output: Arc<Mutex<Instant>>,
) {
    std::thread::spawn(move || {
        if let Err(e) = child.wait() {
            eprintln!("astragal: failed to wait for the shell of tab {tab_id}: {e}");
            return;
        }
        let exited_at = Instant::now();
        loop {
            // The quiet time is counted from the child's exit. When a shell that was silent for a
            // long time writes one last line and exits, this keeps it from being judged "already
            // quiet" before the reader thread sends that output
            let since_output = last_output
                .lock()
                .map(|last| last.elapsed())
                .unwrap_or(EXIT_OUTPUT_QUIET);
            let idle = since_output.min(exited_at.elapsed());
            match exit_notice_wait(idle, exited_at.elapsed()) {
                None => break,
                Some(wait) => std::thread::sleep(wait),
            }
        }
        let _ = app.emit_to(
            label.as_str(),
            "terminal-exit",
            serde_json::json!({ "tab_id": tab_id }),
        );
    });
}

/// How much longer to wait before reporting the exit. `None` means report it now.
///
/// `idle` is the time since output was last sent, `waited` the time since the child exited.
fn exit_notice_wait(idle: Duration, waited: Duration) -> Option<Duration> {
    if idle >= EXIT_OUTPUT_QUIET || waited >= EXIT_DRAIN_LIMIT {
        return None;
    }
    Some((EXIT_OUTPUT_QUIET - idle).min(EXIT_DRAIN_LIMIT - waited))
}

#[tauri::command]
fn write_stdin(app: AppHandle, tab_id: u32, data: String) -> Result<(), String> {
    let app_state = app.state::<AppState>();
    let sessions = app_state.sessions.lock().map_err(|e| e.to_string())?;

    if let Some(Some(session)) = sessions.get(tab_id as usize) {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&data)
            .map_err(|e| format!("Base64 decode error: {}", e))?;
        let mut writer = session.writer.lock().map_err(|e| e.to_string())?;
        writer
            .write_all(&decoded)
            .map_err(|e| format!("Write error: {}", e))?;
        writer.flush().map_err(|e| format!("Flush error: {}", e))?;
        Ok(())
    } else {
        Err(format!("No session for tab_id {}", tab_id))
    }
}

#[tauri::command]
fn resize_terminal(
    app: AppHandle,
    tab_id: u32,
    rows: u16,
    cols: u16,
) -> Result<(), String> {
    let app_state = app.state::<AppState>();
    let sessions = app_state.sessions.lock().map_err(|e| e.to_string())?;

    if let Some(Some(session)) = sessions.get(tab_id as usize) {
        session
            .master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Resize error: {}", e))
    } else {
        Err(format!("No session for tab_id {}", tab_id))
    }
}

#[tauri::command]
fn close_terminal(app: AppHandle, tab_id: u32) -> Result<(), String> {
    let app_state = app.state::<AppState>();
    let mut sessions = app_state.sessions.lock().map_err(|e| e.to_string())?;

    if let Some(slot) = sessions.get_mut(tab_id as usize) {
        *slot = None;
    }
    Ok(())
}

/// The command running in the foreground of the tab, for the question before closing it
/// (foreground.rs). `None` at the shell's prompt, and always on Windows (ConPTY does not tell)
#[tauri::command]
fn running_command(
    app: AppHandle,
    tab_id: u32,
) -> Result<Option<foreground::RunningCommand>, String> {
    #[cfg(unix)]
    {
        // Input and output of every tab wait for this lock, so the process is read after letting go
        let (leader, shell, one_command) = {
            let app_state = app.state::<AppState>();
            let sessions = app_state.sessions.lock().map_err(|e| e.to_string())?;
            let Some(Some(session)) = sessions.get(tab_id as usize) else {
                return Err(format!("No session for tab_id {}", tab_id));
            };
            (
                session.master.process_group_leader(),
                session.shell_pid,
                session.one_command,
            )
        };
        Ok(foreground::running_command(leader, shell, one_command, |pid| {
            remote_drop::process_args(pid).map(|(argv, _)| argv)
        }))
    }
    #[cfg(not(unix))]
    {
        let _ = (app, tab_id);
        Ok(None)
    }
}

// ── Drop to Remote (scp) ─────────────────────────────────────────────────────

/// The destination of the ssh running in the foreground of the tab's pty, the value for comparing
/// connection identity (`SshTarget::identity`), and that ssh's environment. `None` if it is not ssh
/// (a shell prompt, vim, a local command, etc.)
#[cfg(unix)]
fn foreground_ssh(
    app: &AppHandle,
    tab_id: u32,
) -> Result<Option<(remote_drop::SshTarget, String, Vec<String>)>, String> {
    let app_state = app.state::<AppState>();
    let pid = {
        let sessions = app_state.sessions.lock().map_err(|e| e.to_string())?;
        match sessions.get(tab_id as usize) {
            Some(Some(session)) => session.master.process_group_leader(),
            _ => return Err(format!("No session for tab_id {}", tab_id)),
        }
    };
    let Some(pid) = pid.filter(|pid| *pid > 0) else {
        return Ok(None);
    };
    Ok(remote_drop::process_args(pid).and_then(|(argv, env)| {
        remote_drop::parse_ssh_argv(&argv).map(|target| {
            let identity = target.identity(pid);
            (target, identity, env)
        })
    }))
}

#[cfg(not(unix))]
fn foreground_ssh(
    _app: &AppHandle,
    _tab_id: u32,
) -> Result<Option<(remote_drop::SshTarget, String, Vec<String>)>, String> {
    Ok(None)
}

/// Whether a drop is accepted. Returns the destination if the tab is connected over ssh
#[tauri::command]
fn remote_drop_target(
    app: AppHandle,
    tab_id: u32,
) -> Result<Option<remote_drop::DropTarget>, String> {
    Ok(
        foreground_ssh(&app, tab_id)?.map(|(target, key, _)| remote_drop::DropTarget {
            label: target.label,
            key,
        }),
    )
}

/// Sends the dropped files with scp. `expected` is the `DropTarget::key` from when the confirmation
/// dialog was shown; if ssh exited or reconnected during the confirmation, nothing is sent
#[tauri::command]
async fn remote_drop_upload(
    app: AppHandle,
    tab_id: u32,
    expected: String,
    paths: Vec<String>,
    remote_dir: String,
) -> Result<(), String> {
    if paths.is_empty() {
        return Err("No files to copy".into());
    }
    let Some((target, key, env)) = foreground_ssh(&app, tab_id)? else {
        return Err("The tab is no longer connected over ssh".into());
    };
    if key != expected {
        return Err(format!(
            "The ssh connection in the tab has changed (now {}). Drop the files again",
            target.label
        ));
    }
    let recursive = paths.iter().any(|path| std::path::Path::new(path).is_dir());
    let args = remote_drop::scp_args(&target, &paths, &remote_dir, recursive);
    let mut command = std::process::Command::new("scp");
    command.args(&args).stdin(std::process::Stdio::null());
    if let Some(sock) = remote_drop::env_value(&env, "SSH_AUTH_SOCK") {
        command.env("SSH_AUTH_SOCK", sock);
    }
    let output = tauri::async_runtime::spawn_blocking(move || command.output())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Failed to run scp: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let tail: Vec<&str> = stderr
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let tail = tail[tail.len().saturating_sub(5)..].join("\n");
    Err(if tail.is_empty() {
        format!("scp exited with {}", output.status)
    } else {
        tail
    })
}

// ── Window Management ────────────────────────────────────────────────────────

#[tauri::command]
fn toggle_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        toggle_visibility(&win)?;
    }
    Ok(())
}

/// Toggles between shown and hidden.
///
/// `is_visible()` returns true even for a visible window behind other apps, so without also
/// checking focus, a hotkey meant to bring it to the front would hide it instead.
fn toggle_visibility(win: &WebviewWindow) -> Result<(), String> {
    if win.is_visible().unwrap_or(false) && win.is_focused().unwrap_or(false) {
        win.hide().map_err(|e| e.to_string())?;
        dock_follows(win, false);
        return Ok(());
    }
    let _ = move_to_cursor_monitor(win);
    present_window(win)
}

/// Brings the window to the front and tells the front end it was shown.
///
/// The front end uses the signal to refill tabs (a window hidden after its last tab was closed
/// would be useless if reopened empty). macOS's hide does not destroy the webview, so the front
/// end cannot reliably tell that "what was hidden is now shown". The showing side sends it.
fn present_window(win: &WebviewWindow) -> Result<(), String> {
    // Switch to Regular before bringing it forward. In the reverse order, a window given
    // set_focus while still Accessory can drop out of the front when the policy switches
    dock_follows(win, true);
    win.show().map_err(|e| e.to_string())?;
    win.set_focus().map_err(|e| e.to_string())?;
    let _ = win.emit_to(win.label(), WINDOW_SHOWN_EVENT, ());
    Ok(())
}

/// Makes the Dock icon follow whether main is shown (macOS only).
///
/// Only while main is shown is the policy `Regular` and the app in the Dock; hiding main goes back
/// to `Accessory`. The popover (small), About and the like do not count: opening only those does not
/// put it in the Dock. Every path that shows or hides main must go through here (`present_window` /
/// `toggle_visibility` / `hide_window` / `hide_on_close` / `hide_on_blur`). A missed one leaves the
/// icon in the Dock.
fn dock_follows(win: &WebviewWindow, main_shown: bool) {
    if win.label() != "main" {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let policy = if main_shown {
            tauri::ActivationPolicy::Regular
        } else {
            tauri::ActivationPolicy::Accessory
        };
        if let Err(e) = win.app_handle().set_activation_policy(policy) {
            eprintln!("astragal: failed to change the activation policy: {e}");
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = main_shown;
}

/// Runs `dock_follows` for main's current visibility. A dialog on main (rfd) puts back, when it
/// closes, the activation policy from when it opened, and main may have been hidden meanwhile.
fn follow_main_in_dock(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let shown = main.is_visible().unwrap_or(false);
        dock_follows(&main, shown);
    }
}

/// The id of the Hide item in the app menu (`app_menu`).
#[cfg(target_os = "macos")]
const APP_MENU_HIDE_ID: &str = "app_hide";

/// The id of the About item in the app menu (`app_menu`). It is kept apart from the tray menu's
/// "about" because `TrayIconBuilder::on_menu_event` also receives the whole app's menu events
/// (with the same id, both handlers would process a single selection).
#[cfg(target_os = "macos")]
const APP_MENU_ABOUT_ID: &str = "app_about";

/// The id of the Settings… item in the app menu. It is kept apart from the tray's "settings" for the
/// same reason as About.
#[cfg(target_os = "macos")]
const APP_MENU_SETTINGS_ID: &str = "app_settings";

/// The id of the Third-Party Licenses item in the app menu (kept apart from the tray's "licenses"
/// for the same reason as About).
#[cfg(target_os = "macos")]
const APP_MENU_LICENSES_ID: &str = "app_licenses";

/// The same layout as Tauri's default app menu (`Menu::default`), with Hide, About and Quit replaced
/// by our own items (macOS only).
///
/// The default Hide (`PredefinedMenuItem::hide`) calls AppKit's `hide:` directly, so main disappears
/// without going through `dock_follows` and only the Dock icon remains. Our own item goes through
/// `dock_follows`. While Accessory the menu is just not drawn and Cmd+H still works, so both states
/// take the same path (`hide_all_windows`).
/// "Hide" in the Dock icon's right-click menu is handled by AppKit directly, so it cannot be caught
/// here (the Dock icon just remains, and clicking it shows main via Reopen).
#[cfg(target_os = "macos")]
fn app_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{PredefinedMenuItem, SubmenuBuilder};

    let pkg_info = app.package_info();
    // Open the same About window as the tray instead of the standard About panel (CYBERNEURA-DEV-1214).
    // The standard panel's version line is a single line "Version <ApplicationVersion> (<Version>)",
    // and there is no way to put the build time on the line below the version
    let about = MenuItemBuilder::with_id(APP_MENU_ABOUT_ID, format!("About {}", pkg_info.name))
        .build(app)?;
    let hide = MenuItemBuilder::with_id(APP_MENU_HIDE_ID, format!("Hide {}", pkg_info.name))
        .accelerator("Cmd+H")
        .build(app)?;
    // Cmd+, is the standard for settings on macOS. It is not used by the terminal key bindings
    let settings = MenuItemBuilder::with_id(APP_MENU_SETTINGS_ID, "Settings…")
        .accelerator("Cmd+,")
        .build(app)?;
    let licenses =
        MenuItemBuilder::with_id(APP_MENU_LICENSES_ID, "Third-Party Licenses").build(app)?;
    // Same id as the tray's item: the tray's `on_menu_event` handles it for both menus
    let check_for_updates = update::menu_item(app)?;
    let app_submenu = SubmenuBuilder::new(app, pkg_info.name.clone())
        .item(&about)
        .item(&licenses)
        .item(&check_for_updates)
        .separator()
        .item(&settings)
        .separator()
        .item(&PredefinedMenuItem::services(app, None)?)
        .separator()
        .item(&hide)
        .item(&PredefinedMenuItem::hide_others(app, None)?)
        .separator()
        // ⌘Q asks first (quit.rs); this item quits without asking when clicked
        .item(&quit::menu_item(app)?)
        .build()?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&PredefinedMenuItem::close_window(app, None)?)
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .item(&PredefinedMenuItem::undo(app, None)?)
        .item(&PredefinedMenuItem::redo(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::cut(app, None)?)
        .item(&PredefinedMenuItem::copy(app, None)?)
        .item(&PredefinedMenuItem::paste(app, None)?)
        .item(&PredefinedMenuItem::select_all(app, None)?)
        .build()?;
    // No shortcut. Cmd keys are used by the terminal key bindings, and if a menu accelerator
    // took one it would no longer reach the WebView
    let mouse_integration = CheckMenuItemBuilder::with_id(
        mouse_integration::APP_MENU_ID,
        mouse_integration::MENU_LABEL,
    )
    .checked(mouse_integration::is_enabled(app))
    .build(app)?;
    let copy_output =
        MenuItemBuilder::with_id(copy_output::APP_MENU_ID, copy_output::MENU_LABEL).build(app)?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&copy_output)
        .item(&mouse_integration)
        .separator()
        .item(&PredefinedMenuItem::fullscreen(app, None)?)
        .build()?;
    let window = SubmenuBuilder::with_id(app, tauri::menu::WINDOW_SUBMENU_ID, "Window")
        .item(&PredefinedMenuItem::minimize(app, None)?)
        .item(&PredefinedMenuItem::maximize(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::close_window(app, None)?)
        .build()?;
    let help = SubmenuBuilder::with_id(app, tauri::menu::HELP_SUBMENU_ID, "Help").build()?;
    MenuBuilder::new(app)
        .items(&[&app_submenu, &file, &edit, &view, &window, &help])
        .build()
}

/// Hide in the app menu (`app_menu`). Hides every window, like AppKit's `hide:`.
/// About / Third-Party Licenses are not destroyed by hiding, so reopening them brings them to the
/// front through `present_auxiliary_window`.
#[cfg(target_os = "macos")]
fn hide_all_windows(app: &AppHandle) {
    for win in app.webview_windows().values() {
        if win.hide().is_ok() {
            dock_follows(win, false);
        }
    }
}

/// Moves the window to the center of the display the cursor is on. If it is already on that
/// display it is left alone: being put back in the center every time after placing it by hand is annoying.
fn move_to_cursor_monitor(win: &WebviewWindow) -> Result<(), String> {
    let Some(target) = monitor_with_cursor(win.app_handle()) else {
        return Ok(());
    };
    if win
        .current_monitor()
        .ok()
        .flatten()
        .is_some_and(|current| current.position() == target.position())
    {
        return Ok(());
    }

    // Compute in logical points. outer_size is a physical value of the source monitor, so with a
    // different scale on the destination the width would not match if kept physical.
    let scale = target.scale_factor();
    let win_scale = win.scale_factor().map_err(|e| e.to_string())?;
    let size = win.outer_size().map_err(|e| e.to_string())?;
    let win_width = size.width as f64 / win_scale;
    let win_height = size.height as f64 / win_scale;

    let left = target.position().x as f64 / scale;
    let top = target.position().y as f64 / scale;
    let mon_width = target.size().width as f64 / scale;
    let mon_height = target.size().height as f64 / scale;

    // When the window is larger than the destination, the centering formula gives a negative offset
    // and the top or left edge goes off screen. A title bar off screen cannot be grabbed to bring it back.
    let left_limit = left + SCREEN_EDGE_MARGIN;
    let top_limit = top + MENU_BAR_HEIGHT;
    let right_limit = left + mon_width - win_width - SCREEN_EDGE_MARGIN;
    let bottom_limit = top + mon_height - win_height - SCREEN_EDGE_MARGIN;

    let x = left + (mon_width - win_width) / 2.0;
    let y = top + (mon_height - win_height) / 2.0;
    // If it does not fit, pin it to the top left (clamp panics when lo > hi, hence the branch)
    let x = if right_limit >= left_limit {
        x.clamp(left_limit, right_limit)
    } else {
        left_limit
    };
    let y = if bottom_limit >= top_limit {
        y.clamp(top_limit, bottom_limit)
    } else {
        top_limit
    };

    // Passed as physical, tao converts it to logical with the source window's scale, so moving to a
    // monitor with a different scale lands off. Pass logical coordinates so that no conversion happens.
    win.set_position(LogicalPosition::new(x, y))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn show_small_window(app: AppHandle) -> Result<(), String> {
    toggle_small_window(app, false)
}

/// Toggles the popover between shown and hidden.
///
/// The tray's status item is an NSWindow of our own process, so by the time `Click` arrives the
/// popover has already lost key status (`is_focused()` is always false). The close decision
/// therefore has to differ depending on whether the tray started it.
///
/// - `hide_on_blur` enabled: the blur handler has already hidden it, so the show request right
///   after is taken as "closing" and dropped (otherwise it would just close and reopen at once)
/// - `hide_on_blur` disabled: blur does not hide it, so if it is visible it is closed here
///
/// The blur record is also set by our own `hide()`, so the guard is checked only for the tray.
/// Checking it for hotkeys and menus would silently drop repeated operations.
fn toggle_small_window(app: AppHandle, from_tray_click: bool) -> Result<(), String> {
    let Some(win) = app.get_webview_window("small") else {
        return Ok(());
    };
    let hides_on_blur = app
        .state::<AppState>()
        .config
        .config
        .small_window()
        .hide_on_blur;

    let closable = win.is_focused().unwrap_or(false) || (from_tray_click && !hides_on_blur);
    if win.is_visible().unwrap_or(false) && closable {
        return hide_small_window(&win);
    }
    if from_tray_click && consume_recent_blur_hide(&app) {
        return Ok(());
    }

    // Line the popover's arrow up directly below the tray icon. The position is clamped at the
    // screen edges, so the offset from the window's left edge is passed to the front end.
    // Even if positioning fails, the window itself is shown (not showing it would be worse).
    let anchor = anchor_small_window(&app, &win).unwrap_or_else(|e| {
        eprintln!("astragal: failed to anchor the small window: {e}");
        // Show the arrow even if positioning failed. Without it, it does not look like a popover.
        PopoverAnchor {
            arrow_x: app.state::<AppState>().config.config.small_window().width / 2.0,
            side: PopoverSide::Below,
        }
    });
    if let Ok(mut last) = app.state::<AppState>().last_anchor.lock() {
        *last = Some(anchor);
    }
    emit_anchor(&app, anchor);

    present_window(&win)
}

fn emit_anchor(app: &AppHandle, anchor: PopoverAnchor) {
    let _ = app.emit_to("small", "small-window-anchor", anchor);
}

/// Resends the arrow position of the shown popover.
///
/// The anchor is a one-off event, so if the popover is shown right after startup before the front
/// end registers its listener, it is missed. The front end calls this right after subscribing.
#[tauri::command]
fn request_small_anchor(app: AppHandle) -> Result<(), String> {
    let Some(win) = app.get_webview_window("small") else {
        return Ok(());
    };
    if !win.is_visible().unwrap_or(false) {
        return Ok(());
    }
    let last = *app
        .state::<AppState>()
        .last_anchor
        .lock()
        .map_err(|e| e.to_string())?;
    if let Some(anchor) = last {
        emit_anchor(&app, anchor);
    }
    Ok(())
}

/// Records that blur hid the window. A blur from our own hide() does not count.
fn record_blur_hide(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.suppress_blur_record.swap(false, Ordering::Relaxed) {
        return;
    }
    let Ok(mut hidden_at) = state.blur_hidden_at.lock() else {
        return;
    };
    *hidden_at = Some(Instant::now());
}

/// Hides it ourselves. The blur this hide causes is not recorded as "hidden by losing focus"
/// (recording it would make the tray click guard misfire).
fn hide_small_window(win: &WebviewWindow) -> Result<(), String> {
    let was_focused = win.is_focused().unwrap_or(false);
    // Set the flag only after hide succeeds. Left set after a failure, it would swallow the record
    // the next time focus is really lost.
    win.hide().map_err(|e| e.to_string())?;
    if was_focused {
        win.app_handle()
            .state::<AppState>()
            .suppress_blur_record
            .store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// Whether blur just hid it. The record is consumed once, so the next click opens it.
fn consume_recent_blur_hide(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let Ok(mut hidden_at) = state.blur_hidden_at.lock() else {
        return false;
    };
    hidden_at
        .take()
        .is_some_and(|at| at.elapsed() < BLUR_HIDE_GUARD)
}

/// Places the window directly below the tray icon (directly above it on Windows when the taskbar is
/// at the bottom) and returns the arrow's position and direction.
fn anchor_small_window(app: &AppHandle, win: &WebviewWindow) -> Result<PopoverAnchor, String> {
    // outer_size is a physical value of "the monitor the window is on now". With a different scale on
    // the destination the physical width changes too, so convert it back to a logical width first.
    let current_scale = win.scale_factor().map_err(|e| e.to_string())?;
    let outer_size = win.outer_size().map_err(|e| e.to_string())?;
    let logical_width = outer_size.width as f64 / current_scale;
    let logical_height = outer_size.height as f64 / current_scale;

    let stored = *app
        .state::<AppState>()
        .tray_anchor
        .lock()
        .map_err(|e| e.to_string())?;

    let anchor = match stored {
        Some(anchor) => anchor,
        // The fallback when no tray event has been received yet (opened from a hotkey or menu
        // first).
        None => fallback_tray_anchor(app, logical_width),
    };

    // The menu bar appears on the active display, so use the monitor the icon is on. Fixing it to the
    // primary would clamp only x to the primary when opened from a secondary display, and the window
    // would jump to another screen.
    let monitor = monitor_containing(app, &anchor);

    let mut x = anchor.center_x - logical_width / 2.0;
    let mut side = PopoverSide::Below;
    let mut y = anchor.bottom;
    if let Some(monitor) = &monitor {
        let scale = monitor.scale_factor();
        let monitor_left = monitor.position().x as f64 / scale;
        let monitor_width = monitor.size().width as f64 / scale;
        let left = monitor_left + SCREEN_EDGE_MARGIN;
        let right = monitor_left + monitor_width - logical_width - SCREEN_EDGE_MARGIN;
        if right >= left {
            x = x.clamp(left, right);
        }
        let monitor_top = monitor.position().y as f64 / scale;
        let monitor_height = monitor.size().height as f64 / scale;
        (y, side) = popover_y(&anchor, monitor_top, monitor_height, logical_height);
    }

    // Passed as physical, tao converts it to logical with "the source window's scale", so moving to a
    // monitor with a different scale lands off. Pass logical coordinates so that no conversion happens.
    win.set_position(LogicalPosition::new(x, y))
        .map_err(|e| e.to_string())?;
    Ok(PopoverAnchor {
        arrow_x: anchor.center_x - x,
        side,
    })
}

/// A rectangle in logical coordinates
#[derive(Debug, Clone, Copy)]
struct LogicalRect {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

/// Guesses the position (center_x, y) of the Windows notification area icon from the difference
/// between the monitor and the work area.
///
/// The edge excluded from the work area is the taskbar's edge. The notification area is at the right
/// end of a horizontal taskbar and at the bottom of a vertical one (left or right). center_x is the
/// guessed icon position itself; placing the window is left to the screen-edge clamp in
/// anchor_small_window (subtracting half the width here would move the arrow away from the icon).
fn windows_tray_guess(monitor: &LogicalRect, work_area: &LogicalRect) -> (f64, f64) {
    if work_area.left > monitor.left {
        // Vertical on the left: the middle of the taskbar's width, the bottom of the work area
        ((monitor.left + work_area.left) / 2.0, work_area.bottom)
    } else if work_area.right < monitor.right {
        // Vertical on the right
        ((work_area.right + monitor.right) / 2.0, work_area.bottom)
    } else if work_area.top > monitor.top {
        // Top: the notification area is at the right end, at the taskbar's bottom (= the work area's top)
        (work_area.right - SCREEN_EDGE_MARGIN, work_area.top)
    } else {
        // Bottom (the default). Also reached when auto-hide makes the work area the whole monitor
        (work_area.right - SCREEN_EDGE_MARGIN, work_area.bottom)
    }
}

/// The popover's top y, and which side of the icon it goes on.
///
/// When the icon is in the bottom half of the monitor (the default with the Windows taskbar at the
/// bottom) it goes above the icon. The macOS menu bar is always at the top, so there it goes below as
/// before. If going above would cross the top of the screen, it is aligned to the top (a window
/// without a title bar cannot be brought back once off screen).
fn popover_y(
    anchor: &TrayAnchor,
    monitor_top: f64,
    monitor_height: f64,
    window_height: f64,
) -> (f64, PopoverSide) {
    let middle = monitor_top + monitor_height / 2.0;
    if anchor.top < middle {
        return (anchor.bottom, PopoverSide::Below);
    }
    let y = (anchor.top - window_height).max(monitor_top + SCREEN_EDGE_MARGIN);
    (y, PopoverSide::Above)
}

/// A provisional anchor for when the tray position is unknown.
///
/// On macOS it goes in the menu bar (the top center of the primary). On Windows the taskbar position
/// is guessed from the primary's work area (the rectangle without the taskbar) (windows_tray_guess).
/// It is only a guess; once a tray event arrives, it is placed at the real icon position.
fn fallback_tray_anchor(app: &AppHandle, logical_width: f64) -> TrayAnchor {
    let Some(primary) = app.primary_monitor().ok().flatten() else {
        return TrayAnchor {
            center_x: logical_width / 2.0,
            top: 0.0,
            bottom: MENU_BAR_HEIGHT,
        };
    };
    let scale = primary.scale_factor();
    if cfg!(windows) {
        let area = primary.work_area();
        let logical = |x: i32, y: i32, w: u32, h: u32| LogicalRect {
            left: x as f64 / scale,
            top: y as f64 / scale,
            right: (x as f64 + w as f64) / scale,
            bottom: (y as f64 + h as f64) / scale,
        };
        let monitor = logical(
            primary.position().x,
            primary.position().y,
            primary.size().width,
            primary.size().height,
        );
        let work_area = logical(
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
        );
        let (center_x, y) = windows_tray_guess(&monitor, &work_area);
        return TrayAnchor {
            center_x,
            top: y,
            bottom: y,
        };
    }
    TrayAnchor {
        center_x: (primary.position().x as f64 + primary.size().width as f64 / 2.0) / scale,
        top: primary.position().y as f64 / scale,
        bottom: primary.position().y as f64 / scale + MENU_BAR_HEIGHT,
    }
}

#[tauri::command]
fn hide_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        win.hide().map_err(|e| e.to_string())?;
        dock_follows(&win, false);
    }
    if let Some(win) = app.get_webview_window("small") {
        win.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn show_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        let _ = move_to_cursor_monitor(&win);
        present_window(&win)?;
    }
    Ok(())
}

#[derive(Serialize)]
struct AppInfo {
    name: String,
    version: String,
    /// The build time (Unix seconds, UTC). Embedded by build.rs; the page shows it in local time
    built_at: i64,
    /// The local time zone abbreviation at that time (`JST` etc.). None when the OS has none (Windows)
    zone: Option<String>,
    description: &'static str,
    repository_url: &'static str,
    vendor_name: &'static str,
    vendor_url: &'static str,
}

/// The information shown in the About window. version comes from tauri.conf.json.
#[tauri::command]
fn app_info(app: AppHandle) -> AppInfo {
    let info = app.package_info();
    let built_at = about::built_at();
    AppInfo {
        name: info.name.clone(),
        version: info.version.to_string(),
        built_at,
        zone: about::zone_abbreviation(built_at),
        description: "A compact, lightweight terminal app for macOS and Windows. \
            It lives in the menu bar (the notification area on Windows), with a tabbed \
            main window and a small popover terminal that opens from the tray icon.",
        repository_url: "https://github.com/cyberneura/astragal",
        vendor_name: "Cyberneura",
        vendor_url: "https://www.cyberneura.com",
    }
}

/// Shows the About window. It is destroyed when closed, so it is recreated if missing.
///
/// Unlike the resident windows it is not hide_on_close: there is no reason to hold on to something
/// rarely opened from startup.
///
/// A new one is created hidden and shown after the front end finishes drawing and calls
/// `about_window_ready`. The webview's initial background is white, so showing it first flashes white.
fn show_about_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("about") {
        return present_auxiliary_window(&win);
    }
    tauri::WebviewWindowBuilder::new(
        app,
        "about",
        tauri::WebviewUrl::App("about.html".into()),
    )
    .title("About Astragal")
    .inner_size(380.0, 430.0)
    .resizable(false)
    .minimizable(false)
    .maximizable(false)
    // The content is always dark, so the title bar is made dark too regardless of the OS setting
    .theme(Some(tauri::Theme::Dark))
    // Keep the NSWindow's base color from showing until the page loads.
    // The same color as --terminal-background in styles.css
    .background_color(tauri::window::Color(0x11, 0x11, 0x11, 0xff))
    .visible(false)
    .center()
    .build()
    .map_err(|e| e.to_string())?;
    Ok(())
}

const SETTINGS_WINDOW: &str = "settings";

/// Shows the Settings window (settings.rs / src/settings.ts). Created and shown the same way as About
/// (destroyed when closed, created hidden and shown on the front end's signal).
fn show_settings_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(SETTINGS_WINDOW) {
        return present_auxiliary_window(&win);
    }
    tauri::WebviewWindowBuilder::new(
        app,
        SETTINGS_WINDOW,
        tauri::WebviewUrl::App("settings.html".into()),
    )
    .title("Astragal Settings")
    .inner_size(860.0, 760.0)
    .min_inner_size(640.0, 400.0)
    .theme(Some(tauri::Theme::Dark))
    .background_color(tauri::window::Color(0x11, 0x11, 0x11, 0xff))
    .visible(false)
    .center()
    .build()
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Commands that read or write the config file are accepted only from the Settings window
/// (there is no reason for a terminal window's webview to call them).
fn require_settings_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == SETTINGS_WINDOW {
        Ok(())
    } else {
        Err("Only the Settings window can change the config file".to_string())
    }
}

#[tauri::command]
fn settings_window_ready(app: AppHandle) -> Result<(), String> {
    match app.get_webview_window(SETTINGS_WINDOW) {
        Some(win) => present_auxiliary_window(&win),
        None => Ok(()),
    }
}

/// The content when Settings is opened. The file is reread every time; the overridden keys are those
/// read at startup
#[tauri::command]
fn settings_snapshot(window: WebviewWindow) -> Result<settings::SettingsSnapshot, String> {
    require_settings_window(&window)?;
    let state = window.state::<AppState>();
    Ok(settings::snapshot(
        &state.config.path,
        &state.config.override_keys,
    ))
}

#[tauri::command]
fn settings_save(
    window: WebviewWindow,
    request: settings::SaveRequest,
) -> Result<settings::SaveOutcome, settings::SaveError> {
    require_settings_window(&window)?;
    let state = window.state::<AppState>();
    let outcome = settings::save(&state.config.path, &request, &state.config.override_keys)?;
    Ok(apply_saved(window.app_handle(), outcome))
}

/// Post-save handling. Applies what can be applied without a restart and returns whether the rest needs one
fn apply_saved(app: &AppHandle, mut outcome: settings::SaveOutcome) -> settings::SaveOutcome {
    apply_display(app, &outcome.config);
    let state = app.state::<AppState>();
    outcome.restart_needed = outcome.override_command != state.startup_override_command
        || settings::needs_restart(&outcome.config, &state.config.config, &state.config.override_segments);
    outcome
}

/// Replaces the parts of the saved config that apply without a restart (font, theme, panes) and
/// sends them to main and small
fn apply_display(app: &AppHandle, saved: &config::Config) {
    let state = app.state::<AppState>();
    let Ok(mut display) = state.display.lock() else {
        return;
    };
    let next = settings::live_display(saved, &display, &state.config.override_segments);
    if next == *display {
        return;
    }
    *display = next.clone();
    drop(display);
    for label in ["main", "small"] {
        if let Err(e) = app.emit_to(label, "display-config-changed", &next) {
            eprintln!("astragal: could not send the new display settings to {label}: {e}");
        }
    }
}

/// Called only when text editing is opened (API keys written directly in the file are visible as is)
#[tauri::command]
fn settings_read_text(window: WebviewWindow) -> Result<String, String> {
    require_settings_window(&window)?;
    settings::read_text(&window.state::<AppState>().config.path)
}

#[tauri::command]
fn settings_save_text(
    window: WebviewWindow,
    text: String,
) -> Result<settings::SaveOutcome, settings::SaveError> {
    require_settings_window(&window)?;
    let outcome = settings::save_text(&window.state::<AppState>().config.path, &text)?;
    Ok(apply_saved(window.app_handle(), outcome))
}

/// Runs config_override_command as a test. Returns only the number of keys it overrides.
/// Waiting for 1Password approval can take tens of seconds, so it runs on a blocking thread
#[tauri::command]
async fn settings_test_override(window: WebviewWindow, command: String) -> Result<usize, String> {
    require_settings_window(&window)?;
    let path = window.state::<AppState>().config.path.clone();
    tauri::async_runtime::spawn_blocking(move || settings::test_override(&path, &command))
        .await
        .map_err(|e| e.to_string())?
}

/// Opens the config file with the OS's default app (an escape hatch to a text editor)
#[tauri::command]
fn settings_open_file(window: WebviewWindow) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    require_settings_window(&window)?;
    let path = window.state::<AppState>().config.path.clone();
    window
        .opener()
        .open_path(path.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Available AI Tools: whether the CLI tools can be found (ai_tools.rs). `request` holds the CLI
/// commands being typed
#[tauri::command]
async fn settings_detect_tools(
    window: WebviewWindow,
    request: ai_tools::DetectRequest,
) -> Result<ai_tools::DetectResult, String> {
    require_settings_window(&window)?;
    let shell = window
        .app_handle()
        .state::<AppState>()
        .config
        .config
        .shell
        .resolve_command();
    tauri::async_runtime::spawn_blocking(move || ai_tools::detect(&request, &shell))
        .await
        .map_err(|e| e.to_string())
}

/// The config is read only once at startup, so applying it needs a restart. Open tabs are closed
#[tauri::command]
fn settings_restart(window: WebviewWindow) -> Result<(), String> {
    require_settings_window(&window)?;
    window.app_handle().restart()
}

/// Brings an auxiliary window created on each open, such as About / Third-Party Licenses, to the front.
fn present_auxiliary_window(win: &WebviewWindow) -> Result<(), String> {
    let _ = move_to_cursor_monitor(win);
    win.show().map_err(|e| e.to_string())?;
    win.set_focus().map_err(|e| e.to_string())
}

/// The signal that the About screen has finished drawing. Only now is the window shown.
#[tauri::command]
fn about_window_ready(app: AppHandle) -> Result<(), String> {
    match app.get_webview_window("about") {
        Some(win) => present_auxiliary_window(&win),
        None => Ok(()),
    }
}

/// The licenses of the dependencies included in the distribution. THIRD-PARTY-NOTICES.txt at the
/// repository root is embedded at build time (generated by `pnpm notices`).
const THIRD_PARTY_NOTICES: &str = include_str!("../../THIRD-PARTY-NOTICES.txt");

#[tauri::command]
fn third_party_notices() -> &'static str {
    THIRD_PARTY_NOTICES
}

/// Shows the Third-Party Licenses window. Created and shown the same way as About
/// (destroyed when closed, created hidden and shown on the front end's signal).
fn show_licenses_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("licenses") {
        return present_auxiliary_window(&win);
    }
    tauri::WebviewWindowBuilder::new(
        app,
        "licenses",
        tauri::WebviewUrl::App("licenses.html".into()),
    )
    .title("Third-Party Licenses")
    .inner_size(640.0, 560.0)
    .min_inner_size(400.0, 300.0)
    .theme(Some(tauri::Theme::Dark))
    .background_color(tauri::window::Color(0x11, 0x11, 0x11, 0xff))
    .visible(false)
    .center()
    .build()
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// The signal that the Third-Party Licenses screen has finished drawing.
#[tauri::command]
fn licenses_window_ready(app: AppHandle) -> Result<(), String> {
    match app.get_webview_window("licenses") {
        Some(win) => present_auxiliary_window(&win),
        None => Ok(()),
    }
}

/// For the menu bar. A template image uses only alpha, so this is dedicated single-color +
/// transparent artwork. Reusing the app icon loses its shading and turns into a black blob.
#[cfg(target_os = "macos")]
fn tray_icon() -> Result<tauri::image::Image<'static>, tauri::Error> {
    tauri::image::Image::from_bytes(include_bytes!("../icons/tray-mac.png"))
}

/// The Windows tray has no notion of templates, so the color image is used as is.
#[cfg(not(target_os = "macos"))]
fn tray_icon() -> Result<tauri::image::Image<'static>, tauri::Error> {
    tauri::image::Image::from_bytes(include_bytes!("../icons/tray-win.png"))
}

fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let show_small = MenuItemBuilder::with_id("show_small", "Show Small Window").build(app)?;
    let toggle = MenuItemBuilder::with_id("toggle", "Show Window").build(app)?;
    let separator = tauri::menu::PredefinedMenuItem::separator(app)?;
    let about = MenuItemBuilder::with_id("about", "About Astragal").build(app)?;
    let settings = MenuItemBuilder::with_id("settings", "Settings…").build(app)?;
    let licenses = MenuItemBuilder::with_id("licenses", "Third-Party Licenses").build(app)?;
    let check_for_updates = update::menu_item(app)?;
    let mouse_integration = CheckMenuItemBuilder::with_id(
        mouse_integration::TRAY_MENU_ID,
        mouse_integration::MENU_LABEL,
    )
    .checked(mouse_integration::is_enabled(app))
    .build(app)?;
    mouse_integration::register_item(app, mouse_integration.clone());
    let copy_output =
        MenuItemBuilder::with_id(copy_output::TRAY_MENU_ID, copy_output::MENU_LABEL).build(app)?;
    let autostart = CheckMenuItemBuilder::with_id("autostart", "Launch at Login")
        .checked(autostart_enabled(app))
        .build(app)?;
    #[cfg(target_os = "macos")]
    let install_cli =
        MenuItemBuilder::with_id("install_cli", "Install 'astragal' Command in PATH").build(app)?;
    let close = MenuItemBuilder::with_id("close", "Close").build(app)?;

    let menu = MenuBuilder::new(app)
        .item(&show_small)
        .item(&toggle)
        .item(&separator)
        .item(&copy_output)
        .item(&mouse_integration)
        .separator()
        .item(&settings)
        .item(&autostart);
    #[cfg(target_os = "macos")]
    let menu = menu.item(&install_cli);
    let menu = menu
        // Adding the same PredefinedMenuItem twice would put one NSMenuItem in two places on macOS
        // and break it. The second one is a separate instance
        .separator()
        .item(&about)
        .item(&licenses)
        .item(&check_for_updates)
        .item(&close)
        .build()?;

    let tray = TrayIconBuilder::new()
        .icon(tray_icon()?)
        // Ignored outside macOS
        .icon_as_template(true);
    // Left click shows the popover. The menu is moved to right click.
    //
    // On macOS the menu is not left attached to the status item. When an NSStatusItem has a menu,
    // AppKit opens it on click. tray-icon 0.24 implements `show_menu_on_left_click(false)` by
    // intercepting clicks with a subview (TaoTrayTarget) laid over the button, but on a real machine
    // the menu appeared on left click too (CYBERNEURA-DEV-954). Where the interception fails has not
    // been determined (candidates include the order of processing on the OS side, and that the
    // subview's frame is fitted only once at creation). Without a menu attached, AppKit has no path to
    // open it by itself, so it is attached and opened only on right click, and removed when closed
    // (`popup_tray_menu`).
    #[cfg(not(target_os = "macos"))]
    let tray = tray.menu(&menu).show_menu_on_left_click(false);
    #[cfg(target_os = "macos")]
    let context_menu = menu.clone();
    let _tray = tray
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "show_small" => {
                let _ = show_small_window(app.clone());
            }
            "toggle" => {
                let _ = toggle_window(app.clone());
            }
            "about" => {
                if let Err(e) = show_about_window(app) {
                    eprintln!("astragal: failed to show the about window: {e}");
                }
            }
            "settings" => {
                if let Err(e) = show_settings_window(app) {
                    eprintln!("astragal: failed to show the settings window: {e}");
                }
            }
            "licenses" => {
                if let Err(e) = show_licenses_window(app) {
                    eprintln!("astragal: failed to show the licenses window: {e}");
                }
            }
            // This handler gets every menu event of the app, so this also covers the app menu's item
            update::MENU_ID => update::check(app),
            mouse_integration::TRAY_MENU_ID => mouse_integration::toggle(app),
            copy_output::TRAY_MENU_ID => copy_output::request(app),
            "autostart" => toggle_autostart(app, &autostart),
            #[cfg(target_os = "macos")]
            "install_cli" => install_cli_command(app),
            "close" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(move |tray, event| {
            let app = tray.app_handle();
            // The position also arrives with events other than clicks (hover etc.), so remember it
            // every time. It is also used to align the arrow when opened through the menu.
            if let Some(next) = tray_icon_geometry(&event)
                .and_then(|(position, rect)| tray_anchor(app, position, rect))
            {
                if let Ok(mut anchor) = app.state::<AppState>().tray_anchor.lock() {
                    *anchor = Some(next);
                }
            }
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    let _ = toggle_small_window(app.clone(), true);
                }
                // On macOS menus normally open on press, so open it on Down
                #[cfg(target_os = "macos")]
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Down,
                    ..
                } => popup_tray_menu(tray, &context_menu),
                _ => {}
            }
        })
        .build(app)?;

    Ok(())
}

/// Attaches the menu to the status item and opens it only on right click, and removes it when closed
/// (see `setup_tray`).
///
/// Tray events arrive on the main thread, and `set_menu` / `with_inner_tray_icon` run immediately
/// when called from the main thread. `show_menu` (= the button's `performClick:`) does not return
/// until the menu closes when the status item has a menu, so it is safe to remove it once it returns.
/// The chosen item's event is queued on the event loop and reaches `on_menu_event` after the menu is
/// removed (the handler dispatches on the item id, not the menu, so it works even after removal).
#[cfg(target_os = "macos")]
fn popup_tray_menu(tray: &tauri::tray::TrayIcon, menu: &tauri::menu::Menu<tauri::Wry>) {
    if let Err(e) = tray.set_menu(Some(menu.clone())) {
        eprintln!("astragal: failed to attach the tray menu: {e}");
        return;
    }
    if let Err(e) = tray.with_inner_tray_icon(|inner| inner.show_menu()) {
        eprintln!("astragal: failed to show the tray menu: {e}");
    }
    if let Err(e) = tray.set_menu(None::<tauri::menu::Menu<tauri::Wry>>) {
        eprintln!("astragal: failed to detach the tray menu: {e}");
    }
}

/// The launch-at-login registration: a plist in `~/Library/LaunchAgents` on macOS, the Run registry
/// key on Windows. Whether it is registered exists only on the OS side (not in the app's settings).
///
/// tauri-plugin-autostart is not used: it cannot adjust the registered executable path, so the
/// problems in `autostart_program` / `check_registrable` below could not be avoided.
fn autostart_entry(app: &AppHandle) -> Result<auto_launch::AutoLaunch, String> {
    // Do not canonicalize. For an app placed behind a symbolic link, registering the per-version real
    // path would stop it launching once an update removes the old version. On Windows it becomes a
    // `\\?\` path, which cannot be used as a Run registry value either
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut builder = auto_launch::AutoLaunchBuilder::new();
    builder
        .set_app_name(&app.package_info().name)
        .set_app_path(&autostart_program(&exe.display().to_string()))
        .set_args(&[MINIMIZED_ARG]);
    // AppleScript login items cannot pass arguments, so it could not start in the menu bar only
    #[cfg(target_os = "macos")]
    builder.set_use_launch_agent(true);
    builder.build().map_err(|e| e.to_string())
}

/// How the executable is written in the launch-at-login registration. auto-launch 0.5 writes
/// `path args` into Windows' Run key as is, so a path with spaces (a per-user install with a space
/// in the user name, etc.) gets cut off. It is wrapped in quotes.
#[cfg(windows)]
fn autostart_program(exe: &str) -> String {
    quote_windows_program(exe)
}

#[cfg(not(windows))]
fn autostart_program(exe: &str) -> String {
    exe.to_string()
}

/// Whether the path may be newly registered. auto-launch 0.5 embeds the path in the macOS plist
/// without XML escaping, so `&` `<` `>` produce a broken plist: the registration counts as successful
/// but never launches. Escaping it would fail auto-launch's existence check instead, so registration
/// is refused.
///
/// Not applied to checking or removing: if the app is moved after registration, the leftover
/// registration could not be removed.
fn check_registrable(entry: &auto_launch::AutoLaunch) -> Result<(), String> {
    let path = entry.get_app_path();
    if cfg!(target_os = "macos") && !plist_safe(path) {
        return Err(format!(
            "The app's path contains a character that cannot be registered (& < >): {path}"
        ));
    }
    Ok(())
}

#[cfg_attr(not(windows), allow(dead_code))]
fn quote_windows_program(exe: &str) -> String {
    format!("\"{exe}\"")
}

fn plist_safe(path: &str) -> bool {
    !path.contains(['&', '<', '>'])
}

/// Whether launch at login is enabled
fn autostart_enabled(app: &AppHandle) -> bool {
    match autostart_entry(app).and_then(|entry| entry.is_enabled().map_err(|e| e.to_string())) {
        Ok(enabled) => enabled,
        Err(e) => {
            eprintln!("astragal: failed to read the launch-at-login setting: {e}");
            false
        }
    }
}

/// Toggles launch at login and resyncs the check mark with the actual state.
///
/// CheckMenuItem flips its own check mark on click, so if the toggle fails the display and reality
/// diverge. The mark is decided from the OS side's state, not from the flipped display.
fn toggle_autostart(app: &AppHandle, item: &CheckMenuItem<tauri::Wry>) {
    let result = autostart_entry(app).and_then(|entry| {
        let changed = if entry.is_enabled().map_err(|e| e.to_string())? {
            entry.disable()
        } else {
            check_registrable(&entry)?;
            entry.enable()
        };
        changed.map_err(|e| e.to_string())
    });
    // This comes from the tray, so often no window is shown. warn() is shown only when a terminal is
    // opened, so report it in a dialog
    if let Err(e) = result {
        let message = format!("Failed to change the launch-at-login setting: {e}");
        eprintln!("astragal: {message}");
        app.dialog()
            .message(message)
            .title("Launch at Login")
            .kind(MessageDialogKind::Error)
            .show(|_| {});
    }
    let _ = item.set_checked(autostart_enabled(app));
}

/// Creates `/usr/local/bin/astragal` and reports the result in a dialog (this comes from the tray, so
/// `warn()` would not reach anyone). It asks for administrator rights, so the menu thread is not blocked
#[cfg(target_os = "macos")]
fn install_cli_command(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let (message, kind) = match cli::install_command() {
            Ok(None) => return,
            Ok(Some(target)) => (
                format!(
                    "Installed {} -> {}\n\nRun a command in a new tab with:\n  astragal -e 'command'",
                    cli::INSTALL_PATH,
                    target.display()
                ),
                MessageDialogKind::Info,
            ),
            Err(e) => {
                eprintln!("astragal: failed to install the command: {e}");
                (
                    format!("Failed to install {}:\n{e}", cli::INSTALL_PATH),
                    MessageDialogKind::Error,
                )
            }
        };
        app.dialog()
            .message(message)
            .title("Install 'astragal' Command")
            .kind(kind)
            .show(|_| {});
    });
}

/// Whether an anchor in logical points falls inside this monitor's rectangle.
///
/// A Monitor's position / size are "the logical CGDisplayBounds values x that monitor's own scale",
/// so they are divided by their own scale back into logical points before comparing.
fn anchor_on_monitor(
    anchor: &TrayAnchor,
    monitor_x: f64,
    monitor_y: f64,
    monitor_width: f64,
    monitor_height: f64,
    scale: f64,
) -> bool {
    let left = monitor_x / scale;
    let top = monitor_y / scale;
    anchor.center_x >= left
        && anchor.center_x < left + monitor_width / scale
        && anchor.bottom >= top
        && anchor.bottom < top + monitor_height / scale
}

/// The monitor containing the anchor. Falls back to the primary if none is found.
fn monitor_containing(app: &AppHandle, anchor: &TrayAnchor) -> Option<tauri::Monitor> {
    app.available_monitors()
        .ok()
        .and_then(|monitors| {
            monitors.into_iter().find(|monitor| {
                anchor_on_monitor(
                    anchor,
                    monitor.position().x as f64,
                    monitor.position().y as f64,
                    monitor.size().width as f64,
                    monitor.size().height as f64,
                    monitor.scale_factor(),
                )
            })
        })
        .or_else(|| app.primary_monitor().ok().flatten())
}

/// The monitor the mouse cursor is on.
///
/// The units do not match, so physical values cannot be compared as is. `cursor_position` returns
/// "global logical coordinates x the primary's scale", while a `Monitor`'s position / size are
/// "the logical CGDisplayBounds values x that monitor's own scale", which disagree when scales are
/// mixed. Both are divided by their own scale back into logical points.
fn cursor_logical(app: &AppHandle) -> Option<(f64, f64)> {
    let primary_scale = app.primary_monitor().ok().flatten()?.scale_factor();
    let cursor = app.cursor_position().ok()?;
    Some((cursor.x / primary_scale, cursor.y / primary_scale))
}

/// The monitor containing a point in logical coordinates.
fn monitor_at(app: &AppHandle, x: f64, y: f64) -> Option<tauri::Monitor> {
    app.available_monitors().ok()?.into_iter().find(|monitor| {
        let scale = monitor.scale_factor();
        let left = monitor.position().x as f64 / scale;
        let top = monitor.position().y as f64 / scale;
        let right = left + monitor.size().width as f64 / scale;
        let bottom = top + monitor.size().height as f64 / scale;
        x >= left && x < right && y >= top && y < bottom
    })
}

fn monitor_with_cursor(app: &AppHandle) -> Option<tauri::Monitor> {
    let (x, y) = cursor_logical(app)?;
    monitor_at(app, x, y)
}

/// Takes the cursor position at the time of the event and the rectangle from events usable for
/// recording the anchor. Both are converted with the same scale (that of the display the tray is on).
///
/// `Move` and `Leave` are left out. Their Rect has the same value as `Enter` and adds no information,
/// while events fired as the cursor moves are the most likely to have left for another display before
/// being handled and to throw off the scale estimate in `tray_anchor`. With `Leave` the cursor is
/// certainly off the icon. Only `Enter` and clicks, which stay on the icon, are used.
fn tray_icon_geometry(
    event: &TrayIconEvent,
) -> Option<(&tauri::PhysicalPosition<f64>, &tauri::Rect)> {
    match event {
        TrayIconEvent::Click { position, rect, .. }
        | TrayIconEvent::DoubleClick { position, rect, .. }
        | TrayIconEvent::Enter { position, rect, .. } => Some((position, rect)),
        _ => None,
    }
}

/// Whether the cursor has not moved since the event.
///
/// `captured` is the cursor position the event recorded (physical). If the `scale` estimate is right
/// and the cursor has not moved, the value converted back to logical matches the current position.
/// If the cursor left for a display with a different scale, they differ here and it is rejected.
///
/// Known limit: if the cursor has moved to just about `captured / scale`, a wrong scale matches too
/// (for example, the real cursor sitting at 806, which is physical 1612 at scale 1 converted back with
/// scale 2). Neither `Rect` nor `position` carries anything that pins down the tray's scale (both are
/// physical values in the same unknown scale), so this overlap cannot be ruled out by cross-checking.
/// When hit, the popover appears once on another display, and it corrects itself the next time the
/// icon is touched.
fn cursor_is_stable(captured: (f64, f64), scale: f64, current: (f64, f64)) -> bool {
    (captured.0 / scale - current.0).abs() <= CURSOR_DRIFT_TOLERANCE
        && (captured.1 / scale - current.1).abs() <= CURSOR_DRIFT_TOLERANCE
}

/// macOS's tray-icon returns a Rect already converted to physical with the status item window's
/// backingScaleFactor, so the scale passed here is effectively unused (a fallback for other
/// platforms).
fn tray_anchor(
    app: &AppHandle,
    captured: &tauri::PhysicalPosition<f64>,
    rect: &tauri::Rect,
) -> Option<TrayAnchor> {
    // The Rect does not tell which display's scale its physical values were converted with.
    // When a tray event fires the cursor is on the icon, so the scale is taken from the monitor the
    // cursor is on, treated as the monitor the tray is on.
    //
    // Dividing by each candidate monitor's own scale and testing does not fix it: with mixed scales,
    // the divided result can also fall inside another monitor's logical rectangle.
    let cursor = cursor_logical(app)?;
    let monitor = monitor_at(app, cursor.0, cursor.1)?;
    let scale = monitor.scale_factor();

    // If the cursor moved between the event being queued and being handled, the monitor above is not
    // necessarily the display the tray is on. Compare with the position the event itself recorded,
    // and drop the record if it moved (keeping the previous anchor).
    //
    // Checking only whether the converted anchor lies on that monitor is not enough: coordinates
    // shrunk by a wrong scale can fall inside another monitor's logical rectangle.
    if !cursor_is_stable((captured.x, captured.y), scale, cursor) {
        return None;
    }

    let position = rect.position.to_physical::<f64>(scale);
    let size = rect.size.to_physical::<f64>(scale);
    Some(TrayAnchor {
        center_x: (position.x + size.width / 2.0) / scale,
        top: position.y / scale,
        bottom: (position.y + size.height) / scale,
    })
}

/// Registers the configured global hotkeys.
///
/// A failed registration is not silently disabled but left as a warning. However, macOS's
/// RegisterEventHotKey registers per process and returns success even when another app or the
/// system holds the same combination. Then no warning appears and the key simply never arrives,
/// so "no warning" does not mean "it works".
fn setup_hotkeys(app: &AppHandle, hotkeys: &config::HotkeyConfig) {
    register_hotkey(app, hotkeys.window(), toggle_window);
    register_hotkey(app, hotkeys.small_window(), show_small_window);
}

fn register_hotkey(
    app: &AppHandle,
    shortcut: Option<&str>,
    action: fn(AppHandle) -> Result<(), String>,
) {
    let Some(shortcut) = shortcut else {
        return;
    };
    let result = app
        .global_shortcut()
        .on_shortcut(shortcut, move |app, _shortcut, event| {
            // Both press and release arrive, so unless only the press is taken it toggles twice
            if event.state == ShortcutState::Pressed {
                if let Err(e) = action(app.clone()) {
                    eprintln!("astragal: hotkey action failed: {e}");
                }
            }
        });
    if let Err(e) = result {
        warn(app, format!("failed to register hotkey {shortcut}: {e}"));
    }
}

fn warn(app: &AppHandle, message: String) {
    eprintln!("astragal: {message}");
    if let Ok(mut warnings) = app.state::<AppState>().warnings.lock() {
        warnings.push(message);
    }
}

/// An argument error that reached the main instance. On macOS it was already rejected and shown on
/// the terminal side (`relaunch_from_terminal`). The Windows release build uses the GUI subsystem and
/// stderr goes nowhere, so it is reported in a dialog (otherwise nobody could tell why no tab opened)
fn report_cli_error(app: &AppHandle, error: &str) {
    eprintln!("astragal: {error}");
    #[cfg(windows)]
    app.dialog()
        .message(format!("{error}\n\n{}", cli::USAGE))
        .title("Astragal")
        .kind(MessageDialogKind::Error)
        .show(|_| {});
    #[cfg(not(windows))]
    let _ = app;
}

/// When the main instance receives `--help` (on Windows, and when sent to an already running
/// instance). On macOS it was already shown on the terminal side (`relaunch_from_terminal`), so
/// nothing is done
fn report_cli_help(app: &AppHandle) {
    #[cfg(windows)]
    app.dialog()
        .message(cli::USAGE)
        .title("Astragal")
        .kind(MessageDialogKind::Info)
        .show(|_| {});
    #[cfg(not(windows))]
    let _ = app;
}

/// Hides the window on the red button instead of closing it. Closing destroys the webview with it,
/// so reopening from the tray could not restore it and the terminal sessions would be lost.
fn hide_on_close(win: &WebviewWindow) {
    let target = win.clone();
    win.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            if target.hide().is_ok() {
                dock_follows(&target, false);
            }
        }
    });
}

/// Hides the window when it loses focus.
///
/// Only "a blur after having gained focus once" counts. During the startup sequence, window creation
/// and the app activation order send blurs even to windows that never had focus. Hiding on those
/// would make the window vanish right after it is shown.
fn hide_on_blur<F: Fn() + Send + 'static>(win: &WebviewWindow, on_hide: F) {
    let focused_once = AtomicBool::new(false);
    let target = win.clone();
    win.on_window_event(move |event| {
        let tauri::WindowEvent::Focused(focused) = event else {
            return;
        };
        if *focused {
            focused_once.store(true, Ordering::Relaxed);
        } else if focused_once.swap(false, Ordering::Relaxed) {
            // A sheet on this window (the ⌘Q question) takes the focus from it; hiding the
            // window would take the sheet away with it
            #[cfg(target_os = "macos")]
            if quit::has_sheet(&target) == Some(true) {
                return;
            }
            if target.hide().is_ok() {
                dock_follows(&target, false);
            }
            on_hide();
        }
    });
}

// ── App Entry ────────────────────────────────────────────────────────────────

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "macos")]
    if let Some(code) = cli::relaunch_from_terminal() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = cli::forward_without_pipes() {
        std::process::exit(code);
    }
    // The Windows release build uses the GUI subsystem, so printing here is invisible.
    // It is shown in a dialog after startup (`report_cli_help`)
    #[cfg(not(windows))]
    if cli::parse(std::env::args()).is_ok_and(|parsed| parsed.help) {
        print!("{}", cli::USAGE);
        return;
    }

    crash_log::install();

    // Settle the config before showing any window (this includes running config_override_command,
    // so it can take a few seconds here).
    let loaded_config = config::load();
    if let Some(warning) = &loaded_config.warning {
        eprintln!("astragal: {warning}");
    }

    let builder = tauri::Builder::default();
    // Replace Hide (Cmd+H) and About in the default app menu with our own items (`app_menu`)
    #[cfg(target_os = "macos")]
    let builder = builder
        .menu(app_menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            quit::MENU_ID => app.exit(0),
            APP_MENU_HIDE_ID => hide_all_windows(app),
            mouse_integration::APP_MENU_ID => mouse_integration::toggle(app),
            copy_output::APP_MENU_ID => copy_output::request(app),
            APP_MENU_ABOUT_ID => {
                if let Err(e) = show_about_window(app) {
                    eprintln!("astragal: failed to show the about window: {e}");
                }
            }
            APP_MENU_SETTINGS_ID => {
                if let Err(e) = show_settings_window(app) {
                    eprintln!("astragal: failed to show the settings window: {e}");
                }
            }
            APP_MENU_LICENSES_ID => {
                if let Err(e) = show_licenses_window(app) {
                    eprintln!("astragal: failed to show the licenses window: {e}");
                }
            }
            _ => {}
        });
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            let launch = match cli::parse(&args) {
                Ok(parsed) => {
                    // When launch at login runs on top of an already running instance, show no window
                    if launched_minimized(&args) {
                        return;
                    }
                    if parsed.help {
                        report_cli_help(app);
                    }
                    queue_launch(app, &parsed, Some(std::path::Path::new(&cwd)))
                }
                Err(e) => {
                    report_cli_error(app, &e);
                    None
                }
            };
            if let Some(win) = app.get_webview_window("main") {
                // Send it before present so that it arrives before the shown signal (refillIfEmpty)
                if let Some(info) = launch {
                    let _ = win.emit_to("main", LAUNCH_REQUESTED_EVENT, info);
                }
                let _ = move_to_cursor_monitor(&win);
                let _ = present_window(&win);
            }
        }))
        .manage(agent_process::AgentState::default())
        .manage(chat_window::ChatWindowState::default())
        .manage(mouse_integration::MouseIntegrationState::default())
        .manage(copy_output::CopyOutputState::default())
        .manage(AppState {
            sessions: Mutex::new(Vec::new()),
            next_tab_id: Mutex::new(0),
            config: loaded_config.clone(),
            display: Mutex::new(config::DisplayConfig::from_config(&loaded_config.config)),
            startup_override_command: settings::file_override_command(&loaded_config.path),
            warnings: Mutex::new(Vec::new()),
            tray_anchor: Mutex::new(None),
            blur_hidden_at: Mutex::new(None),
            notification_clicked_at: Mutex::new(None),
            suppress_blur_record: AtomicBool::new(false),
            last_anchor: Mutex::new(None),
            launch_requests: Mutex::new(Vec::new()),
            next_launch_id: Mutex::new(0),
        })
        .setup(move |app| {
            // Stay out of the Dock at startup; only while main is shown is it Regular
            // (`dock_follows`). A --minimized launch at login stays resident in the menu bar only.
            // LSUIElement in Info.plist works only for the bundle, and dev runs execute the bare
            // binary, so it is also set at run time.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            // ⌘Q asks before quitting (quit.rs)
            #[cfg(target_os = "macos")]
            quit::watch_command_q(app.handle());

            match cli::parse(std::env::args()) {
                Ok(parsed) => {
                    if parsed.help {
                        report_cli_help(app.handle());
                    }
                    let cwd = std::env::current_dir().ok();
                    queue_launch(app.handle(), &parsed, cwd.as_deref());
                }
                Err(e) => report_cli_error(app.handle(), &e),
            }

            let cfg = &loaded_config.config;
            setup_tray(app.handle())?;
            setup_hotkeys(app.handle(), &cfg.hotkeys);

            // Create the small window first, so that the focus change from creating it does not
            // happen after main is shown.
            let small_spec = cfg.small_window();
            let small_win = tauri::WebviewWindowBuilder::new(
                app,
                "small",
                tauri::WebviewUrl::App("small.html".into()),
            )
            .title("")
            .inner_size(small_spec.width, small_spec.height)
            .resizable(true)
            .decorations(false)
            .theme(Some(tauri::Theme::Dark))
            // Make the background transparent so that the area around the popover's arrow is cut out
            .transparent(true)
            .visible(false)
            .center()
            .build()?;
            hide_on_close(&small_win);
            copy_output::track_focus(&small_win);
            if small_spec.hide_on_blur {
                let handle = app.handle().clone();
                hide_on_blur(&small_win, move || {
                    record_blur_hide(&handle);
                });
            }

            // main is created hidden by tauri.conf.json and shown after the settings are applied.
            if let Some(win) = app.get_webview_window("main") {
                let main_spec = cfg.main_window();
                let _ = win.set_size(LogicalSize::new(main_spec.width, main_spec.height));
                let _ = win.center();
                let _ = move_to_cursor_monitor(&win);
                hide_on_close(&win);
                copy_output::track_focus(&win);
                if main_spec.hide_on_blur {
                    hide_on_blur(&win, || {});
                }
                // A launch at login stays resident in the menu bar only. main is shown from the tray
                // menu or a hotkey (present_window tells the front end it was shown)
                if !launched_minimized(std::env::args()) {
                    dock_follows(&win, true);
                    win.show()?;
                    let _ = win.set_focus();
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            agent_process::agent_reset,
            agent_process::agent_start,
            agent_process::agent_write,
            agent_process::agent_stop,
            chat_window::set_chat_open,
            ai_suggest_command,
            tab_summary_generate,
            command_suggest_generate,
            app_info,
            mouse_integration::mouse_integration,
            mouse_integration::set_mouse_integration,
            copy_output::copy_text,
            about_window_ready,
            third_party_notices,
            licenses_window_ready,
            settings_window_ready,
            settings_snapshot,
            settings_save,
            settings_read_text,
            settings_save_text,
            settings_test_override,
            settings_open_file,
            settings_restart,
            settings_detect_tools,
            request_small_anchor,
            create_terminal,
            pending_launches,
            write_stdin,
            resize_terminal,
            close_terminal,
            running_command,
            set_tab_name,
            remote_drop_target,
            remote_drop_upload,
            toggle_window,
            show_small_window,
            hide_window,
            show_window,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                agent_process::stop_all_and_wait(app);
                update::relaunch_after_exit(app);
            }
            // A click on the Dock icon (and reopening the already running .app from Finder).
            // The icon is in the Dock only while main is shown, but bring main forward if it is
            // behind other apps
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                // Clicking a notification may reopen the app as well. Bringing main forward would take
                // the focus from the popover the notification has just opened, which hides it
                let from_notification = app
                    .state::<AppState>()
                    .notification_clicked_at
                    .lock()
                    .is_ok_and(|mut clicked| {
                        // Only one reopen belongs to the click; the next is the Dock icon
                        clicked
                            .take()
                            .is_some_and(|at| at.elapsed() < NOTIFICATION_REOPEN_WINDOW)
                    });
                if !from_notification {
                    let _ = show_window(app.clone());
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

    /// Picks the names of the direct dependency crates that go into the distribution from Cargo.toml.
    /// Only the one-line `name = ...` form in `[dependencies]` and `[target.'cfg(..)'.dependencies]`
    /// is read (the `[dependencies.foo]` form is not picked up). Build / dev dependencies are not
    /// shipped, so they are left out. A target dependency only for a target that is not distributed
    /// (Linux) is outside the targets in about.toml, so it is not in the notices and this test fails.
    /// Exclude it here in that case.
    fn direct_rust_dependencies(manifest: &str) -> Vec<String> {
        let mut section = String::new();
        let mut names = Vec::new();
        for line in manifest.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                section = line.to_string();
                continue;
            }
            let shipped = section == "[dependencies]"
                || (section.starts_with("[target.") && section.ends_with(".dependencies]"));
            if !shipped || line.starts_with('#') {
                continue;
            }
            if let Some((name, _)) = line.split_once('=') {
                names.push(name.trim().to_string());
            }
        }
        names
    }

    /// The names of package.json's dependencies (the runtime dependencies vite bundles).
    fn direct_npm_dependencies() -> Vec<String> {
        let package: serde_json::Value =
            serde_json::from_str(include_str!("../../package.json")).expect("package.json parses");
        package["dependencies"]
            .as_object()
            .expect("package.json has dependencies")
            .keys()
            .cloned()
            .collect()
    }

    /// A Windows checkout has CRLF through autocrlf, so line endings are normalized before reading
    /// (otherwise searches that include newlines, like `"\nimporters:\n"`, miss).
    fn lf(text: &str) -> String {
        text.replace("\r\n", "\n")
    }

    /// The (package name, version) pairs listed in THIRD-PARTY-NOTICES.txt's "Used by:" blocks.
    /// Generated entries run separator line -> `License: ...` -> blank line -> "Used by:", so only
    /// that sequence is read as a block (the same text inside a license body does not count).
    /// The npm and Rust parts are split by the "# Rust crates" heading.
    fn packages_in_notices(notices: &str, section: &str) -> Vec<(String, String)> {
        let text = match section {
            "npm" => notices.split("# Rust crates").next(),
            "rust" => notices.split("# Rust crates").nth(1),
            _ => None,
        }
        .expect("the notices file has a Rust crates heading");
        let separator = "=".repeat(80);
        let mut packages = Vec::new();
        let mut in_block = false;
        let mut after_separator = false;
        let mut after_license = false;
        for line in text.lines() {
            if in_block {
                let mut words = line.strip_prefix("  ").unwrap_or("").split(' ');
                match (words.next(), words.next()) {
                    (Some(name), Some(version)) if !name.is_empty() => {
                        packages.push((name.to_string(), version.to_string()));
                    }
                    _ => in_block = false,
                }
                continue;
            }
            in_block = after_license && line == "Used by:";
            after_license = (after_separator && line.starts_with("License: "))
                || (after_license && line.is_empty());
            after_separator = line == separator;
        }
        packages
    }

    /// Cargo.lock's [[package]] blocks: (name, version, the dependencies lines).
    fn locked_rust_packages(lock: &str) -> Vec<(String, String, Vec<String>)> {
        lock.split("[[package]]")
            .skip(1)
            .map(|block| {
                let field = |key: &str| {
                    block
                        .lines()
                        .find_map(|line| line.strip_prefix(key))
                        .map(|rest| rest.trim().trim_matches('"').to_string())
                        .unwrap_or_default()
                };
                let deps = block
                    .lines()
                    .filter_map(|line| line.strip_prefix(" \""))
                    .map(|line| line.trim_end_matches("\",").to_string())
                    .collect();
                (field("name = "), field("version = "), deps)
            })
            .collect()
    }

    /// The version Cargo.lock chose for astragal's direct dependency `name`. When the same crate is
    /// present in two or more versions, the root's dependencies write it as `name version`.
    fn resolved_rust_version(lock: &[(String, String, Vec<String>)], name: &str) -> String {
        let root = lock
            .iter()
            .find(|(crate_name, _, _)| crate_name == "astragal")
            .expect("Cargo.lock has the astragal package");
        let entry = root
            .2
            .iter()
            .find(|dep| *dep == name || dep.starts_with(&format!("{name} ")))
            .unwrap_or_else(|| panic!("{name} is not a dependency of astragal in Cargo.lock"));
        // With the same name and version but a different source it is `name version (source)`,
        // so take only the second word
        match entry.split(' ').nth(1) {
            Some(version) => version.to_string(),
            None => {
                let mut versions = lock
                    .iter()
                    .filter(|(crate_name, _, _)| crate_name == name)
                    .map(|(_, version, _)| version.clone());
                let version = versions.next().expect("the crate is in Cargo.lock");
                assert!(versions.next().is_none(), "{name} has several versions in Cargo.lock");
                version
            }
        }
    }

    /// The (name, version) pairs that `.` (this project) in pnpm-lock.yaml's importers chose for its
    /// dependencies. They come as three lines: `name:` -> `specifier:` -> `version:`.
    fn resolved_npm_versions(lock: &str) -> Vec<(String, String)> {
        let importer = lock
            .split("\nimporters:\n")
            .nth(1)
            .expect("pnpm-lock.yaml has an importers section")
            .split("\npackages:\n")
            .next()
            .expect("importers come before packages");
        let mut resolved = Vec::new();
        let mut name = String::new();
        let mut in_dependencies = false;
        for line in importer.lines() {
            if line.starts_with("    ") && !line.starts_with("     ") {
                in_dependencies = line == "    dependencies:";
                continue;
            }
            if !in_dependencies {
                continue;
            }
            if let Some(key) = line.strip_prefix("      ").filter(|rest| !rest.starts_with(' ')) {
                name = key.trim_end_matches(':').trim_matches('\'').to_string();
            } else if let Some(version) = line.strip_prefix("        version: ") {
                // The parentheses for peer dependencies are not in the notices' version
                let version = version.split('(').next().unwrap_or(version).trim();
                resolved.push((name.clone(), version.to_string()));
            }
        }
        resolved
    }

    /// Whether each direct dependency is listed with the version Cargo.lock chose. Checking only names
    /// would pass when the old version of an upgraded dependency remains as a transitive dependency.
    #[test]
    fn third_party_notices_list_every_direct_rust_dependency() {
        // Arrange
        let deps = direct_rust_dependencies(&lf(include_str!("../Cargo.toml")));
        assert!(deps.contains(&"tauri".to_string()), "parsed deps: {deps:?}");
        let lock = locked_rust_packages(&lf(include_str!("../Cargo.lock")));
        let listed = packages_in_notices(&lf(THIRD_PARTY_NOTICES), "rust");
        assert!(listed.len() > 100, "parsed notices: {listed:?}");

        // Act
        let missing: Vec<(String, String)> = deps
            .iter()
            .map(|name| (name.clone(), resolved_rust_version(&lock, name)))
            .filter(|entry| !listed.contains(entry))
            .collect();

        // Assert
        assert!(missing.is_empty(), "not in THIRD-PARTY-NOTICES.txt (run `pnpm notices`): {missing:?}");
    }

    /// If a listed crate's version disagrees with Cargo.lock, a dependency was upgraded without
    /// running `pnpm notices`.
    #[test]
    fn third_party_notices_match_cargo_lock_versions() {
        // Arrange
        let lock = locked_rust_packages(&lf(include_str!("../Cargo.lock")));
        let listed = packages_in_notices(&lf(THIRD_PARTY_NOTICES), "rust");
        assert!(listed.len() > 100, "parsed notices: {listed:?}");

        // Act
        let stale: Vec<&(String, String)> = listed
            .iter()
            .filter(|(name, version)| {
                !lock.iter().any(|(n, v, _)| n == name && v == version)
            })
            .collect();

        // Assert
        assert!(stale.is_empty(), "not in Cargo.lock (run `pnpm notices`): {stale:?}");
    }

    /// Whether each direct dependency is listed with the version pnpm-lock.yaml chose. The npm part of
    /// the notices is written from the package.json files in node_modules, so updating the lock and
    /// forgetting to install and regenerate leaves the old version.
    #[test]
    fn third_party_notices_list_every_npm_runtime_dependency() {
        // Arrange
        let deps = direct_npm_dependencies();
        assert!(deps.contains(&"xterm".to_string()), "parsed deps: {deps:?}");
        let resolved = resolved_npm_versions(&lf(include_str!("../../pnpm-lock.yaml")));
        assert_eq!(resolved.len(), deps.len(), "parsed lock importer: {resolved:?}");
        let listed = packages_in_notices(&lf(THIRD_PARTY_NOTICES), "npm");

        // Act
        let missing: Vec<&(String, String)> =
            resolved.iter().filter(|entry| !listed.contains(entry)).collect();
        let unknown: Vec<&(String, String)> =
            listed.iter().filter(|entry| !resolved.contains(entry)).collect();

        // Assert
        assert!(missing.is_empty(), "not in THIRD-PARTY-NOTICES.txt (run `pnpm notices`): {missing:?}");
        assert!(unknown.is_empty(), "not in pnpm-lock.yaml (run `pnpm notices`): {unknown:?}");
    }

    /// The same results on a Windows checkout (CRLF). On CI's windows-latest it failed because
    /// pnpm-lock.yaml's importers were not found.
    #[test]
    fn notices_parsers_accept_crlf() {
        // Arrange
        let notices = "x\r\n# Rust crates\r\n\r\n".to_string()
            + &"=".repeat(80)
            + "\r\nLicense: MIT\r\n\r\nUsed by:\r\n  serde 1.0.0 (u)\r\n\r\ntext\r\n";
        let lock = "lockfileVersion: '9.0'\r\nimporters:\r\n  .:\r\n    dependencies:\r\n      xterm:\r\n        specifier: ^5\r\n        version: 5.3.0\r\npackages:\r\n";

        // Act
        let listed = packages_in_notices(&lf(&notices), "rust");
        let resolved = resolved_npm_versions(&lf(lock));

        // Assert
        assert_eq!(listed, vec![("serde".to_string(), "1.0.0".to_string())]);
        assert_eq!(resolved, vec![("xterm".to_string(), "5.3.0".to_string())]);
    }

    /// A Retina primary (logical 1512x982, scale 2) with an external FHD display (1920x1080,
    /// scale 1) to its right. Expressed in the physical values Monitor returns.
    const PRIMARY: (f64, f64, f64, f64, f64) = (0.0, 0.0, 3024.0, 1964.0, 2.0);
    const EXTERNAL: (f64, f64, f64, f64, f64) = (1512.0, 0.0, 1920.0, 1080.0, 1.0);

    fn on(anchor: &TrayAnchor, m: (f64, f64, f64, f64, f64)) -> bool {
        anchor_on_monitor(anchor, m.0, m.1, m.2, m.3, m.4)
    }

    #[test]
    fn anchor_on_external_display_does_not_match_primary() {
        // Arrange
        // The tray is toward the left of the external display (logical x=1612).
        // Back when physical values were compared as is, it also fell inside the primary's rectangle
        // [0,3024), the primary matched first, and the popover appeared on another screen.
        let anchor = TrayAnchor {
            center_x: 1612.0,
            top: 0.0,
            bottom: 24.0,
        };

        // Act / Assert
        assert!(!on(&anchor, PRIMARY));
        assert!(on(&anchor, EXTERNAL));
    }

    #[test]
    fn anchor_on_primary_display_does_not_match_external() {
        // Arrange
        let anchor = TrayAnchor {
            center_x: 1400.0,
            top: 0.0,
            bottom: 24.0,
        };

        // Act / Assert
        assert!(on(&anchor, PRIMARY));
        assert!(!on(&anchor, EXTERNAL));
    }

    #[test]
    fn monitor_right_edge_is_exclusive() {
        // Arrange
        // The primary's logical width is 1512. The right edge itself belongs to the external display.
        let edge = TrayAnchor {
            center_x: 1512.0,
            top: 0.0,
            bottom: 24.0,
        };
        let inside = TrayAnchor {
            center_x: 1511.0,
            top: 0.0,
            bottom: 24.0,
        };

        // Act / Assert
        assert!(!on(&edge, PRIMARY));
        assert!(on(&edge, EXTERNAL));
        assert!(on(&inside, PRIMARY));
    }

    #[test]
    fn anchor_below_the_primary_display_is_not_on_it() {
        // Arrange
        // The primary's logical height is 1964/2 = 982. Back when physical values were compared as is,
        // logical y=1000 was also below 1964 and so judged inside.
        let anchor = TrayAnchor {
            center_x: 700.0,
            top: 976.0,
            bottom: 1000.0,
        };

        // Act / Assert
        assert!(!on(&anchor, PRIMARY));
        // The external display's logical height is 1080 so y fits, but x is off to the left
        assert!(!on(&anchor, EXTERNAL));
    }

    #[test]
    fn cursor_moved_to_a_display_with_another_scale_is_rejected() {
        // Arrange
        // The event fired at the tray on the external display (scale 1), and before it was handled
        // the cursor moved to (700, 500) on the primary (scale 2). The event's recorded position is
        // physical 1612. Checking only "whether the converted value lies in the rectangle" lets
        // 1612/2 = 806 fit in the primary's logical area and pass, so it is rejected by comparing
        // with the recorded position.
        let captured = (1612.0, 24.0);

        // Act
        let stable = cursor_is_stable(captured, 2.0, (700.0, 500.0));

        // Assert
        assert!(!stable);
    }

    #[test]
    fn cursor_still_on_the_tray_icon_is_accepted() {
        // Arrange
        // The cursor stays on the tray of the external display (scale 1). The recorded position is
        // physical 1612, and 1612 in logical too. Converted back with scale 1 it matches the current
        // position.
        let captured = (1612.0, 12.0);

        // Act / Assert
        assert!(cursor_is_stable(captured, 1.0, (1612.0, 12.0)));
        // Converting the same record back with the primary's scale is far off
        assert!(!cursor_is_stable(captured, 2.0, (1612.0, 12.0)));
    }

    #[test]
    fn small_cursor_drift_while_hovering_is_tolerated() {
        // Arrange
        let captured = (1612.0, 12.0);

        // Act / Assert
        assert!(cursor_is_stable(captured, 1.0, (1616.0, 14.0)));
        assert!(!cursor_is_stable(captured, 1.0, (1640.0, 12.0)));
    }

    #[test]
    fn ai_environment_describes_wsl_as_linux() {
        // Act
        let (wsl_os, wsl_shell) = ai_environment("Windows", "wsl");
        let (ps_os, ps_shell) = ai_environment("Windows", "powershell");
        let (mac_os, mac_shell) = ai_environment("macOS", "zsh");

        // Assert
        assert!(wsl_os.starts_with("Linux"));
        assert!(wsl_shell.contains("default shell"));
        assert_eq!((ps_os.as_str(), ps_shell.as_str()), ("Windows", "powershell"));
        assert_eq!((mac_os.as_str(), mac_shell.as_str()), ("macOS", "zsh"));
    }

    #[test]
    fn popover_drops_below_a_menu_bar_icon() {
        // Arrange
        // An icon in the macOS menu bar (the top of the primary)
        let anchor = TrayAnchor {
            center_x: 1400.0,
            top: 0.0,
            bottom: 24.0,
        };

        // Act
        let (y, side) = popover_y(&anchor, 0.0, 982.0, 600.0);

        // Assert
        assert_eq!(side, PopoverSide::Below);
        assert_eq!(y, 24.0);
    }

    #[test]
    fn popover_rises_above_a_taskbar_icon() {
        // Arrange
        // An icon in the notification area of the Windows taskbar (at the bottom, 48 high). Logical 1920x1080
        let anchor = TrayAnchor {
            center_x: 1800.0,
            top: 1036.0,
            bottom: 1060.0,
        };

        // Act
        let (y, side) = popover_y(&anchor, 0.0, 1080.0, 600.0);

        // Assert
        assert_eq!(side, PopoverSide::Above);
        assert_eq!(y, 436.0);
    }

    #[test]
    fn popover_taller_than_the_space_above_stays_on_screen() {
        // Arrange
        let anchor = TrayAnchor {
            center_x: 1800.0,
            top: 1036.0,
            bottom: 1060.0,
        };

        // Act
        let (y, side) = popover_y(&anchor, 0.0, 1080.0, 1200.0);

        // Assert
        assert_eq!(side, PopoverSide::Above);
        assert_eq!(y, SCREEN_EDGE_MARGIN);
    }

    #[test]
    fn popover_side_is_sent_in_lowercase() {
        // Act
        let json = serde_json::to_value(PopoverAnchor {
            arrow_x: 12.5,
            side: PopoverSide::Above,
        })
        .expect("should serialize");

        // Assert
        assert_eq!(
            json,
            serde_json::json!({ "arrow_x": 12.5, "side": "above" })
        );
    }

    #[test]
    fn tray_guess_follows_the_taskbar_edge() {
        // Arrange
        // A logical 1920x1080 monitor. The taskbar is 48 thick (62 when vertical)
        let monitor = LogicalRect {
            left: 0.0,
            top: 0.0,
            right: 1920.0,
            bottom: 1080.0,
        };
        let area = |left, top, right, bottom| LogicalRect {
            left,
            top,
            right,
            bottom,
        };

        // Act / Assert
        assert_eq!(
            windows_tray_guess(&monitor, &area(0.0, 0.0, 1920.0, 1032.0)),
            (1920.0 - SCREEN_EDGE_MARGIN, 1032.0)
        );
        assert_eq!(
            windows_tray_guess(&monitor, &area(0.0, 48.0, 1920.0, 1080.0)),
            (1920.0 - SCREEN_EDGE_MARGIN, 48.0)
        );
        assert_eq!(
            windows_tray_guess(&monitor, &area(62.0, 0.0, 1920.0, 1080.0)),
            (31.0, 1080.0)
        );
        assert_eq!(
            windows_tray_guess(&monitor, &area(0.0, 0.0, 1858.0, 1080.0)),
            (1889.0, 1080.0)
        );
    }

    #[test]
    fn exit_notice_waits_until_output_goes_quiet() {
        // Act / Assert
        // If output has stopped, report at once
        assert_eq!(exit_notice_wait(EXIT_OUTPUT_QUIET, Duration::ZERO), None);
        // If output is still flowing, wait only for the rest of the quiet period
        assert_eq!(
            exit_notice_wait(Duration::from_millis(50), Duration::from_secs(1)),
            Some(EXIT_OUTPUT_QUIET - Duration::from_millis(50))
        );
        // Report at the limit even if output does not stop
        assert_eq!(exit_notice_wait(Duration::ZERO, EXIT_DRAIN_LIMIT), None);
        assert_eq!(
            exit_notice_wait(Duration::ZERO, EXIT_DRAIN_LIMIT - Duration::from_millis(10)),
            Some(Duration::from_millis(10))
        );
    }

    #[test]
    fn shell_label_drops_the_exe_extension_only() {
        // Act / Assert
        assert_eq!(shell_label(std::path::Path::new("/bin/zsh")), "zsh");
        assert_eq!(
            shell_label(std::path::Path::new("powershell.exe")),
            "powershell"
        );
        assert_eq!(shell_label(std::path::Path::new("PWSH.EXE")), "PWSH");
        assert_eq!(
            shell_label(std::path::Path::new("/usr/bin/python3.12")),
            "python3.12"
        );
    }

    #[test]
    fn default_hotkeys_are_parsable() {
        // Arrange
        let hotkeys = config::HotkeyConfig::default();

        // Act
        let window = Shortcut::from_str(hotkeys.window().expect("should be set"))
            .expect("window hotkey should parse");
        let small = Shortcut::from_str(hotkeys.small_window().expect("should be set"))
            .expect("small_window hotkey should parse");

        // Assert
        assert_eq!(window.key, Code::KeyA);
        assert_eq!(
            window.mods,
            Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER
        );
        assert_eq!(small.key, Code::KeyA);
        assert_eq!(
            small.mods,
            Modifiers::SHIFT | Modifiers::ALT | Modifiers::SUPER
        );
    }

    #[test]
    fn minimized_only_with_the_autostart_argument() {
        assert!(launched_minimized([
            "/Applications/Astragal.app/Contents/MacOS/astragal",
            "--minimized",
        ]));
        assert!(!launched_minimized(["astragal"]));
        assert!(!launched_minimized(["astragal", "--minimize"]));
        assert!(!launched_minimized(["astragal", "-e", "--minimized"]));
        assert!(!launched_minimized(["astragal", "--minimized", "-e", "top"]));
    }

    #[test]
    fn windows_autostart_program_is_quoted() {
        assert_eq!(
            quote_windows_program(r"C:\Users\Jane Doe\AppData\Local\Astragal\astragal.exe"),
            r#""C:\Users\Jane Doe\AppData\Local\Astragal\astragal.exe""#
        );
    }

    #[test]
    fn plist_unsafe_paths_are_detected() {
        assert!(plist_safe("/Applications/Astragal.app"));
        assert!(!plist_safe("/Applications/Tools & Apps/Astragal.app"));
        assert!(!plist_safe("/Users/a/<x>/Astragal.app"));
    }

    #[test]
    fn empty_hotkey_disables_the_binding() {
        // Arrange
        let hotkeys = config::HotkeyConfig {
            window: Some("  ".to_string()),
            small_window: None,
        };

        // Act & Assert
        assert!(hotkeys.window().is_none());
        assert!(hotkeys.small_window().is_none());
    }
}
