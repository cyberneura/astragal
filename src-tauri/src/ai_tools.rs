//! Settings の Available AI Tools: CLI のツールが見つかるかを調べる。
//!
//! 探し方は実際に起動する時と揃える。タブ要約・コマンド提案・Ask AI (`tab_summary::run_cli`) は
//! zsh / bash / ksh なら非対話のログインシェル (`-l -c`、`.zshrc` は読まない)、それ以外は補った
//! PATH で探す。Agent chat (`agent_process::pipe_command`) は対話のログインシェル (`-lic`) で
//! 起動するので、`.zshrc` で PATH に足したコマンドも見つかる。そこで先に前者で探し、
//! 見つからなければ後者で探して「Agent chat だけが起動できる」を区別する。
//! 見つかっても、ログイン済みで動くとは限らない (それは実際に使った時のエラーで分かる)。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config;
use crate::tab_summary::login_shell_wrapper;

/// ログインシェル 1 回を待つ上限。重い .zprofile でも Settings が固まり続けないように。
#[cfg_attr(not(unix), allow(dead_code))]
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
/// `command -v` が何も見つけなかった時に fd 3 へ書く行。これが来ずに EOF になったら、
/// 探す前にシェルが終わった (起動失敗、dotfiles の exit 等) ので「無い」とは言わない
#[cfg_attr(not(unix), allow(dead_code))]
const NOT_FOUND_MARK: &str = "astragal: not found";

/// Settings に入力されている CLI command (空なら既定の名前で探す)。
#[derive(Debug, Deserialize)]
pub struct DetectRequest {
    pub claude_code: String,
    pub codex: String,
    pub fm: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    /// どの機能からも起動できる
    Found,
    /// 対話のログインシェルでだけ見つかった。Agent chat だけが起動できる
    Interactive,
    Missing,
    /// 調べ切れなかった (シェルが終わらない等)。グレーアウトの根拠にしない
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolStatus {
    pub state: ToolState,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct DetectResult {
    pub claude_code: ToolStatus,
    pub codex: ToolStatus,
    pub fm: ToolStatus,
}

/// 3 つを並べて調べる (それぞれログインシェルを起動するので、順にやると待ち時間が積み上がる)。
pub fn detect(request: &DetectRequest, shell: &Path) -> DetectResult {
    std::thread::scope(|scope| {
        let claude = scope.spawn(|| find(&request.claude_code, "claude", shell));
        let codex = scope.spawn(|| find(&request.codex, "codex", shell));
        let fm = scope.spawn(|| {
            if cfg!(target_os = "macos") {
                find(&request.fm, "fm", shell)
            } else {
                status(ToolState::Missing, "Apple Foundation Models needs macOS.".to_string())
            }
        });
        let failed = || status(ToolState::Unknown, "Could not look for the command.".to_string());
        DetectResult {
            claude_code: claude.join().unwrap_or_else(|_| failed()),
            codex: codex.join().unwrap_or_else(|_| failed()),
            fm: fm.join().unwrap_or_else(|_| failed()),
        }
    })
}

fn status(state: ToolState, message: String) -> ToolStatus {
    ToolStatus { state, message }
}

fn find(command: &str, default: &str, shell: &Path) -> ToolStatus {
    let name = Some(command.trim())
        .filter(|command| !command.is_empty())
        .unwrap_or(default);
    if name.contains('/') || name.contains('\\') || name.starts_with('~') {
        return find_path(name);
    }
    let first = match login_shell_wrapper(shell) {
        Some(shell) => lookup_in_shell(&shell, "-lc", name),
        None => match lookup_in_path(name, &config::supplemented_path()) {
            Some(path) => Lookup::Found(path),
            None => Lookup::NotFound,
        },
    };
    match first {
        Lookup::Found(path) => return status(ToolState::Found, format!("Found: {}", path.display())),
        Lookup::NotFound => {}
        other => return inconclusive(name, other),
    }
    // Agent chat が起動するのは claude / codex だけ
    if default == "fm" || !starts_interactive_shell(shell) {
        return not_installed(name);
    }
    match lookup_in_shell(shell, "-lic", name) {
        Lookup::Found(path) => status(
            ToolState::Interactive,
            format!(
                "Found only by an interactive shell (.zshrc / .bashrc): {}. Agent chat can start it; \
                 for Ask AI, summaries and suggestions, set CLI command to this path.",
                path.display()
            ),
        ),
        Lookup::NotFound => not_installed(name),
        other => inconclusive(name, other),
    }
}

/// パスで書かれたコマンド。相対パスは起動する場所 (要約は一時ディレクトリ、Agent chat は
/// 会話のディレクトリ) で解決されて、ここで調べたものと別のファイルになるので受け付けない
fn find_path(command: &str) -> ToolStatus {
    let mut path = config::expand_tilde(command);
    if !path.is_absolute() {
        return status(
            ToolState::Missing,
            format!("Use a full path: {command} would be looked up in a different directory each time."),
        );
    }
    // Windows の起動 (CreateProcess) は拡張子の無いパスに .exe を補う
    if cfg!(windows) && path.extension().is_none() {
        path.set_extension("exe");
    }
    if executable(&path) {
        status(ToolState::Found, format!("Found: {}", path.display()))
    } else {
        status(
            ToolState::Missing,
            format!("Not found: {} is not an executable file.", path.display()),
        )
    }
}

fn not_installed(name: &str) -> ToolStatus {
    status(
        ToolState::Missing,
        format!("Not installed: {name} was not found on PATH."),
    )
}

fn inconclusive(name: &str, lookup: Lookup) -> ToolStatus {
    let message = match lookup {
        Lookup::NotPath => format!(
            "{name} is an alias or a function in your shell, so it could not be checked. Set CLI command to the full path."
        ),
        _ => format!("Could not finish looking for {name}: the login shell did not answer."),
    };
    status(ToolState::Unknown, message)
}

/// Agent chat が対話のログインシェル越しに起動するシェルか (`agent_process::pipe_command`)。
fn starts_interactive_shell(shell: &Path) -> bool {
    cfg!(unix)
        && matches!(
            shell.file_name().and_then(|name| name.to_str()),
            Some("zsh" | "bash" | "ksh" | "sh")
        )
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        // tab_summary の起動 (Command::new) が実行できるのは .exe だけ (.cmd のシムは不可)
        path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Lookup {
    Found(PathBuf),
    NotFound,
    /// `command -v` がパスでないもの (alias・関数) を返した。`exec "$@"` での起動は alias を
    /// 展開しないので、PATH に実物があっても分からない
    NotPath,
    /// シェルが探す前に終わった、または時間内に答えなかった
    Failed,
}

/// `shell <flag>` で `command -v` を実行する。名前はシェルに解釈させず `"$1"` で渡す。
///
/// 結果だけを fd 3 に書かせ、シェルの標準出力・エラーは捨てる (.zprofile / .zshrc が何かを
/// 出しても混ざらない)。fd 3 はシェルが起動した常駐プロセスにも引き継がれて EOF が
/// 来ないことがあるので、読み取りは別スレッドにして期限で打ち切り、最後にプロセスグループ
/// ごと終わらせる (常駐プロセスが fd 3 を閉じ、読み取りスレッドも終わる)。
#[cfg(unix)]
fn lookup_in_shell(shell: &Path, flag: &str, name: &str) -> Lookup {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::mpsc::{self, RecvTimeoutError};

    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            "exec 3>&1 1>/dev/null 2>/dev/null </dev/null; \
             exec \"$1\" \"$2\" 'command -v -- \"$1\" >&3 || echo \"$2\" >&3' astragal \"$3\" \"$4\"",
            "astragal",
        ])
        .arg(shell)
        .arg(flag)
        .arg(name)
        .arg(NOT_FOUND_MARK)
        .env("PATH", config::supplemented_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let Ok(mut child) = command.spawn() else {
        return Lookup::Failed;
    };
    let Some(stdout) = child.stdout.take() else {
        return Lookup::Failed;
    };
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    // 最初の 1 行で決まる (書くのは `command -v` か、見つからなかった時の印だけ)
    let result = match receiver.recv_timeout(LOOKUP_TIMEOUT) {
        Ok(line) if line == NOT_FOUND_MARK => Lookup::NotFound,
        Ok(line) => {
            let path = PathBuf::from(line.trim());
            if !path.is_absolute() {
                Lookup::NotPath
            } else if executable(&path) {
                Lookup::Found(path)
            } else {
                Lookup::NotFound
            }
        }
        Err(RecvTimeoutError::Disconnected | RecvTimeoutError::Timeout) => Lookup::Failed,
    };
    // SAFETY: kill(2) は引数の検査だけで、メモリには触らない。負の pid はプロセスグループ
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
    // 子が別のグループへ移っていると上は届かないので、子にも直接送ってから回収する
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Windows にログインシェルは無い (`login_shell_wrapper` / `starts_interactive_shell` が使わない)
#[cfg(not(unix))]
fn lookup_in_shell(_shell: &Path, _flag: &str, _name: &str) -> Lookup {
    Lookup::Failed
}

fn lookup_in_path(name: &str, path_var: &str) -> Option<PathBuf> {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let names: Vec<String> = if cfg!(windows) && !name.to_ascii_lowercase().ends_with(".exe") {
        vec![format!("{name}.exe")]
    } else {
        vec![name.to_string()]
    };
    path_var
        .split(separator)
        .filter(|dir| !dir.is_empty())
        .flat_map(|dir| names.iter().map(move |name| Path::new(dir).join(name)))
        .find(|candidate| executable(candidate))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("astragal-ai-tools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `-lc` と `-lic` で違う PATH を見せる偽のシェル。`-i` が付いた時だけ `interactive/` を PATH に足し、
    /// 起動時に標準出力へ余計な行を出す (.zprofile の出力の代わり)
    fn fake_shell(dir: &Path) -> PathBuf {
        let bin = |sub: &str, tool: &str| {
            let dir = dir.join(sub);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(tool);
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            make_executable(&path);
        };
        bin("login", "login-tool");
        bin("interactive", "chat-tool");
        let shell = dir.join("zsh");
        std::fs::write(
            &shell,
            format!(
                "#!/bin/sh\necho 'welcome from .zprofile'\nPATH={0}/login:$PATH\n\
                 case \"$1\" in *i*) PATH={0}/interactive:$PATH;; esac\n\
                 flag=$1; shift; script=$1; shift; shift\nexport PATH\nexec /bin/sh -c \"$script\" astragal \"$@\"\n",
                dir.display()
            ),
        )
        .unwrap();
        make_executable(&shell);
        shell
    }

    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn an_executable_path_is_found() {
        // Act
        let status = find("/bin/sh", "claude", Path::new("/bin/zsh"));

        // Assert
        assert_eq!(status.state, ToolState::Found, "{status:?}");
        assert_eq!(status.message, "Found: /bin/sh");
    }

    #[test]
    fn a_missing_or_relative_path_is_reported() {
        // Act
        let missing = find("/nonexistent/claude", "claude", Path::new("/bin/zsh"));
        let relative = find("bin/claude", "claude", Path::new("/bin/zsh"));
        let directory = find("/bin", "claude", Path::new("/bin/zsh"));

        // Assert
        assert_eq!(missing.state, ToolState::Missing);
        assert!(missing.message.contains("/nonexistent/claude"), "{missing:?}");
        assert_eq!(relative.state, ToolState::Missing);
        assert!(relative.message.contains("full path"), "{relative:?}");
        assert_eq!(directory.state, ToolState::Missing);
    }

    #[test]
    fn names_are_looked_up_in_path() {
        // Act / Assert
        assert_eq!(
            lookup_in_path("sh", "/nonexistent:/bin"),
            Some(PathBuf::from("/bin/sh"))
        );
        assert_eq!(lookup_in_path("astragal-no-such-tool", "/bin:/usr/bin"), None);
    }

    #[test]
    fn a_login_shell_finds_tools_despite_its_own_output() {
        // Arrange
        let dir = temp_dir("login");
        let shell = fake_shell(&dir);

        // Act
        let status = find("", "login-tool", &shell);

        // Assert
        assert_eq!(status.state, ToolState::Found, "{status:?}");
        assert!(status.message.ends_with("login/login-tool"), "{status:?}");
    }

    #[test]
    fn a_tool_only_an_interactive_shell_finds_is_for_agent_chat_only() {
        // Arrange
        let dir = temp_dir("interactive");
        let shell = fake_shell(&dir);

        // Act
        let chat = find("", "chat-tool", &shell);
        let none = find("", "astragal-no-such-tool", &shell);

        // Assert
        assert_eq!(chat.state, ToolState::Interactive, "{chat:?}");
        assert!(chat.message.contains("interactive/chat-tool"), "{chat:?}");
        assert_eq!(none.state, ToolState::Missing, "{none:?}");
    }

    #[test]
    fn names_are_not_interpreted_by_the_shell() {
        // Arrange
        let dir = temp_dir("inject");
        let shell = fake_shell(&dir);

        // Act
        let result = lookup_in_shell(&shell, "-lc", "sh; echo /bin/sh >&3");

        // Assert
        assert_eq!(result, Lookup::NotFound);
    }

    #[test]
    fn a_shell_that_exits_before_looking_is_not_a_missing_tool() {
        // Arrange
        let dir = temp_dir("exit");
        let shell = dir.join("zsh");
        std::fs::write(&shell, "#!/bin/sh\nexit 1\n").unwrap();
        make_executable(&shell);

        // Act
        let status = find("", "claude", &shell);

        // Assert
        assert_eq!(status.state, ToolState::Unknown, "{status:?}");
    }

    #[test]
    fn an_alias_is_not_reported_as_missing() {
        // Arrange: `command -v` prints the alias definition, not a path
        let dir = temp_dir("alias");
        let shell = dir.join("zsh");
        std::fs::write(&shell, "#!/bin/sh\necho 'alias claude=claude --verbose' >&3\n").unwrap();
        make_executable(&shell);

        // Act
        let status = find("", "claude", &shell);

        // Assert
        assert_eq!(status.state, ToolState::Unknown, "{status:?}");
        assert!(status.message.contains("alias"), "{status:?}");
    }

    #[test]
    fn fm_is_not_offered_to_agent_chat() {
        // Arrange
        let dir = temp_dir("fm");
        let shell = fake_shell(&dir);

        // Act: the fm tool with a command only an interactive shell finds
        let status = find("chat-tool", "fm", &shell);

        // Assert
        assert_eq!(status.state, ToolState::Missing, "{status:?}");
    }

    #[test]
    fn a_shell_that_keeps_the_pipe_open_times_out() {
        // Arrange: the descendant keeps fd 3 open after the shell exits
        let dir = temp_dir("hang");
        let pid_file = dir.join("daemon.pid");
        let shell = dir.join("zsh");
        std::fs::write(
            &shell,
            format!("#!/bin/sh\nsleep 30 &\necho $! > {}\nexit 0\n", pid_file.display()),
        )
        .unwrap();
        make_executable(&shell);
        let started = Instant::now();

        // Act
        let result = lookup_in_shell(&shell, "-lc", "claude");

        // Assert
        assert_eq!(result, Lookup::Failed);
        assert!(started.elapsed() < LOOKUP_TIMEOUT + Duration::from_secs(5));
        // The daemon was killed with its process group (so the reader thread ends too)
        let pid: libc::pid_t = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        // SAFETY: signal 0 only asks whether the process exists
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "the daemon is still running");
    }
}
