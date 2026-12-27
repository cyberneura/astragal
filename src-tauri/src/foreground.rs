//! What runs in the foreground of a tab's pty, to ask before closing a tab that is not idle
//! (CYBERNEURA-DEV-1663).
//!
//! An interactive shell gives every command a process group of its own and makes it the terminal's
//! foreground group, so the tab is at the prompt exactly while the foreground group is the shell's.
//! What stays in the shell's own group cannot be told from the prompt and does not count: a builtin
//! (`read`), and a program the shell replaced itself with (`exec vim`). Neither does a background job.
//!
//! Windows is not supported: ConPTY does not tell the foreground process.

#![cfg_attr(not(unix), allow(dead_code))]

use serde::Serialize;

/// Longest command name shown in the question
const NAME_MAX_CHARS: usize = 40;

/// The command found running in a tab
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunningCommand {
    /// `None` when the process could not be read: another user's (sudo), or a pipeline whose first
    /// command has already exited
    pub name: Option<String>,
}

/// `leader` is the foreground process group of the pty, `shell` the PID the tab was started with.
///
/// `one_command` marks a tab started with `-e`. Its shell runs a single command and exits, and it
/// usually replaces itself with that command, so it is never at a prompt.
pub fn running_command(
    leader: Option<i32>,
    shell: Option<u32>,
    one_command: bool,
    argv: impl FnOnce(i32) -> Option<Vec<String>>,
) -> Option<RunningCommand> {
    let leader = leader.filter(|pid| *pid > 0)?;
    // Without the shell's PID the prompt cannot be told apart from a command, so do not ask
    if !one_command && u32::try_from(leader).ok() == Some(shell?) {
        return None;
    }
    Some(RunningCommand {
        name: argv(leader).and_then(|argv| program_name(&argv)),
    })
}

/// The file name of argv[0], without the `-` that marks a login shell. A program can put anything
/// in its argv, so control characters are dropped and the length is limited
fn program_name(argv: &[String]) -> Option<String> {
    let program = argv.first()?;
    // A program that rewrites its title puts a whole sentence there ("nginx: master process …"),
    // while a path may contain spaces of its own
    let first = if program.starts_with('/') {
        program
    } else {
        program.split_whitespace().next()?
    };
    let name: String = first
        .rsplit('/')
        .next()
        .unwrap_or(first)
        .trim_start_matches('-')
        .trim_end_matches(':')
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MAX_CHARS)
        .collect();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(line: &str) -> Option<Vec<String>> {
        Some(line.split(' ').map(str::to_string).collect())
    }

    fn named(name: &str) -> Option<RunningCommand> {
        Some(RunningCommand {
            name: Some(name.to_string()),
        })
    }

    #[test]
    fn a_shell_at_its_prompt_is_not_a_running_command() {
        assert_eq!(running_command(Some(100), Some(100), false, |_| argv("-zsh")), None);
    }

    #[test]
    fn another_foreground_group_is_a_running_command() {
        let found = running_command(Some(200), Some(100), false, |pid| {
            assert_eq!(pid, 200);
            argv("/usr/bin/vim notes.txt")
        });
        assert_eq!(found, named("vim"));
    }

    #[test]
    fn a_tab_started_with_a_command_is_running_even_as_the_shells_own_pid() {
        assert_eq!(
            running_command(Some(100), Some(100), true, |_| argv("sleep 100")),
            named("sleep")
        );
    }

    #[test]
    fn an_unreadable_process_still_counts() {
        assert_eq!(
            running_command(Some(200), Some(100), false, |_| None),
            Some(RunningCommand { name: None })
        );
    }

    #[test]
    fn nothing_is_reported_without_a_foreground_group_or_the_shells_pid() {
        assert_eq!(running_command(None, Some(100), false, |_| argv("vim")), None);
        assert_eq!(running_command(Some(0), Some(100), true, |_| argv("vim")), None);
        assert_eq!(running_command(Some(200), None, false, |_| argv("vim")), None);
    }

    #[test]
    fn names_are_shortened_to_something_that_can_be_shown() {
        let name = |program: &str| program_name(&[program.to_string()]);
        assert_eq!(name("-bash").as_deref(), Some("bash"));
        assert_eq!(name("nginx: master process").as_deref(), Some("nginx"));
        assert_eq!(name("/Applications/My Tool.app/helper").as_deref(), Some("helper"));
        assert_eq!(name("/bin/a\u{1b}b").as_deref(), Some("ab"));
        assert_eq!(name(&"x".repeat(100)).map(|n| n.len()), Some(NAME_MAX_CHARS));
        assert_eq!(name(""), None);
        assert_eq!(program_name(&[]), None);
    }

    /// The real thing: a shell in a pty, first at its prompt and then running a command
    #[cfg(unix)]
    #[test]
    fn a_command_started_in_a_real_pty_is_found() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::{Read, Write};
        use std::time::{Duration, Instant};

        let mut command = CommandBuilder::new("/bin/bash");
        command.args(["--norc", "--noprofile", "-i"]);
        command.env("TERM", "dumb");
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0; 1024];
            while reader.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        let mut writer = pair.master.take_writer().unwrap();
        let mut child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let shell = child.process_id();
        let probe = || {
            running_command(pair.master.process_group_leader(), shell, false, |pid| {
                crate::remote_drop::process_args(pid).map(|(argv, _)| argv)
            })
        };
        let wait_for = |wanted: Option<RunningCommand>| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while probe() != wanted && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(probe(), wanted);
        };

        wait_for(None);
        writer.write_all(b"sleep 30\n").unwrap();
        wait_for(named("sleep"));
        writer.write_all(b"\x03").unwrap();
        wait_for(None);

        child.kill().unwrap();
        let _ = child.wait();
    }
}
