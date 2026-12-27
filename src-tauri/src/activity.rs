//! Finds finished commands and bells in the output of a tab (CYBERNEURA-DEV-1665).
//!
//! A command starts at the shell's OSC 133 `C` mark and ends at `D`, which carries the exit code. The
//! marks come from the zsh integration (shell_integration.rs) or from a shell set up to print them;
//! without them only bells are found.
//!
//! This runs on the thread that reads the pty rather than in the front end, because macOS suspends the
//! page of a window that has been hidden for a while, which is exactly when a notification is wanted.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Finished {
        /// `None` when the shell does not tell
        exit_code: Option<i32>,
        elapsed: Duration,
    },
    Bell,
}

/// Bytes of an OSC sequence kept: enough for `133;D;<code>`. The rest (a title, an inline image) is skipped
const OSC_KEPT: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Text,
    Escape,
    /// Inside `ESC ]`. A BEL ends it and is not a bell
    Osc,
    /// Inside DCS, SOS, PM or APC, which only `ESC \` ends. A BEL in it is data
    OtherString,
}

pub struct Scanner {
    state: State,
    osc: Vec<u8>,
    started: Option<Instant>,
}

impl Scanner {
    pub fn new() -> Self {
        Self {
            state: State::Text,
            osc: Vec::with_capacity(OSC_KEPT),
            started: None,
        }
    }

    /// Reads the next chunk of output, which may end in the middle of a sequence. Several bells in one
    /// chunk count as one.
    pub fn feed(&mut self, bytes: &[u8], now: Instant) -> Vec<Activity> {
        let mut found = Vec::new();
        for &byte in bytes {
            match (self.state, byte) {
                // CAN and SUB abort any sequence
                (_, 0x18 | 0x1a) => self.state = State::Text,
                // ESC ends a string whether or not the `\` of its terminator follows, as in xterm
                (state, 0x1b) => {
                    if state == State::Osc {
                        found.extend(self.end_osc(now));
                    }
                    self.state = State::Escape;
                }
                (State::Osc, 0x07) => {
                    found.extend(self.end_osc(now));
                    self.state = State::Text;
                }
                (State::Osc, _) => {
                    if self.osc.len() < OSC_KEPT {
                        self.osc.push(byte);
                    }
                }
                (State::OtherString, _) => {}
                (_, 0x07) => {
                    if !found.contains(&Activity::Bell) {
                        found.push(Activity::Bell);
                    }
                }
                (State::Escape, b']') => {
                    self.osc.clear();
                    self.state = State::Osc;
                }
                (State::Escape, b'P' | b'X' | b'^' | b'_') => self.state = State::OtherString,
                (State::Escape, _) => self.state = State::Text,
                (State::Text, _) => {}
            }
        }
        found
    }

    fn end_osc(&mut self, now: Instant) -> Option<Activity> {
        let mark = std::str::from_utf8(&self.osc).ok()?.strip_prefix("133;")?;
        let mut parts = mark.split(';');
        match parts.next()? {
            "C" => {
                self.started = Some(now);
                None
            }
            // Without a start there was no command: an empty line, or Ctrl+C at the prompt
            "D" => self.started.take().map(|started| Activity::Finished {
                exit_code: parts.next().and_then(|code| code.parse().ok()),
                elapsed: now.saturating_duration_since(started),
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(chunks: &[&[u8]]) -> Vec<Activity> {
        let mut scanner = Scanner::new();
        let start = Instant::now();
        chunks
            .iter()
            .enumerate()
            .flat_map(|(i, chunk)| scanner.feed(chunk, start + Duration::from_secs(i as u64)))
            .collect()
    }

    fn finished(exit_code: Option<i32>, seconds: u64) -> Activity {
        Activity::Finished {
            exit_code,
            elapsed: Duration::from_secs(seconds),
        }
    }

    #[test]
    fn a_command_is_timed_from_its_start_mark_to_its_end_mark() {
        assert_eq!(
            scan(&[b"\x1b]133;C\x07", b"building\r\n", b"\x1b]133;D;2\x07\x1b]133;A\x07"]),
            [finished(Some(2), 2)]
        );
    }

    #[test]
    fn marks_split_between_chunks_and_ended_by_st_are_read() {
        assert_eq!(
            scan(&[b"\x1b", b"]13", b"3;C\x1b", b"\\out\x1b]133;D", b";0\x1b\\"]),
            [finished(Some(0), 2)]
        );
        // Parameters may follow, and the exit code may be missing
        assert_eq!(
            scan(&[b"\x1b]133;C;cmd=x\x07\x1b]133;D\x07", b"\x1b]133;C\x07\x1b]133;D;1;aid=9\x07"]),
            [finished(None, 0), finished(Some(1), 0)]
        );
    }

    #[test]
    fn an_end_without_a_start_is_not_a_command() {
        assert!(scan(&[b"\x1b]133;D;130\x07\x1b]133;A\x07"]).is_empty());
        assert_eq!(
            scan(&[b"\x1b]133;C\x07\x1b]133;D;0\x07\x1b]133;D;0\x07"]),
            [finished(Some(0), 0)]
        );
    }

    #[test]
    fn a_bell_is_told_apart_from_the_end_of_a_sequence() {
        assert_eq!(scan(&[b"a\x07b"]), [Activity::Bell]);
        assert!(scan(&[b"\x1b]0;title\x07"]).is_empty());
        assert!(scan(&[b"\x1b]0;tit", b"le\x07"]).is_empty());
        assert!(scan(&[b"\x1bPq#0\x07\x1b\\"]).is_empty());
        assert_eq!(scan(&[b"\x1bPq\x1b\\\x07"]), [Activity::Bell]);
        assert_eq!(scan(&[b"\x1b]0;never ended\x18\x07"]), [Activity::Bell]);
        assert_eq!(scan(&[b"\x1b[31m\x07"]), [Activity::Bell]);
    }

    #[test]
    fn repeated_bells_in_a_chunk_count_once() {
        assert_eq!(scan(&[&[0x07; 100]]), [Activity::Bell]);
    }

    #[test]
    fn a_long_sequence_is_skipped() {
        let mut image = b"\x1b]1337;File=:".to_vec();
        image.extend(vec![b'A'; 100_000]);
        image.push(0x07);
        assert!(scan(&[&image]).is_empty());
    }
}
