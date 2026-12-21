// Adapted from Beckwell (Cyberneura), commit d9c5c3456cd1bf3fdedb7f050a28e6cc33560983.
// Backend of the chat tab. Starts the agent (Claude Code's stream-json, Codex's app-server) as a child process,
// and relays JSON lines on stdin / stdout to and from the frontend. It does not interpret the JSON contents
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::Command;
use std::process::{Child, ChildStdin, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::WebviewWindow;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    /// Which tool in Available AI Tools.
    fn tool(self) -> crate::config::TabSummaryProvider {
        match self {
            Agent::Claude => crate::config::TabSummaryProvider::ClaudeCode,
            Agent::Codex => crate::config::TabSummaryProvider::Codex,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
        }
    }
}
use tauri::{AppHandle, Emitter, Manager};

// Grace period between asking the process to exit and switching to a forced kill
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);

struct AgentProcess {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
}

#[derive(Default)]
struct Processes {
    map: HashMap<u32, AgentProcess>,
    // Highest ID accepted so far. The frontend numbers from the next one so that IDs are not reused even after
    // the page is reloaded (reusing one would mix leftover events from the previous process into the new session)
    highest_id: u32,
    // Advanced on every full stop (stop_all). The frontend attaches the generation it got from agent_reset to
    // agent_start, to reject pending agent_start calls sent by the page from before the reload
    generation: u64,
    // Threads waiting for exit. Joined when the app quits, so that the fallback to SIGKILL completes
    reaping: Vec<JoinHandle<()>>,
}

#[derive(Default)]
pub struct AgentState {
    processes: Mutex<Processes>,
}

#[derive(Clone, Serialize)]
struct AgentLine {
    id: u32,
    line: String,
}

#[derive(Clone, Serialize)]
struct AgentExit {
    id: u32,
    code: Option<i32>,
}

#[derive(Clone, Serialize)]
pub struct AgentStarted {
    // Directory it was started in. None for a remote with no directory given (it is the directory the remote
    // starts in on connecting, which cannot be known locally)
    cwd: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReset {
    highest_id: u32,
    generation: u64,
}

fn send_sigterm(child: &Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }
    #[cfg(not(unix))]
    let _ = child;
}

fn wait_exit(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => return None,
        }
    }
}

// Reaps a child process after SIGTERM has been sent. If it does not exit within the grace period, sends SIGKILL.
// With SIGKILL, claude cannot stop the commands of running tools, and those commands are left as orphans.
// With SIGTERM, claude stops them itself before exiting, so it gets that chance first.
// App quit waits for this function, so every wait has an upper limit
fn reap(mut child: Child) {
    if wait_exit(&mut child, EXIT_TIMEOUT).is_some() {
        return;
    }
    let _ = child.kill();
    if wait_exit(&mut child, EXIT_TIMEOUT).is_some() {
        return;
    }
    // Nothing more can be done for a process that does not exit even after SIGKILL. Do not make the caller
    // wait; just keep reaping
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

// Terminates a process removed from the list. SIGTERM is sent right here, and the wait for exit runs on a
// separate thread so that the caller does not wait
fn terminate(processes: &mut Processes, process: AgentProcess) {
    send_sigterm(&process.child);
    processes.reaping.retain(|handle| !handle.is_finished());
    processes
        .reaping
        .push(std::thread::spawn(move || reap(process.child)));
}

// Terminates all remaining processes and advances the generation
fn stop_all(processes: &mut Processes) {
    processes.generation += 1;
    let drained: Vec<AgentProcess> = processes.map.drain().map(|(_, p)| p).collect();
    for process in drained {
        terminate(processes, process);
    }
}

// Called when the app quits. If the app quits while exit-waiting threads remain, the fallback to SIGKILL
// does not take effect, so wait for them to finish
pub fn stop_all_and_wait(app_handle: &AppHandle) {
    let state = app_handle.state::<AgentState>();
    let handles = {
        let mut processes = state.processes.lock().unwrap();
        stop_all(&mut processes);
        std::mem::take(&mut processes.reaping)
    };
    for handle in handles {
        let _ = handle.join();
    }
}

// Called when the frontend initializes. On page reload, terminates any processes the previous page started.
// The frontend numbers from the next of highest_id, and attaches the generation to later agent_start calls
#[tauri::command]
pub async fn agent_reset(
    app_handle: AppHandle,
    window: WebviewWindow,
) -> Result<AgentReset, String> {
    require_main(&window)?;
    let state = app_handle.state::<AgentState>();
    let mut processes = state.processes.lock().unwrap();
    stop_all(&mut processes);
    Ok(AgentReset {
        highest_id: processes.highest_id,
        generation: processes.generation,
    })
}

// Reads stdout / stderr line by line. Each line is decoded with replacement, so that a single line of
// invalid UTF-8 does not stop the relay
fn for_each_line(reader: impl std::io::Read, mut on_line: impl FnMut(String)) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim_end_matches(['\n', '\r']);
        if !line.trim().is_empty() {
            on_line(line.to_string());
        }
    }
}

#[tauri::command]
pub async fn agent_start(
    id: u32,
    generation: u64,
    agent: Agent,
    cwd: String,
    app_handle: AppHandle,
    window: WebviewWindow,
) -> Result<AgentStarted, String> {
    require_main(&window)?;
    if !app_handle
        .state::<super::AppState>()
        .config
        .config
        .agent_chat
        .enabled
    {
        return Err("Agent chat is disabled in the configuration".into());
    }
    if !std::path::Path::new(&cwd).is_absolute() || !std::path::Path::new(&cwd).is_dir() {
        return Err("Choose an existing absolute working directory".into());
    }
    let argv = {
        let config = &app_handle.state::<super::AppState>().config.config;
        let tool = agent.tool();
        if !config.tool_enabled(tool) {
            return Err(format!(
                "{} is turned off in Settings > Available AI Tools",
                agent.label()
            ));
        }
        agent_argv(agent, config.tool_command(tool).as_deref())
    };
    let state = app_handle.state::<AgentState>();
    // Hold the lock from the generation check through registration. If stop_all (page initialization /
    // app quit) runs between starting and registering, it cannot stop that process, which is not in the list
    let (stdout, stderr) = {
        let mut processes = state.processes.lock().unwrap();
        if generation != processes.generation {
            return Err("The chat tabs were reset".into());
        }
        if processes.map.contains_key(&id) {
            return Err(format!("Agent process {} already exists", id));
        }
        processes.highest_id = processes.highest_id.max(id);

        // For remote destinations the child process is ssh / kubectl. Stopping it makes the remote agent receive
        // EOF on stdin, stop running tools and exit by itself (for persistent sessions only the relay ends)
        let mut child = pipe_command(&app_handle, &cwd, &argv)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to start the agent: {}", e))?;

        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            send_sigterm(&child);
            reap(child);
            return Err("Failed to open the pipes of the agent".into());
        };
        processes.map.insert(
            id,
            AgentProcess {
                child,
                stdin: Arc::new(Mutex::new(stdin)),
            },
        );
        (stdout, stderr)
    };

    let app_for_stderr = app_handle.clone();
    std::thread::spawn(move || {
        for_each_line(stderr, |line| {
            let _ = app_for_stderr.emit_to("main", "agent_stderr", AgentLine { id, line });
        });
    });

    let app_for_stdout = app_handle.clone();
    std::thread::spawn(move || {
        for_each_line(stdout, |line| {
            let _ = app_for_stdout.emit_to("main", "agent_event", AgentLine { id, line });
        });

        // The process may still be alive even after stdout closed (or on a read error). Until its exit is confirmed,
        // keep it in the list so agent_stop / stop_all can stop it, and terminate it from here after the grace period
        let state = app_for_stdout.state::<AgentState>();
        let deadline = Instant::now() + EXIT_TIMEOUT;
        let code = loop {
            let mut processes = state.processes.lock().unwrap();
            // If it is not in the list, agent_stop / stop_all already removed it and handles the shutdown there
            // (agent_exit is not sent either)
            let Some(process) = processes.map.get_mut(&id) else {
                return;
            };
            match process.child.try_wait() {
                Ok(Some(status)) => {
                    processes.map.remove(&id);
                    break status.code();
                }
                Ok(None) if Instant::now() < deadline => {}
                _ => {
                    if let Some(process) = processes.map.remove(&id) {
                        terminate(&mut processes, process);
                    }
                    break None;
                }
            }
            drop(processes);
            std::thread::sleep(Duration::from_millis(50));
        };
        let _ = app_for_stdout.emit_to("main", "agent_exit", AgentExit { id, code });
    });

    Ok(AgentStarted { cwd: Some(cwd) })
}

/// `command` is the CLI command from Available AI Tools (a path or a name). None means claude / codex.
fn agent_argv(agent: Agent, command: Option<&str>) -> Vec<String> {
    let mut argv: Vec<String> = match agent {
        Agent::Claude => [
            "claude",
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        Agent::Codex => ["codex", "app-server"]
            .into_iter()
            .map(String::from)
            .collect(),
    };
    if let Some(command) = command {
        argv[0] = crate::config::expand_tilde(command)
            .to_string_lossy()
            .into_owned();
    }
    argv
}

// Preserve the JSON pipes while the login shell loads the user's CLI/node PATH.
fn pipe_command(app: &AppHandle, cwd: &str, argv: &[String]) -> Command {
    #[cfg(unix)]
    let shell = app
        .state::<super::AppState>()
        .config
        .config
        .shell
        .resolve_command();
    #[cfg(unix)]
    if matches!(
        shell.file_name().and_then(|s| s.to_str()),
        Some("zsh" | "bash" | "ksh" | "sh")
    ) {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", concat!(
            "exec 3>&1 4>&2 5<&0 1>/dev/null 2>/dev/null </dev/null; ",
            "s=$1; shift; ",
            "if \"$s\" -lic ': >&3' </dev/null; then f=-lic; else f=-lc; fi; ",
            "exec \"$s\" \"$f\" 'cd -- \"$1\" 2>&4 || exit 1; shift; exec \"$@\" 0<&5 1>&3 2>&4 3>&- 4>&- 5<&-' astragal \"$@\""
        ), "astragal"]).arg(shell).arg(cwd).args(argv).current_dir(cwd);
        return command;
    }
    #[cfg(not(unix))]
    let _ = app;
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]).current_dir(cwd);
    command
}

fn require_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Agent chat is only available in the main window".into());
    }
    Ok(())
}

// Writes one JSON line to stdin (the frontend builds the JSON)
#[tauri::command]
pub async fn agent_write(
    id: u32,
    line: String,
    app_handle: AppHandle,
    window: WebviewWindow,
) -> Result<(), String> {
    require_main(&window)?;
    let stdin = {
        let state = app_handle.state::<AgentState>();
        let processes = state.processes.lock().unwrap();
        processes
            .map
            .get(&id)
            .map(|p| Arc::clone(&p.stdin))
            .ok_or(format!("Agent process {} not found", id))?
    };

    let mut stdin = stdin.lock().unwrap();
    stdin
        .write_all(format!("{}\n", line).as_bytes())
        .and_then(|_| stdin.flush())
        .map_err(|e| format!("Failed to write to the agent: {}", e))
}

// No agent_exit is sent for a process stopped here, so the side that stopped it (the frontend) updates its own state
#[tauri::command]
pub async fn agent_stop(
    id: u32,
    app_handle: AppHandle,
    window: WebviewWindow,
) -> Result<(), String> {
    require_main(&window)?;
    let state = app_handle.state::<AgentState>();
    let mut processes = state.processes.lock().unwrap();
    if let Some(process) = processes.map.remove(&id) {
        terminate(&mut processes, process);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn agents_use_json_protocols_without_bypassing_permissions() {
        let claude = agent_argv(Agent::Claude, None);
        assert!(claude.contains(&"stream-json".into()));
        assert!(!claude.iter().any(|a| a.contains("dangerously")));
        assert_eq!(agent_argv(Agent::Codex, None), ["codex", "app-server"]);
        assert_eq!(
            agent_argv(Agent::Codex, Some("/opt/codex")),
            ["/opt/codex", "app-server"]
        );
    }
}
