mod about;
mod agent_process;
mod ai;
mod ai_tools;
mod chat_window;
mod cli;
mod command_suggest;
mod config;
mod crash_log;
mod mouse_integration;
#[cfg(target_os = "macos")]
mod objc_exception;
#[cfg(target_os = "macos")]
mod quit;
mod remote_drop;
mod settings;
mod shell_integration;
mod tab_summary;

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
    _integration: Option<shell_integration::Integration>,
}

struct AppState {
    sessions: Mutex<Vec<Option<PtySession>>>,
    next_tab_id: Mutex<u32>,
    config: config::LoadedConfig,
    /// フォント・テーマ・ペインの分割の今の値。Settings で保存すると再起動せずに差し替わる
    /// (`config` は起動時のまま。それ以外の設定は再起動で反映する)
    display: Mutex<config::DisplayConfig>,
    /// 起動時にファイルに書かれていた config_override_command (変えたら再起動が要る)
    startup_override_command: Option<String>,
    /// 起動後に判明した警告 (ホットキーの登録失敗など)。設定の警告と一緒に
    /// ターミナルへ表示する。
    warnings: Mutex<Vec<String>>,
    /// 最後にイベントを受けたトレイアイコンの位置 (物理ピクセル)
    tray_anchor: Mutex<Option<TrayAnchor>>,
    /// small ウインドウが blur で隠れた時刻。トレイクリックのトグル判定に使う。
    blur_hidden_at: Mutex<Option<Instant>>,
    /// 自分から hide() した時に飛んでくる blur を、記録から除くための印。
    suppress_blur_record: AtomicBool,
    /// 最後に送ったツノの位置。フロントの購読が間に合わなかった時に送り直す。
    last_anchor: Mutex<Option<PopoverAnchor>>,
    /// コマンドライン (`-e` 等) から届き、まだタブになっていない要求。
    /// main の front が `create_terminal` に id を渡して取り出す
    launch_requests: Mutex<Vec<cli::LaunchRequest>>,
    next_launch_id: Mutex<u32>,
}

/// トレイアイコンの中心 x と上端・下端 y (グローバル論理ポイント)
#[derive(Debug, Clone, Copy)]
struct TrayAnchor {
    center_x: f64,
    top: f64,
    bottom: f64,
}

/// 吹き出しをトレイアイコンのどちら側に出したか。ツノの向きを front に伝える。
///
/// macOS のメニューバーは画面の上端にあるので常に `Below`。Windows のタスクバーは
/// 既定で下端にあり、その場合はアイコンの上に出す (下に出すと画面外へはみ出す)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum PopoverSide {
    Below,
    Above,
}

/// 吹き出しの位置とツノの位置。表示のたびに front へ送り、取りこぼした時は送り直す。
#[derive(Debug, Clone, Copy, Serialize)]
struct PopoverAnchor {
    /// ウインドウ左端からトレイアイコン中心までの距離 (論理ピクセル)
    arrow_x: f64,
    /// ツノを出す辺。`Below` なら上辺、`Above` なら下辺
    side: PopoverSide,
}

/// Windows でシェルの終了を知らせる前に、出力が途切れていることを求める時間。
/// 読み出しスレッドがこの時間何も送っていなければ、残りの出力は送り終えたとみなす
const EXIT_OUTPUT_QUIET: Duration = Duration::from_millis(200);
/// 出力が途切れなくても終了を知らせるまでの上限 (終了後も出力を続ける孫プロセス対策)
const EXIT_DRAIN_LIMIT: Duration = Duration::from_secs(5);
/// トレイアイコンの位置が取れない時に使うメニューバーの高さ (論理ピクセル)
const MENU_BAR_HEIGHT: f64 = 24.0;
/// 画面端に張り付かせない余白 (論理ピクセル)
const SCREEN_EDGE_MARGIN: f64 = 8.0;
/// blur で隠れた直後の表示要求を「閉じる操作」とみなす猶予
const BLUR_HIDE_GUARD: Duration = Duration::from_millis(250);
/// トレイイベントの記録位置と現在のカーソルのずれを許容する幅 (論理ピクセル)。
/// 超えたらイベント発生後にカーソルが動いたとみなし、アンカーの更新を見送る。
const CURSOR_DRIFT_TOLERANCE: f64 = 8.0;
/// main / small を表示した時に、そのウインドウへ送るイベント
const WINDOW_SHOWN_EVENT: &str = "window-shown";
/// コマンドラインからタブを開く要求が届いた時に main へ送るイベント
const LAUNCH_REQUESTED_EVENT: &str = "launch-requested";
use cli::MINIMIZED_ARG;

/// メニューバーだけに常駐した状態で起動するか (ログイン時の自動起動)。
/// `-e` より後ろの `--minimized` はコマンドの引数なので数えない。タブを開く要求が
/// 一緒なら、そのタブを見せるために main を出す
fn launched_minimized<I: IntoIterator<Item = S>, S: AsRef<str>>(args: I) -> bool {
    cli::parse(args).is_ok_and(|parsed| parsed.minimized && !parsed.opens_tab())
}

// ── Commands ─────────────────────────────────────────────────────────────────

/// フロントに渡す設定。ウインドウ設定は Rust 側で適用済みなので含めない。
#[derive(Serialize)]
struct FrontendConfig {
    font: config::FontConfig,
    terminal: config::TerminalConfig,
    theme: BTreeMap<String, String>,
    /// タブのラベルに使う、起動するコマンドのファイル名
    shell_name: String,
    config_path: String,
    warning: Option<String>,
    /// Ask AI (Cmd+I) を出すか。API キーなど他の ai の設定は webview に渡さない
    ai_enabled: bool,
    /// タブ名と要約の自動生成。provider と API キーは webview に渡さない
    tab_summary: FrontendTabSummary,
    /// ↓ キーのコマンド提案。provider と API キーは webview に渡さない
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

    // 開き直したウインドウ (Settings で保存した後の再読み込み等) も今の値で始める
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

/// AI の機能が使う設定と、CLI をログインシェル越しに起動するためのシェル。
/// State は await を跨いで持てないので、先に複製して取り出す
fn app_config(app: &AppHandle) -> (config::Config, std::path::PathBuf) {
    let state = app.state::<AppState>();
    let config = state.config.config.clone();
    let shell = config.shell.resolve_command();
    (config, shell)
}

/// タブ名と要約を作る (tab_summary.rs)。`content` はフロントが切り出したタブの末尾の行、
/// `other_titles` は他のタブの今の名前 (重ならないようにするため)。
#[tauri::command]
async fn tab_summary_generate(
    app: AppHandle,
    content: String,
    other_titles: Vec<String>,
) -> Result<tab_summary::TabSummary, String> {
    // State は await を跨いで持てないので、使う値を先に取り出す
    let (config, shell) = app_config(&app);
    tab_summary::generate(&config, &shell, &content, &other_titles).await
}

/// ↓ キーのコマンド提案 (command_suggest.rs)。`turns` はフロントが選んだ直近の完了した
/// コマンドと出力 (秘密らしい語を含むターンは除いてある)、`cwd` は OSC 7 の今のディレクトリ。
/// 打ち込みはフロントが行い、実行はしない。
#[tauri::command]
async fn command_suggest_generate(
    app: AppHandle,
    cwd: Option<String>,
    turns: Vec<String>,
) -> Result<Option<String>, String> {
    let (config, shell) = app_config(&app);
    command_suggest::suggest(&config, &shell, cwd.as_deref(), &turns).await
}

/// Ask AI: 依頼からシェルコマンドを 1 行作ってもらう。打ち込みはフロントが行い、
/// 実行はしない (ai.rs の冒頭を参照)。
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

/// Ask AI に伝える OS とシェル。Windows で `shell.command: wsl.exe` (README に載せている
/// 構成) の時、pty の中は Linux のシェルなので、ホストの Windows を伝えると PowerShell の
/// 構文や Windows のパスが返ってくる。WSL の既定シェルは distro ごとに違い、外からは
/// 分からないので「既定のシェル」とだけ書く。
fn ai_environment(host_os: &str, shell: &str) -> (String, String) {
    if host_os == "Windows" && shell.eq_ignore_ascii_case("wsl") {
        return (
            "Linux (a WSL distribution on Windows; Windows drives are under /mnt)".to_string(),
            "the distribution's default shell (usually bash)".to_string(),
        );
    }
    (host_os.to_string(), shell.to_string())
}

/// タブのラベルに使う、起動するコマンドの名前。Windows の実行ファイルは `.exe` を
/// 落とす (`powershell.exe 1` より `powershell 1` の方が読みやすい)。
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

fn shell_command(shell: &config::ShellConfig, launch: Option<&cli::LaunchRequest>) -> CommandBuilder {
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
    // Finder / open から起動したアプリは LANG を持たない。未設定のままだと
    // シェルや各種コマンドが出力を UTF-8 として扱わず、日本語が壊れる。
    if std::env::var_os("LANG").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
    for (key, value) in &shell.env {
        cmd.env(key, value);
    }
    // GUI 起動時の cwd は / なので、ターミナルの開始位置としては使えない。
    if let Some(dir) = launch
        .and_then(|launch| launch.cwd.clone())
        .or_else(dirs::home_dir)
    {
        cmd.cwd(dir);
    }
    cmd
}

/// タブを開く要求を積む。main の front が起動前なら、起動時に `pending_launches` で拾う
fn queue_launch(app: &AppHandle, args: &cli::CliArgs, caller_cwd: Option<&std::path::Path>) -> Option<LaunchInfo> {
    let state = app.state::<AppState>();
    let mut next_id = state.next_launch_id.lock().ok()?;
    let request = cli::launch_request(*next_id, args, caller_cwd)?;
    *next_id += 1;
    let info = LaunchInfo::from(&request);
    state.launch_requests.lock().ok()?.push(request);
    Some(info)
}

/// front に渡すタブを開く要求。コマンド本体はラベルとしてだけ渡す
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

/// まだタブになっていない要求。main 以外には渡さない (CLI のタブは main に開く)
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

#[tauri::command]
fn create_terminal(app: AppHandle, window: WebviewWindow, launch: Option<u32>) -> Result<u32, String> {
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

    let mut cmd = shell_command(&app_state.config.config.shell, launch.as_ref());
    let integration = if window.label() == "main"
        // OSC 133 の境界はチャットの共有範囲と ↓ のコマンド提案 (command-suggest.ts) が使う
        && (app_state.config.config.agent_chat.enabled
            || app_state.config.config.command_suggest.enabled)
        && launch.as_ref().and_then(|l| l.exec.as_ref()).is_none()
    {
        shell_integration::install(&mut cmd, &app_state.config.config.shell)?
    } else {
        None
    };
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
    // 出力は pty を作ったウインドウにだけ送る。全ウインドウへブロードキャストすると、
    // もう一方は自分の知らない tab_id の出力を溜め続ける (捨てる術が無い)。
    let label = window.label().to_string();
    // 最後に出力を送った時刻。Windows で終了を知らせる前に、出力が途切れたことを
    // 確かめるのに使う (spawn_exit_waiter)
    let last_output = Arc::new(Mutex::new(Instant::now()));
    let last_output_reader = Arc::clone(&last_output);

    // Spawn reader thread: read from pty and send to frontend via events
    std::thread::spawn(move || {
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

    // Windows の ConPTY は、シェルが終了しても疑似コンソールを閉じるまで出力の
    // パイプを閉じない (portable-pty の ClosePseudoConsole は master の drop で走る)。
    // 読み出しスレッドの EOF を終了の合図にしていると、exit したタブが永久に残る。
    // Windows では子の終了を別スレッドで待って、そちらから終了を知らせる。
    // Unix は従来どおり EOF で知らせる (両方から送ると終了が 2 回届く)。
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

/// 子プロセスの終了を待ち、終了を front に知らせる (Windows 用。上の説明を参照)。
///
/// 終了の直前に出た出力は、まだ読み出しスレッドが送っている途中のことがある。
/// 固定時間だけ待つと大量の出力の末尾より先に終了が届くので、読み出しスレッドが
/// `EXIT_OUTPUT_QUIET` の間なにも送らなくなるまで待つ。同じウインドウへの emit は
/// 送った順に届くので、`[Process exited]` や close_on_exit によるタブの破棄が
/// 最後の出力より先に来ない。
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
            // 静かな時間は子の終了時点から数え始める。終了前に長く黙っていたシェルが
            // 最後に 1 行だけ書いて終わった時、その出力を読み出しスレッドが送る前に
            // 「もう静か」と判断しないため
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

/// 終了を知らせる前にあとどれだけ待つか。`None` なら今すぐ知らせる。
///
/// `idle` は最後に出力を送ってからの時間、`waited` は子の終了からの時間。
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

// ── Drop to Remote (scp) ─────────────────────────────────────────────────────

/// タブの pty の前面で動いている ssh の接続先、接続の同一性を比べる値 (`SshTarget::identity`)、
/// その ssh の環境変数。ssh でなければ (シェルのプロンプト、vim、ローカルのコマンド等) `None`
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

/// ドロップを受け付けるか。タブが ssh で繋いでいれば接続先を返す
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

/// ドロップされたファイルを scp で送る。`expected` は確認ダイアログを出した時の
/// `DropTarget::key` で、確認の間に ssh を抜けたり繋ぎ直したりしていたら送らない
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

/// 表示・非表示を切り替える。
///
/// `is_visible()` は他アプリの背後にある可視ウインドウでも true を返すので、
/// フォーカスも見ないと、ホットキーで前面に出すつもりが隠れてしまう。
fn toggle_visibility(win: &WebviewWindow) -> Result<(), String> {
    if win.is_visible().unwrap_or(false) && win.is_focused().unwrap_or(false) {
        win.hide().map_err(|e| e.to_string())?;
        dock_follows(win, false);
        return Ok(());
    }
    let _ = move_to_cursor_monitor(win);
    present_window(win)
}

/// ウインドウを前面に出し、front に表示されたことを伝える。
///
/// 表示の合図は front がタブを補充するのに使う (最後のタブを閉じたまま隠した
/// ウインドウを開き直すと、空のままでは何もできないため)。macOS の hide は
/// webview を破棄しないので、front 側からは「隠れていたのが出た」ことを
/// 確実には知れない。表示する側から送る。
fn present_window(win: &WebviewWindow) -> Result<(), String> {
    // Regular へ切り替えてから前に出す。逆順だと Accessory のまま set_focus した
    // ウインドウが、切り替えの拍子に前面から外れることがある
    dock_follows(win, true);
    win.show().map_err(|e| e.to_string())?;
    win.set_focus().map_err(|e| e.to_string())?;
    let _ = win.emit_to(win.label(), WINDOW_SHOWN_EVENT, ());
    Ok(())
}

/// main の表示・非表示に Dock アイコンを合わせる (macOS のみ)。
///
/// main を出している間だけ `Regular` にして Dock に出し、隠したら `Accessory` に戻す。
/// 吹き出し (small) や About 等は対象外で、それだけを開いても Dock には出さない。
/// main を出し入れする経路は全部ここを通すこと (`present_window` / `toggle_visibility` /
/// `hide_window` / `hide_on_close` / `hide_on_blur`)。漏れると Dock に残ったままになる。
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

/// アプリメニューの Hide 項目の id (`app_menu`)。
#[cfg(target_os = "macos")]
const APP_MENU_HIDE_ID: &str = "app_hide";

/// アプリメニューの About 項目の id (`app_menu`)。トレイメニューの "about" と分けてあるのは、
/// `TrayIconBuilder::on_menu_event` がアプリ全体のメニューイベントも受けるため
/// (同じ id だと 1 回の選択を両方のハンドラが処理する)。
#[cfg(target_os = "macos")]
const APP_MENU_ABOUT_ID: &str = "app_about";

/// アプリメニューの Settings… 項目の id。トレイの "settings" と分ける理由は About と同じ。
#[cfg(target_os = "macos")]
const APP_MENU_SETTINGS_ID: &str = "app_settings";

/// Tauri の既定のアプリメニュー (`Menu::default`) と同じ構成で、Hide と About と Quit を自前の項目に
/// 差し替えたもの (macOS のみ)。
///
/// 既定の Hide (`PredefinedMenuItem::hide`) は AppKit の `hide:` を直接呼ぶので、
/// `dock_follows` を通らずに main が消え、Dock にアイコンだけが残る。自前の項目にして
/// `dock_follows` を通す。Accessory の間もメニューは描画されないだけで Cmd+H は効くので、
/// どちらの状態でも同じ経路になる (`hide_all_windows`)。
/// Dock アイコンの右クリックメニューの「隠す」は AppKit が直接処理するため、ここでは
/// 拾えない (Dock アイコンが残るだけで、クリックすれば Reopen で main が出る)。
#[cfg(target_os = "macos")]
fn app_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{PredefinedMenuItem, SubmenuBuilder};

    let pkg_info = app.package_info();
    // 標準の About パネルは使わず、トレイと同じ About ウインドウを開く (CYBERNEURA-DEV-1214)。
    // 標準パネルのバージョン行は "Version <ApplicationVersion> (<Version>)" の 1 行で、
    // ビルド日時を「バージョンの下の行」に出す指定ができない
    let about = MenuItemBuilder::with_id(APP_MENU_ABOUT_ID, format!("About {}", pkg_info.name))
        .build(app)?;
    let hide = MenuItemBuilder::with_id(APP_MENU_HIDE_ID, format!("Hide {}", pkg_info.name))
        .accelerator("Cmd+H")
        .build(app)?;
    // Cmd+, は macOS の設定画面の定番。ターミナルのキーバインドには使っていない
    let settings = MenuItemBuilder::with_id(APP_MENU_SETTINGS_ID, "Settings…")
        .accelerator("Cmd+,")
        .build(app)?;
    let app_submenu = SubmenuBuilder::new(app, pkg_info.name.clone())
        .item(&about)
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
    // ショートカットは付けない。Cmd 系のキーはターミナルのキーバインドに使っており、
    // メニューのアクセラレータに奪われると WebView まで届かなくなる
    let mouse_integration = CheckMenuItemBuilder::with_id(
        mouse_integration::APP_MENU_ID,
        mouse_integration::MENU_LABEL,
    )
    .checked(mouse_integration::is_enabled(app))
    .build(app)?;
    let view = SubmenuBuilder::new(app, "View")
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

/// アプリメニューの Hide (`app_menu`)。AppKit の `hide:` と同じく全ウインドウを隠す。
/// About / Third-Party Licenses は隠しても破棄されないので、開き直せば
/// `present_auxiliary_window` で前に出る。
#[cfg(target_os = "macos")]
fn hide_all_windows(app: &AppHandle) {
    for win in app.webview_windows().values() {
        if win.hide().is_ok() {
            dock_follows(win, false);
        }
    }
}

/// カーソルが載っているディスプレイの中央へ移す。既にそのディスプレイに居る時は
/// 動かさない。手で置いた位置を毎回中央へ戻されると使いにくいため。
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

    // 論理ポイントに揃えて計算する。outer_size は移動元モニタの物理値なので、
    // 移動先の scale が違うと物理のままでは幅が食い違う。
    let scale = target.scale_factor();
    let win_scale = win.scale_factor().map_err(|e| e.to_string())?;
    let size = win.outer_size().map_err(|e| e.to_string())?;
    let win_width = size.width as f64 / win_scale;
    let win_height = size.height as f64 / win_scale;

    let left = target.position().x as f64 / scale;
    let top = target.position().y as f64 / scale;
    let mon_width = target.size().width as f64 / scale;
    let mon_height = target.size().height as f64 / scale;

    // 中央揃えの式は、ウインドウが移動先より大きいと負のオフセットになり、上端や
    // 左端が画面外へ出る。タイトルバーが画面外に出ると掴めなくなり、手で戻せない。
    let left_limit = left + SCREEN_EDGE_MARGIN;
    let top_limit = top + MENU_BAR_HEIGHT;
    let right_limit = left + mon_width - win_width - SCREEN_EDGE_MARGIN;
    let bottom_limit = top + mon_height - win_height - SCREEN_EDGE_MARGIN;

    let x = left + (mon_width - win_width) / 2.0;
    let y = top + (mon_height - win_height) / 2.0;
    // 入り切らない時は左上に寄せる (clamp は lo > hi でパニックするので分岐する)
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

    // 物理のまま渡すと tao が移動元ウインドウの scale で論理化するため、スケールの
    // 違うモニタへ動かす時にずれる。論理座標で渡して換算を挟ませない。
    win.set_position(LogicalPosition::new(x, y))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn show_small_window(app: AppHandle) -> Result<(), String> {
    toggle_small_window(app, false)
}

/// 吹き出しの表示・非表示を切り替える。
///
/// トレイの status item は自プロセスの NSWindow なので、`Click` が届く時点で
/// 吹き出しは既に key を失っている (`is_focused()` は常に false)。そのため
/// トレイ起点かどうかで閉じる判定を変える必要がある。
///
/// - `hide_on_blur` が有効: blur ハンドラが先に隠しているので、直後の表示要求を
///   「閉じる操作」とみなして捨てる (でないと閉じてすぐ開き直すだけになる)
/// - `hide_on_blur` が無効: blur では隠れないので、可視ならここで閉じる
///
/// blur の記録は自分の `hide()` でも立つため、ガードはトレイ起点の時だけ見る。
/// ホットキーやメニューから見てしまうと、連続操作が黙って捨てられる。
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

    // 吹き出しのツノをトレイアイコンの真下に合わせる。位置は画面端で
    // クランプするので、ウインドウ左端からのオフセットを front に渡す。
    // 位置決めに失敗しても、ウインドウ自体は出す (出ない方が困る)。
    let anchor = anchor_small_window(&app, &win).unwrap_or_else(|e| {
        eprintln!("astragal: failed to anchor the small window: {e}");
        // 位置決めに失敗してもツノは出す。出ないままだと吹き出しに見えない。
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

/// 表示中のツノの位置を送り直す。
///
/// アンカーは単発イベントなので、起動直後にフロントがリスナーを登録するより先に
/// 表示されると取りこぼす。フロントは購読の直後にこれを呼ぶ。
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

/// blur で隠れたことを記録する。自分から hide() した時の blur は数えない。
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

/// 自分から隠す。この hide が起こす blur は「フォーカスを失って隠れた」記録に
/// しない (記録するとトレイクリックのガードが誤爆する)。
fn hide_small_window(win: &WebviewWindow) -> Result<(), String> {
    let was_focused = win.is_focused().unwrap_or(false);
    // 印を立てるのは hide が成功してから。失敗して立てっぱなしにすると、
    // 次に本当にフォーカスを失った時の記録を食う。
    win.hide().map_err(|e| e.to_string())?;
    if was_focused {
        win.app_handle()
            .state::<AppState>()
            .suppress_blur_record
            .store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// 直前に blur で隠れたか。記録は 1 回だけ消費するので、次のクリックでは開く。
fn consume_recent_blur_hide(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let Ok(mut hidden_at) = state.blur_hidden_at.lock() else {
        return false;
    };
    hidden_at
        .take()
        .is_some_and(|at| at.elapsed() < BLUR_HIDE_GUARD)
}

/// トレイアイコンの真下 (Windows でタスクバーが下端にある時は真上) にウインドウを
/// 置き、ツノの位置と向きを返す。
fn anchor_small_window(app: &AppHandle, win: &WebviewWindow) -> Result<PopoverAnchor, String> {
    // outer_size は「今ウインドウが載っているモニタ」の物理値。移動先のスケールが
    // 違うと物理幅も変わるので、論理幅に戻してから使う。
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
        // トレイのイベントを一度も受けていない時 (ホットキーやメニューから先に
        // 開いた時) のフォールバック。
        None => fallback_tray_anchor(app, logical_width),
    };

    // メニューバーはアクティブなディスプレイに出るので、アイコンが乗っている
    // モニタを基準にする。primary 固定にすると、サブディスプレイから開いた時に
    // x だけプライマリ側へクランプされてウインドウが別画面に飛ぶ。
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

    // 物理のまま渡すと、tao が「移動元ウインドウの scale」で論理化するため、
    // スケールの違うモニタへ動かす時にずれる。論理座標で渡して換算を挟ませない。
    win.set_position(LogicalPosition::new(x, y))
        .map_err(|e| e.to_string())?;
    Ok(PopoverAnchor {
        arrow_x: anchor.center_x - x,
        side,
    })
}

/// 論理座標の矩形
#[derive(Debug, Clone, Copy)]
struct LogicalRect {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

/// Windows の通知領域のアイコンの位置 (center_x, y) を、モニタと作業領域の差から推測する。
///
/// 作業領域から外れている辺がタスクバーのある辺。通知領域は横置きなら右端、
/// 縦置き (左右) なら下端にある。center_x はアイコンの推定位置そのもので、
/// ウインドウの配置は anchor_small_window の画面端クランプに任せる (ここで幅の半分を
/// 引くと、ツノがアイコンから離れる)。
fn windows_tray_guess(monitor: &LogicalRect, work_area: &LogicalRect) -> (f64, f64) {
    if work_area.left > monitor.left {
        // 左の縦置き: タスクバーの幅の中央、作業領域の下端
        ((monitor.left + work_area.left) / 2.0, work_area.bottom)
    } else if work_area.right < monitor.right {
        // 右の縦置き
        ((work_area.right + monitor.right) / 2.0, work_area.bottom)
    } else if work_area.top > monitor.top {
        // 上端: 通知領域は右端、タスクバーの下端 (= 作業領域の上端)
        (work_area.right - SCREEN_EDGE_MARGIN, work_area.top)
    } else {
        // 下端 (既定)。自動的に隠す設定で作業領域がモニタ全体の時もここに来る
        (work_area.right - SCREEN_EDGE_MARGIN, work_area.bottom)
    }
}

/// 吹き出しの上端 y と、アイコンのどちら側に出すか。
///
/// アイコンがモニタの下半分にある時 (Windows のタスクバーが下端にある既定の配置) は
/// アイコンの上に出す。macOS のメニューバーは常に上端なので、従来どおり下に出る。
/// 上に出して画面の上端を越える時は、上端に揃える (タイトルバーの無いウインドウが
/// 画面外に出ると戻せない)。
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

/// トレイの位置が分からない時の仮のアンカー。
///
/// macOS はメニューバー (primary の上端中央) に置く。Windows はタスクバーの位置を
/// primary の作業領域 (タスクバーを除いた矩形) から推測する (windows_tray_guess)。
/// あくまで推測で、トレイのイベントを一度受ければ実際のアイコンの位置に置き直される。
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
    /// ビルド日時 (Unix 秒、UTC)。build.rs が埋め込み、ページがローカル時刻で出す
    built_at: i64,
    /// その日時でのローカルのタイムゾーン略称 (`JST` 等)。OS が持たない時 (Windows) は None
    zone: Option<String>,
    description: &'static str,
    repository_url: &'static str,
    vendor_name: &'static str,
    vendor_url: &'static str,
}

/// About ウインドウに出す情報。version は tauri.conf.json のものが入る。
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

/// About ウインドウを出す。閉じると破棄されるので、無ければ作り直す。
///
/// 常駐ウインドウと違って hide_on_close にしないのは、滅多に開かないものを
/// 起動時から抱えておく理由が無いため。
///
/// 新規に作る時は非表示のまま作り、front が描画を終えて `about_window_ready` を
/// 呼んでから出す。webview の初期背景が白なので、先に出すと一瞬白く光る。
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
    // 中身が常にダークなので、タイトルバーも OS の設定に関係なくダークに揃える
    .theme(Some(tauri::Theme::Dark))
    // ページが読み込まれるまでの間に NSWindow の地の色が見えないようにする。
    // styles.css の --terminal-background と同じ色
    .background_color(tauri::window::Color(0x11, 0x11, 0x11, 0xff))
    .visible(false)
    .center()
    .build()
    .map_err(|e| e.to_string())?;
    Ok(())
}

const SETTINGS_WINDOW: &str = "settings";

/// Settings ウインドウを出す (settings.rs / src/settings.ts)。作り方と出し方は About と同じ
/// (閉じると破棄、非表示で作って front の合図で出す)。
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

/// 設定ファイルを読み書きするコマンドは Settings ウインドウからだけ受け付ける
/// (ターミナルのウインドウの webview から呼ばれる理由が無い)。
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

/// Settings を開いた時の内容。ファイルは毎回読み直す。上書きされたキーは起動時に読んだもの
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

/// 保存の後始末。再起動せずに反映できる分を反映し、残りに再起動が要るかを返す
fn apply_saved(app: &AppHandle, mut outcome: settings::SaveOutcome) -> settings::SaveOutcome {
    apply_display(app, &outcome.config);
    let state = app.state::<AppState>();
    outcome.restart_needed = outcome.override_command != state.startup_override_command
        || settings::needs_restart(&outcome.config, &state.config.config, &state.config.override_segments);
    outcome
}

/// 保存した設定のうち、再起動せずに反映するもの (フォント・テーマ・ペイン) を差し替え、
/// main と small に送る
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

/// テキスト編集を開いた時だけ呼ぶ (ファイルに直接書いた API キーもそのまま見える)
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

/// config_override_command を試しに実行する。返すのは上書きするキーの数だけ。
/// 1Password の承認待ちで数十秒かかることがあるので、ブロッキングのスレッドで動かす
#[tauri::command]
async fn settings_test_override(window: WebviewWindow, command: String) -> Result<usize, String> {
    require_settings_window(&window)?;
    let path = window.state::<AppState>().config.path.clone();
    tauri::async_runtime::spawn_blocking(move || settings::test_override(&path, &command))
        .await
        .map_err(|e| e.to_string())?
}

/// 設定ファイルを OS の既定のアプリで開く (テキストエディタへの逃げ道)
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

/// Available AI Tools: CLI のツールが見つかるか (ai_tools.rs)。`request` は入力中の CLI command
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

/// 設定は起動時に一度だけ読むので、反映には再起動が要る。開いているタブは閉じる
#[tauri::command]
fn settings_restart(window: WebviewWindow) -> Result<(), String> {
    require_settings_window(&window)?;
    window.app_handle().restart()
}

/// About / Third-Party Licenses のような、開くたびに作る補助ウインドウを前面に出す。
fn present_auxiliary_window(win: &WebviewWindow) -> Result<(), String> {
    let _ = move_to_cursor_monitor(win);
    win.show().map_err(|e| e.to_string())?;
    win.set_focus().map_err(|e| e.to_string())
}

/// About 画面の描画が終わった合図。ここで初めてウインドウを出す。
#[tauri::command]
fn about_window_ready(app: AppHandle) -> Result<(), String> {
    match app.get_webview_window("about") {
        Some(win) => present_auxiliary_window(&win),
        None => Ok(()),
    }
}

/// 配布物に含まれる依存ライブラリのライセンス一覧。リポジトリ直下の
/// THIRD-PARTY-NOTICES.txt をビルド時に埋め込む (`pnpm notices` で生成する)。
const THIRD_PARTY_NOTICES: &str = include_str!("../../THIRD-PARTY-NOTICES.txt");

#[tauri::command]
fn third_party_notices() -> &'static str {
    THIRD_PARTY_NOTICES
}

/// Third-Party Licenses ウインドウを出す。作り方と出し方は About と同じ
/// (閉じると破棄、非表示で作って front の合図で出す)。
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

/// Third-Party Licenses 画面の描画が終わった合図。
#[tauri::command]
fn licenses_window_ready(app: AppHandle) -> Result<(), String> {
    match app.get_webview_window("licenses") {
        Some(win) => present_auxiliary_window(&win),
        None => Ok(()),
    }
}

/// メニューバー用。template 画像はアルファしか使われないので単色 + 透過の専用素材。
/// アプリアイコンを流用すると階調が落ちて黒い塊になる。
#[cfg(target_os = "macos")]
fn tray_icon() -> Result<tauri::image::Image<'static>, tauri::Error> {
    tauri::image::Image::from_bytes(include_bytes!("../icons/tray-mac.png"))
}

/// Windows のトレイに template の概念は無いのでカラーのまま使う。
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
    let mouse_integration = CheckMenuItemBuilder::with_id(
        mouse_integration::TRAY_MENU_ID,
        mouse_integration::MENU_LABEL,
    )
    .checked(mouse_integration::is_enabled(app))
    .build(app)?;
    mouse_integration::register_item(app, mouse_integration.clone());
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
        .item(&mouse_integration)
        .separator()
        .item(&settings)
        .item(&autostart);
    #[cfg(target_os = "macos")]
    let menu = menu.item(&install_cli);
    let menu = menu
        // 同じ PredefinedMenuItem を 2 回入れると、macOS では 1 つの NSMenuItem を 2 か所に
        // 置くことになり壊れる。2 本目は別のインスタンスにする
        .separator()
        .item(&about)
        .item(&licenses)
        .item(&close)
        .build()?;

    let tray = TrayIconBuilder::new()
        .icon(tray_icon()?)
        // macOS 以外では無視される
        .icon_as_template(true);
    // 左クリックは吹き出しを出す。メニューは右クリックに寄せる。
    //
    // macOS では status item に menu を付けたままにしない。NSStatusItem に menu が
    // 付いていると AppKit がクリックでそれを開く。tray-icon 0.24 はボタンに重ねた
    // サブビュー (TaoTrayTarget) でクリックを横取りして `show_menu_on_left_click(false)`
    // を実現しているが、実機では左クリックでもメニューが出ていた (CYBERNEURA-DEV-954)。
    // 横取りがどこで外れるのかは確かめられていない (OS 側の処理順、サブビューの frame が
    // 作成時に一度合わせるだけであること、等が候補)。menu を付けなければ AppKit が自分で
    // 開く経路そのものが無くなるので、右クリックの時だけ付けて開き、閉じたら外す
    // (`popup_tray_menu`)。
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
            mouse_integration::TRAY_MENU_ID => mouse_integration::toggle(app),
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
            // クリック以外 (hover 等) でも位置が届くので、来るたびに覚えておく。
            // メニュー経由で開いた時にもツノの位置合わせに使う。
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
                // macOS のメニューは押した時に開くのが標準なので Down で開く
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

/// 右クリックの時だけ status item に menu を付けて開き、閉じたら外す (`setup_tray` 参照)。
///
/// トレイのイベントは main スレッドで届き、`set_menu` / `with_inner_tray_icon` は
/// main スレッドからならその場で実行される。`show_menu` (= ボタンの `performClick:`) は
/// menu を付けた status item ではメニューを閉じるまで戻らないので、戻った時点で外してよい。
/// 選んだ項目のイベントはイベントループに積まれ、menu を外した後で `on_menu_event` に届く
/// (ハンドラは menu ではなく項目の id で振り分けるので、外してあっても動く)。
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

/// ログイン時の自動起動の登録。macOS は `~/Library/LaunchAgents` の plist、Windows は
/// Run レジストリ。登録の有無は OS 側にしか無い (アプリの設定には持たない)。
///
/// tauri-plugin-autostart は使わない。登録する実行ファイルのパスを加工できず、
/// 下記 `autostart_program` / `check_registrable` の問題を避けられないため。
fn autostart_entry(app: &AppHandle) -> Result<auto_launch::AutoLaunch, String> {
    // canonicalize しない。シンボリックリンク越しに置かれたアプリで版ごとの実体のパスを
    // 登録すると、更新で旧版が消えた時に起動しなくなる。Windows では `\\?\` 付きの
    // パスになり、Run レジストリの値としても使えない
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut builder = auto_launch::AutoLaunchBuilder::new();
    builder
        .set_app_name(&app.package_info().name)
        .set_app_path(&autostart_program(&exe.display().to_string()))
        .set_args(&[MINIMIZED_ARG]);
    // AppleScript のログイン項目は引数を渡せず、メニューバーだけで起動できない
    #[cfg(target_os = "macos")]
    builder.set_use_launch_agent(true);
    builder.build().map_err(|e| e.to_string())
}

/// 自動起動に登録する実行ファイルの表記。auto-launch 0.5 は Windows の Run に
/// `パス 引数` をそのまま書くので、空白を含むパス (per-user インストールでユーザー名に
/// 空白がある等) が途中で切れる。引用符で囲む。
#[cfg(windows)]
fn autostart_program(exe: &str) -> String {
    quote_windows_program(exe)
}

#[cfg(not(windows))]
fn autostart_program(exe: &str) -> String {
    exe.to_string()
}

/// 新しく登録してよいパスか。auto-launch 0.5 は macOS の plist へパスを XML エスケープ
/// せずに埋め込むので、`&` `<` `>` を含むと壊れた plist ができ、登録は成功扱いのまま
/// 起動しない。エスケープすると今度は auto-launch の存在確認に通らないので、登録を断る。
///
/// 確認と解除には掛けない。登録後にアプリを移すと、残った登録を外せなくなるため。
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

/// ログイン時の自動起動が有効か
fn autostart_enabled(app: &AppHandle) -> bool {
    match autostart_entry(app).and_then(|entry| entry.is_enabled().map_err(|e| e.to_string())) {
        Ok(enabled) => enabled,
        Err(e) => {
            eprintln!("astragal: failed to read the launch-at-login setting: {e}");
            false
        }
    }
}

/// 自動起動を切り替え、チェックを実際の状態に合わせ直す。
///
/// CheckMenuItem はクリックの時点で自分のチェックを反転させるので、切り替えに
/// 失敗すると表示と実態がずれる。反転後の表示ではなく OS 側の状態から決める。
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
    // トレイからの操作なのでウインドウが出ていないことが多い。warn() はターミナルを開いた
    // 時にしか表示されないので、ダイアログで知らせる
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

/// `/usr/local/bin/astragal` を作り、結果をダイアログで知らせる (トレイからの操作なので
/// `warn()` では届かない)。管理者権限の確認が出るので、メニューのスレッドを塞がない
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

/// 論理ポイントのアンカーが、このモニタの矩形に入るか。
///
/// Monitor の position / size は「CGDisplayBounds の論理値 × そのモニタ自身の
/// scale」なので、比較する前に自分の scale で割って論理ポイントへ戻す。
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

/// アンカーを含むモニタ。見つからなければ primary にフォールバックする。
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

/// マウスカーソルが載っているモニタ。
///
/// 単位系が揃っていないので物理値のままでは比較できない。`cursor_position` は
/// 「グローバル論理座標 × primary の scale」を返すのに対し、`Monitor` の
/// position / size は「CGDisplayBounds の論理値 × そのモニタ自身の scale」で、
/// スケール混在時に食い違う。どちらも自分の scale で割って論理ポイントに戻す。
fn cursor_logical(app: &AppHandle) -> Option<(f64, f64)> {
    let primary_scale = app.primary_monitor().ok().flatten()?.scale_factor();
    let cursor = app.cursor_position().ok()?;
    Some((cursor.x / primary_scale, cursor.y / primary_scale))
}

/// 論理ポイントの座標を含むモニタ。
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

/// アンカーの記録に使えるイベントから、発生時のカーソル位置と矩形を取る。
/// どちらも同じ scale (トレイの載っているディスプレイのもの) で換算されている。
///
/// `Move` と `Leave` は含めない。Rect は `Enter` と同じ値しか持たず情報が増えない
/// 一方、カーソルが動いている最中のイベントほど、処理までに別ディスプレイへ抜けて
/// `tray_anchor` の scale 推定を外す確率が高い。`Leave` に至ってはカーソルが確実に
/// アイコンから外れている。アイコン上に留まる `Enter` とクリックだけを使う。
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

/// イベント発生時からカーソルが動いていないか。
///
/// `captured` はイベントが記録したカーソル位置 (物理値)。`scale` の推定が当たって
/// いて、かつカーソルが動いていなければ、論理へ戻した値は現在位置と一致する。
/// スケールの違うディスプレイへ抜けていた場合はここでずれるので弾ける。
///
/// 既知の限界: 移動先がちょうど `captured / scale` 付近だと、誤った scale でも
/// 一致してしまう (scale 1 の物理 1612 を scale 2 で戻した 806 に、実カーソルが
/// 来ている場合など)。トレイの scale を確定できる入力が `Rect` にも `position` にも
/// 無いため (どちらも同じ未知の scale の物理値)、この重なりは検算では潰せない。
/// 踏むと吹き出しが 1 回別ディスプレイに出るが、次にアイコンへ触れた時点で直る。
fn cursor_is_stable(captured: (f64, f64), scale: f64, current: (f64, f64)) -> bool {
    (captured.0 / scale - current.0).abs() <= CURSOR_DRIFT_TOLERANCE
        && (captured.1 / scale - current.1).abs() <= CURSOR_DRIFT_TOLERANCE
}

/// macOS の tray-icon は status item のウインドウの backingScaleFactor で物理値に
/// 変換済みの Rect を返すため、ここで渡す scale は実質使われない (他プラットフォーム
/// 用のフォールバック)。
fn tray_anchor(
    app: &AppHandle,
    captured: &tauri::PhysicalPosition<f64>,
    rect: &tauri::Rect,
) -> Option<TrayAnchor> {
    // 物理値がどのディスプレイの scale で換算されたかは Rect から分からない。
    // トレイイベントが飛ぶ時カーソルはアイコン上にあるので、カーソルの載っている
    // モニタ = トレイの載っているモニタとして scale を引く。
    //
    // 候補モニタごとに自分の scale で割って判定する方法では直らない。スケールが
    // 混在すると、割った結果が別モニタの論理矩形にも収まってしまうため。
    let cursor = cursor_logical(app)?;
    let monitor = monitor_at(app, cursor.0, cursor.1)?;
    let scale = monitor.scale_factor();

    // イベントが積まれてから処理されるまでにカーソルが動いていると、上のモニタは
    // トレイの載っているディスプレイとは限らない。イベント自身が記録した位置と
    // 突き合わせて、動いていた場合は記録を捨てる (前回のアンカーを保つ)。
    //
    // 換算後のアンカーがそのモニタに載るかを見るだけでは不十分。scale を取り違えて
    // 縮んだ座標が、別モニタの論理矩形に収まってしまうため。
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

/// 設定されたグローバルホットキーを登録する。
///
/// 登録に失敗した時は黙って無効にせず警告として残す。ただし macOS の
/// RegisterEventHotKey はプロセス単位の登録で、他アプリやシステムが同じ
/// 組み合わせを握っていても成功を返す。その場合は警告が出ないままキーだけが
/// 届かないので、「警告が無い = 効いている」ではない。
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
            // 押下と解放の両方が来るので、押下だけを拾わないと 2 回トグルする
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

/// 本体に届いた引数の誤り。macOS はターミナル側 (`relaunch_from_terminal`) で弾いて
/// 表示済み。Windows のリリース版は GUI サブシステムで stderr がどこにも出ないので、
/// ダイアログで知らせる (タブが開かない理由が分からなくなる)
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

/// `--help` を本体で受けた時 (Windows と、起動済みの本体へ送られた時)。macOS は
/// ターミナル側 (`relaunch_from_terminal`) で表示済みなので何もしない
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

/// 赤ボタンでウインドウを閉じずに隠す。閉じると webview ごと破棄されるので、
/// トレイから開き直しても復元できず、ターミナルのセッションも失われる。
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

/// フォーカスを失ったらウインドウを隠す。
///
/// 「一度フォーカスを得た後の blur」だけを対象にする。起動シーケンス中は
/// ウインドウ生成やアプリのアクティベート順で、フォーカスを得ていない
/// ウインドウにも blur が飛んでくる。それで隠すと、表示された直後に消える。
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
    // Windows のリリース版は GUI サブシステムで、ここで print しても見えない。
    // 起動してからダイアログで出す (`report_cli_help`)
    #[cfg(not(windows))]
    if cli::parse(std::env::args()).is_ok_and(|parsed| parsed.help) {
        print!("{}", cli::USAGE);
        return;
    }

    crash_log::install();

    // ウインドウを出す前に設定を確定させる (config_override_command の実行を
    // 含むため、ここで数秒かかることがある)。
    let loaded_config = config::load();
    if let Some(warning) = &loaded_config.warning {
        eprintln!("astragal: {warning}");
    }

    let builder = tauri::Builder::default();
    // 既定のアプリメニューの Hide (Cmd+H) と About を自前の項目に差し替える (`app_menu`)
    #[cfg(target_os = "macos")]
    let builder = builder
        .menu(app_menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            quit::MENU_ID => app.exit(0),
            APP_MENU_HIDE_ID => hide_all_windows(app),
            mouse_integration::APP_MENU_ID => mouse_integration::toggle(app),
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
            _ => {}
        });
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            let launch = match cli::parse(&args) {
                Ok(parsed) => {
                    // 起動済みのところへ自動起動が重なった時は、ウインドウを出さない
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
                // 表示の合図 (refillIfEmpty) より先に届くよう、present の前に送る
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
        .manage(AppState {
            sessions: Mutex::new(Vec::new()),
            next_tab_id: Mutex::new(0),
            config: loaded_config.clone(),
            display: Mutex::new(config::DisplayConfig::from_config(&loaded_config.config)),
            startup_override_command: settings::file_override_command(&loaded_config.path),
            warnings: Mutex::new(Vec::new()),
            tray_anchor: Mutex::new(None),
            blur_hidden_at: Mutex::new(None),
            suppress_blur_record: AtomicBool::new(false),
            last_anchor: Mutex::new(None),
            launch_requests: Mutex::new(Vec::new()),
            next_launch_id: Mutex::new(0),
        })
        .setup(move |app| {
            // 起動時は Dock に出さない。main を出している間だけ Regular にする
            // (`dock_follows`)。--minimized の自動起動ではメニューバーだけに常駐する。
            // Info.plist の LSUIElement はバンドルにしか効かず、dev 実行では素の
            // バイナリが動くので実行時にも設定する。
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

            // small ウインドウを先に作る。生成に伴うフォーカス移動が main の
            // 表示より後に起きないようにするため。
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
            // 吹き出しのツノの周りを抜くために背景を透過させる
            .transparent(true)
            .visible(false)
            .center()
            .build()?;
            hide_on_close(&small_win);
            if small_spec.hide_on_blur {
                let handle = app.handle().clone();
                hide_on_blur(&small_win, move || {
                    record_blur_hide(&handle);
                });
            }

            // main は tauri.conf.json では非表示で作り、設定を反映してから出す。
            if let Some(win) = app.get_webview_window("main") {
                let main_spec = cfg.main_window();
                let _ = win.set_size(LogicalSize::new(main_spec.width, main_spec.height));
                let _ = win.center();
                let _ = move_to_cursor_monitor(&win);
                hide_on_close(&win);
                if main_spec.hide_on_blur {
                    hide_on_blur(&win, || {});
                }
                // 自動起動ではメニューバーだけに常駐する。main はトレイメニューか
                // ホットキーで出す (present_window が front に表示を伝える)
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
            }
            // Dock アイコンのクリック (と、起動済みの .app を Finder から開き直した時)。
            // Dock に出ているのは main の表示中だけだが、他アプリの背後にあれば前に出す
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                let _ = show_window(app.clone());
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

    /// 配布物に入る直接依存の crate 名を Cargo.toml から拾う。`[dependencies]` と
    /// `[target.'cfg(..)'.dependencies]` の `name = ...` の 1 行書式だけを見る
    /// (`[dependencies.foo]` 形式は拾えない)。build / dev 依存は配布物に入らないので除く。
    /// 配布しないターゲット (Linux) 専用の target 依存を足すと、about.toml の targets の
    /// 外なので notices に載らず、このテストが落ちる。その時はここで除外する。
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

    /// package.json の dependencies (vite が bundle する runtime 依存) の名前。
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

    /// Windows の checkout は autocrlf で CRLF になるので、行末を揃えてから読む
    /// (`"\nimporters:\n"` のような改行込みの検索が外れる)。
    fn lf(text: &str) -> String {
        text.replace("\r\n", "\n")
    }

    /// THIRD-PARTY-NOTICES.txt の "Used by:" ブロックに並ぶ (package 名, version)。
    /// 生成物のエントリは区切り線 → `License: ...` → 空行 → "Used by:" の並びなので、
    /// その並びだけをブロックとして読む (ライセンス本文に同じ字面があっても数えない)。
    /// npm 側と Rust 側は "# Rust crates" の見出しで分かれている。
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

    /// Cargo.lock の [[package]] ブロック。(name, version, dependencies の行)。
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

    /// Cargo.lock が astragal の直接依存 `name` に選んだ version。同じ crate が 2 つ以上の
    /// version で入っている時は、ルートの dependencies に `name version` の形で書かれる。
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
        // 同名同 version で source が違う時は `name version (source)` になるので 2 語目だけ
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

    /// pnpm-lock.yaml の importers の `.` (このプロジェクト) が dependencies に選んだ
    /// (name, version)。`name:` → `specifier:` → `version:` の 3 行で並ぶ。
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
                // peer 依存の括弧は notices の version には無い
                let version = version.split('(').next().unwrap_or(version).trim();
                resolved.push((name.clone(), version.to_string()));
            }
        }
        resolved
    }

    /// 直接依存が、Cargo.lock が選んだ version で載っているか。名前だけだと、上げた依存の
    /// 旧 version が推移依存として残っている時に通ってしまう。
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

    /// 載っている crate の version が Cargo.lock と食い違えば、依存を上げたのに
    /// `pnpm notices` を流していない。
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

    /// 直接依存が、pnpm-lock.yaml が選んだ version で載っているか。notices の npm 側は
    /// node_modules の package.json から書くので、lock を更新して install と再生成を
    /// 忘れると古い version のまま残る。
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

    /// Windows の checkout (CRLF) でも同じ結果になること。CI の windows-latest で
    /// pnpm-lock.yaml の importers が見つからず落ちた。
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

    /// Retina の primary (論理 1512x982, scale 2) の右に FHD の外部ディスプレイ
    /// (1920x1080, scale 1) を並べた構成。Monitor が返す物理値で表す。
    const PRIMARY: (f64, f64, f64, f64, f64) = (0.0, 0.0, 3024.0, 1964.0, 2.0);
    const EXTERNAL: (f64, f64, f64, f64, f64) = (1512.0, 0.0, 1920.0, 1080.0, 1.0);

    fn on(anchor: &TrayAnchor, m: (f64, f64, f64, f64, f64)) -> bool {
        anchor_on_monitor(anchor, m.0, m.1, m.2, m.3, m.4)
    }

    #[test]
    fn anchor_on_external_display_does_not_match_primary() {
        // Arrange
        // 外部ディスプレイの左寄り (論理 x=1612) にトレイがある状態。
        // 物理値のまま比較していた頃は primary の矩形 [0,3024) にも入ってしまい、
        // 先に一致した primary を引いて吹き出しが別画面に出ていた。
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
        // primary の論理幅は 1512。右端そのものは外部ディスプレイの領域。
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
        // primary の論理高さは 1964/2 = 982。物理値のまま比較していた頃は、
        // 論理 y=1000 も 1964 未満なので内側と判定されていた。
        let anchor = TrayAnchor {
            center_x: 700.0,
            top: 976.0,
            bottom: 1000.0,
        };

        // Act / Assert
        assert!(!on(&anchor, PRIMARY));
        // 外部は論理高さ 1080 で y は収まるが、x が左に外れている
        assert!(!on(&anchor, EXTERNAL));
    }

    #[test]
    fn cursor_moved_to_a_display_with_another_scale_is_rejected() {
        // Arrange
        // 外部 (scale 1) のトレイでイベントが起き、処理までにカーソルが primary
        // (scale 2) の (700, 500) へ移った状況。イベントの記録位置は物理 1612。
        // 「換算後が矩形に載るか」だけ見ると 1612/2 = 806 が primary の論理域に
        // 収まって通過してしまうため、記録位置との突き合わせで弾く。
        let captured = (1612.0, 24.0);

        // Act
        let stable = cursor_is_stable(captured, 2.0, (700.0, 500.0));

        // Assert
        assert!(!stable);
    }

    #[test]
    fn cursor_still_on_the_tray_icon_is_accepted() {
        // Arrange
        // 外部 (scale 1) のトレイ上にカーソルが留まっている。記録位置は物理 1612 で、
        // 論理でも 1612。scale 1 で戻せば現在位置と一致する。
        let captured = (1612.0, 12.0);

        // Act / Assert
        assert!(cursor_is_stable(captured, 1.0, (1612.0, 12.0)));
        // 同じ記録を primary の scale で戻すと大きくずれる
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
        // macOS のメニューバー (primary の上端) のアイコン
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
        // Windows のタスクバー (下端、高さ 48) の通知領域のアイコン。論理 1920x1080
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
        // 論理 1920x1080 のモニタ。タスクバーの太さは 48 (縦置きは 62)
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
        // 出力が途切れていれば、すぐ知らせる
        assert_eq!(exit_notice_wait(EXIT_OUTPUT_QUIET, Duration::ZERO), None);
        // まだ出力が流れていれば、途切れるまでの残りだけ待つ
        assert_eq!(
            exit_notice_wait(Duration::from_millis(50), Duration::from_secs(1)),
            Some(EXIT_OUTPUT_QUIET - Duration::from_millis(50))
        );
        // 出力が止まらなくても上限で知らせる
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
