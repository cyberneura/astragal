//! Dropping a file onto a tab sends it with scp to the host the tab is connected to over ssh
//! (CYBERNEURA-DEV-1177).
//!
//! Only applies when the leader of the foreground process group of the tab's pty is `ssh`. Its argv is
//! read with the same rules as ssh, the options that affect the connection are rewritten as scp
//! options, and the file is sent to the same destination. It never retypes ssh inside the shell or
//! guesses the ssh configuration (scp reads `~/.ssh/config` as is).
//!
//! - scp is started with `BatchMode=yes`. An scp started from the GUI has no terminal, so it has no way
//!   to answer if it is asked for a password or passphrase. Only destinations reachable with a key
//!   (agent) or over an ssh ControlMaster connection can be sent to
//! - The agent socket is inherited from the ssh process's environment (`SSH_AUTH_SOCK`), because a
//!   shell rc may point it at an agent such as 1Password, which differs from the app's environment
//! - The user picks the destination directory in the confirmation dialog (home directory by default).
//!   The remote shell's current directory cannot be known from the local side
//! - Windows is not supported, because the foreground process cannot be obtained (ConPTY)

use serde::Serialize;

/// The optstring of ssh's getopt (ssh.c in OpenSSH 9.x). Characters followed by `:` take a value
const SSH_OPTSTRING: &str = "1246ab:c:e:fgi:kl:m:no:p:qstvxAB:CD:E:F:GI:J:KL:MNO:P:Q:R:S:TVw:W:XYy";

/// Options that indicate a non-interactive connection (printing the configuration, control commands,
/// stdio forwarding, etc.)
const NON_INTERACTIVE_FLAGS: &[char] = &['G', 'V', 'Q', 'O', 'W', 'f'];

/// `-o` items that scp sets itself, or that mean nothing to scp (passing them makes it fail)
const DROPPED_CONFIG_KEYS: &[&str] = &[
    "remotecommand",
    "requesttty",
    "localcommand",
    "permitlocalcommand",
    "sessiontype",
    "stdinnull",
    "forkafterauthentication",
];

/// ssh options that take a value where the later value wins (ssh.c overwrites them unconditionally),
/// and the corresponding config items. With `-o` the earlier value wins, so only the last value is
/// copied, placed first
const LAST_WINS_OPTIONS: &[(char, &str)] = &[
    ('b', "BindAddress"),
    ('B', "BindInterface"),
    ('m', "MACs"),
    ('S', "ControlPath"),
    ('I', "PKCS11Provider"),
    ('P', "Tag"),
];

/// A destination that a drop can send to
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshTarget {
    /// Destination shown in the confirmation dialog (`user@host` or `host`, plus `:port` if a port is given)
    pub label: String,
    /// Options passed to scp (before the source and destination)
    pub options: Vec<String>,
    /// The `host:` part of the scp destination (IPv6 as `[::1]`). user and port are passed via `-o` in `options`
    pub host: String,
}

impl SshTarget {
    /// Value for checking that the confirmed connection and the connection used when sending are the
    /// same. The display `label` cannot be used, because it does not include differences in `-o HostName`
    /// or `-F`. It includes the PID, so even just restarting ssh counts as a different connection
    pub fn identity(&self, pid: i32) -> String {
        format!("{pid}\u{0}{}\u{0}{}", self.options.join("\u{0}"), self.host)
    }
}

/// Destination returned to the frontend. The frontend passes `key` back unchanged when sending
#[derive(Debug, Clone, Serialize)]
pub struct DropTarget {
    pub label: String,
    pub key: String,
}

/// One parsed item of argv, read with the same rules as getopt in ssh.c
enum SshArg {
    Flag(char),
    Value(char, String),
    Destination(String),
}

/// Splits a `-o` value (`Key=value` or `Key value`) into a lowercase item name and a value
fn config_entry(value: &str) -> (String, String) {
    let value = value.trim_start();
    let end = value
        .find(|c: char| c == '=' || c.is_whitespace())
        .unwrap_or(value.len());
    let rest = value[end..].trim_start_matches(|c: char| c == '=' || c.is_whitespace());
    (
        value[..end].to_ascii_lowercase(),
        rest.trim_end().to_string(),
    )
}

/// Reads ssh's argv (including argv[0]). `None` if it is not an interactive ssh
pub fn parse_ssh_argv(argv: &[String]) -> Option<SshTarget> {
    let program = argv.first()?;
    let name = program.rsplit('/').next().unwrap_or(program);
    if name != "ssh" {
        return None;
    }

    let mut args: Vec<SshArg> = Vec::new();
    let mut has_destination = false;
    let mut index = 1;
    // As in ssh.c, if options follow the destination, read them again (`ssh host -p 2222` works).
    // After `--`, and from the next non-option after the destination, it is the command
    'again: loop {
        while index < argv.len() {
            let arg = &argv[index];
            if arg == "--" {
                index += 1;
                if !has_destination && index < argv.len() {
                    args.push(SshArg::Destination(argv[index].clone()));
                }
                break 'again;
            }
            if !arg.starts_with('-') || arg == "-" {
                break;
            }
            let chars: Vec<char> = arg.chars().skip(1).collect();
            let mut position = 0;
            while position < chars.len() {
                let option = chars[position];
                let spec = SSH_OPTSTRING.find(option)?;
                let takes_value = SSH_OPTSTRING[spec + option.len_utf8()..].starts_with(':');
                if takes_value {
                    let rest: String = chars[position + 1..].iter().collect();
                    let value = if !rest.is_empty() {
                        rest
                    } else {
                        index += 1;
                        argv.get(index)?.clone()
                    };
                    args.push(SshArg::Value(option, value));
                    break;
                }
                args.push(SshArg::Flag(option));
                position += 1;
            }
            index += 1;
        }
        if !has_destination && index < argv.len() {
            args.push(SshArg::Destination(argv[index].clone()));
            has_destination = true;
            index += 1;
            continue 'again;
        }
        break;
    }

    // ssh fills user / port "only if not yet set" (for -l / -p / -o User / -o Port / the value in the
    // destination, whichever comes first wins). For scp all of them become -o in the same order, so the
    // inner ssh picks with the same rule. The display value is picked with the same rule too
    let mut options: Vec<String> = Vec::new();
    let mut last_wins: Vec<(char, String)> = Vec::new();
    let mut host: Option<String> = None;
    let mut user: Option<String> = None;
    let mut port: Option<String> = None;
    fn push_config(options: &mut Vec<String>, key: &str, value: &str) {
        options.push("-o".into());
        options.push(format!("{key}={value}"));
    }
    for arg in args {
        match arg {
            SshArg::Flag(flag) if NON_INTERACTIVE_FLAGS.contains(&flag) => return None,
            SshArg::Value(option, _) if NON_INTERACTIVE_FLAGS.contains(&option) => return None,
            SshArg::Flag(flag) => {
                if matches!(flag, '4' | '6' | 'C') {
                    options.push(format!("-{flag}"));
                }
            }
            SshArg::Destination(destination) => {
                let (dest_user, dest_host, dest_port) = parse_destination(&destination)?;
                if let Some(value) = dest_user {
                    user.get_or_insert(value.clone());
                    push_config(&mut options, "User", &value);
                }
                if let Some(value) = dest_port {
                    port.get_or_insert(value.clone());
                    push_config(&mut options, "Port", &value);
                }
                host = Some(dest_host);
            }
            SshArg::Value(option, value) => match option {
                // A config file with a relative path is read relative to ssh's working directory. From scp it
                // could read a different file and connect to a different host, so this is not supported
                'F' if !value.starts_with('/') && !value.starts_with('~') => return None,
                'c' | 'F' | 'i' | 'J' => {
                    options.push(format!("-{option}"));
                    options.push(value);
                }
                'o' => {
                    let (key, entry) = config_entry(&value);
                    if DROPPED_CONFIG_KEYS.contains(&key.as_str()) {
                        continue;
                    }
                    if key == "user" {
                        user.get_or_insert(entry);
                    } else if key == "port" {
                        port.get_or_insert(entry);
                    }
                    options.push("-o".into());
                    options.push(value);
                }
                'l' => {
                    user.get_or_insert(value.clone());
                    push_config(&mut options, "User", &value);
                }
                'p' => {
                    port.get_or_insert(value.clone());
                    push_config(&mut options, "Port", &value);
                }
                _ => {
                    if LAST_WINS_OPTIONS.iter().any(|(o, _)| *o == option) {
                        last_wins.retain(|(o, _)| *o != option);
                        last_wins.push((option, value));
                    }
                    // Forwarding (-D / -L / -R / -w), logging (-E) and the escape character (-e) are irrelevant
                    // to sending
                }
            },
        }
    }
    let host = host?;
    let mut front: Vec<String> = Vec::new();
    for (option, value) in last_wins {
        let (_, key) = LAST_WINS_OPTIONS.iter().find(|(o, _)| *o == option)?;
        push_config(&mut front, key, &value);
    }
    front.extend(options);

    let bracketed = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.clone()
    };
    let user_prefix = user
        .as_ref()
        .map(|user| format!("{user}@"))
        .unwrap_or_default();
    let label = match &port {
        Some(port) => format!("{user_prefix}{bracketed}:{port}"),
        None => format!("{user_prefix}{host}"),
    };
    Some(SshTarget {
        label,
        options: front,
        host: bracketed,
    })
}

/// Splits an ssh destination (`[user@]host` or `ssh://[user@]host[:port]`) into user / host / port
fn parse_destination(destination: &str) -> Option<(Option<String>, String, Option<String>)> {
    if destination.is_empty() || destination.starts_with('-') {
        return None;
    }
    if let Some(rest) = destination.strip_prefix("ssh://") {
        let authority = rest.split('/').next().unwrap_or(rest);
        let (user, hostport) = match authority.rsplit_once('@') {
            // The user in a URI can be URL-encoded (OpenSSH's parse_uri urldecodes it)
            Some((user, hostport)) => (Some(percent_decode(user)?), hostport),
            None => (None, authority),
        };
        let (host, port) = if let Some(inner) = hostport.strip_prefix('[') {
            let (host, after) = inner.split_once(']')?;
            (
                host.to_string(),
                after.strip_prefix(':').map(str::to_string),
            )
        } else {
            match hostport.split_once(':') {
                Some((host, port)) => (host.to_string(), Some(port.to_string())),
                None => (hostport.to_string(), None),
            }
        };
        if host.is_empty() {
            return None;
        }
        return Some((user, host, port.filter(|port| !port.is_empty())));
    }
    // The user in `user@host` can contain @ (ssh also splits at the last @)
    let (user, host) = match destination.rsplit_once('@') {
        Some((user, host)) => (Some(user.to_string()), host.to_string()),
        None => (None, destination.to_string()),
    };
    if host.is_empty() {
        return None;
    }
    Some((user, host, None))
}

/// Decodes `%XX`. Invalid sequences and NUL fail, as in OpenSSH's urldecode
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            let byte = u8::from_str_radix(hex, 16).ok()?;
            if byte == 0 {
                return None;
            }
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Builds the scp arguments (excluding the program name)
pub fn scp_args(
    target: &SshTarget,
    sources: &[String],
    remote_dir: &str,
    recursive: bool,
) -> Vec<String> {
    let mut args = vec!["-o".to_string(), "BatchMode=yes".to_string()];
    if recursive {
        args.push("-r".into());
    }
    args.extend(target.options.iter().cloned());
    // ssh's -o lets the earlier value win, so placing these after the ssh-side options makes them act as
    // defaults. This keeps scp (and the confirmation dialog) from waiting forever on an unreachable host
    args.extend(["-o".into(), "ConnectTimeout=15".into()]);
    args.push("--".into());
    args.extend(sources.iter().cloned());
    args.push(format!("{}:{}", target.host, remote_path(remote_dir)));
    args
}

/// Turns the destination directory into the scp destination path. Empty and `~` mean the home
/// directory. A trailing `/` is added so that a file with that name is not created when the directory
/// does not exist
fn remote_path(remote_dir: &str) -> String {
    let dir = remote_dir.trim();
    if dir.is_empty() || dir == "~" || dir == "~/" {
        return String::new();
    }
    if dir.ends_with('/') {
        dir.to_string()
    } else {
        format!("{dir}/")
    }
}

/// Extracts argv and the environment variables from the contents of macOS `KERN_PROCARGS2`.
/// It starts with argc (int), the executable path and NUL padding, followed by argv and the
/// environment variables separated by NUL
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_procargs2(buffer: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let argc = i32::from_ne_bytes(buffer.get(..4)?.try_into().ok()?);
    if argc <= 0 {
        return None;
    }
    let mut rest = &buffer[4..];
    let exec_end = rest.iter().position(|&b| b == 0)?;
    rest = &rest[exec_end..];
    let start = rest.iter().position(|&b| b != 0)?;
    rest = &rest[start..];
    let mut strings = rest
        .split(|&b| b == 0)
        .map(|s| String::from_utf8_lossy(s).into_owned());
    let argv: Vec<String> = strings.by_ref().take(argc as usize).collect();
    if argv.len() != argc as usize {
        return None;
    }
    let env = strings.take_while(|s| !s.is_empty()).collect();
    Some((argv, env))
}

/// Looks up one entry in a list of environment variables (`KEY=value`)
pub fn env_value(env: &[String], key: &str) -> Option<String> {
    env.iter().find_map(|entry| {
        entry
            .strip_prefix(key)?
            .strip_prefix('=')
            .map(str::to_string)
    })
}

/// A process's argv and environment variables
#[cfg(target_os = "macos")]
pub fn process_args(pid: i32) -> Option<(Vec<String>, Vec<String>)> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: only queries the size (oldp is null)
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: buffer has size bytes, and sysctl updates size to the length it wrote
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    buffer.truncate(size);
    parse_procargs2(&buffer)
}

#[cfg(target_os = "linux")]
pub fn process_args(pid: i32) -> Option<(Vec<String>, Vec<String>)> {
    let split = |bytes: Vec<u8>| -> Vec<String> {
        bytes
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect()
    };
    let argv = split(std::fs::read(format!("/proc/{pid}/cmdline")).ok()?);
    let env = std::fs::read(format!("/proc/{pid}/environ"))
        .map(split)
        .unwrap_or_default();
    Some((argv, env))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn process_args(_pid: i32) -> Option<(Vec<String>, Vec<String>)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_string).collect()
    }

    fn target(line: &str) -> Option<SshTarget> {
        parse_ssh_argv(&argv(line))
    }

    #[test]
    fn plain_host() {
        let t = target("ssh example.com").unwrap();
        assert_eq!(t.label, "example.com");
        assert_eq!(t.host, "example.com");
        assert!(t.options.is_empty());
    }

    #[test]
    fn user_port_and_identity_become_scp_options_in_order() {
        let t = target("ssh -p 2222 -i /k/id -o ControlPath=/tmp/c -A user@host").unwrap();
        assert_eq!(t.label, "user@host:2222");
        assert_eq!(t.host, "host");
        assert_eq!(
            t.options,
            argv("-o Port=2222 -i /k/id -o ControlPath=/tmp/c -o User=user")
        );
    }

    #[test]
    fn combined_flags_and_attached_values() {
        let t = target("/usr/bin/ssh -tt -4p2222 -luser host").unwrap();
        assert_eq!(t.label, "user@host:2222");
        assert_eq!(t.options, argv("-4 -o Port=2222 -o User=user"));
    }

    #[test]
    fn options_after_the_destination_are_read_and_the_command_is_ignored() {
        let t = target("ssh host -p 2200 -t tmux attach -d").unwrap();
        assert_eq!(t.label, "host:2200");
        assert_eq!(t.options, argv("-o Port=2200"));
    }

    // ssh picks user / port by the value that comes first. Passing them as -o in the same order makes the
    // inner ssh pick the same ones
    #[test]
    fn the_first_user_and_port_win_like_ssh() {
        let t = target("ssh -l other me@host").unwrap();
        assert_eq!(t.label, "other@host");
        assert_eq!(t.options, argv("-o User=other -o User=me"));

        let t = target("ssh -p 2222 ssh://host:2022").unwrap();
        assert_eq!(t.label, "host:2222");
        assert_eq!(t.options, argv("-o Port=2222 -o Port=2022"));

        let t = target("ssh -o Port=2200 -p 2222 host").unwrap();
        assert_eq!(t.label, "host:2200");
        assert_eq!(t.options, argv("-o Port=2200 -o Port=2222"));
    }

    // ssh overwrites -S etc. later, so the last value goes into the first -o so that it always wins
    #[test]
    fn last_wins_options_go_first_with_the_last_value() {
        let t = target("ssh -o ControlPath=/o -S /a -S /b host").unwrap();
        assert_eq!(t.options, argv("-o ControlPath=/b -o ControlPath=/o"));
    }

    #[test]
    fn ssh_uri_with_port_and_ipv6() {
        let t = target("ssh ssh://me@[::1]:2022").unwrap();
        assert_eq!(t.label, "me@[::1]:2022");
        assert_eq!(t.host, "[::1]");
        assert_eq!(t.options, argv("-o User=me -o Port=2022"));
        let t = target("ssh ::1").unwrap();
        assert_eq!(t.host, "[::1]");
    }

    #[test]
    fn uri_user_is_percent_decoded() {
        let t = target("ssh ssh://user%40foo@localhost:22").unwrap();
        assert_eq!(t.label, "user@foo@localhost:22");
        assert_eq!(t.options, argv("-o User=user@foo -o Port=22"));
        assert!(target("ssh ssh://bad%4@host").is_none());
        assert!(target("ssh ssh://nul%00@host").is_none());
        // The user of a non-URI destination is kept as is (ssh does not decode it either)
        assert_eq!(target("ssh a%40b@host").unwrap().label, "a%40b@host");
    }

    #[test]
    fn connection_options_are_kept_and_others_dropped() {
        let t = target(
            "ssh -L 8080:localhost:80 -E /tmp/log -J jump -o RemoteCommand=tmux -o User=x host",
        )
        .unwrap();
        assert_eq!(t.label, "x@host");
        assert_eq!(t.options, argv("-J jump -o User=x"));
    }

    #[test]
    fn non_interactive_or_unknown_invocations_are_rejected() {
        assert!(target("ssh -G host").is_none());
        assert!(target("ssh -W host:22 jump").is_none());
        assert!(target("ssh -O check host").is_none());
        assert!(target("ssh -Z host").is_none());
        assert!(target("ssh -p").is_none());
        assert!(target("ssh").is_none());
        assert!(target("sshd -D").is_none());
        assert!(target("zsh -l").is_none());
    }

    #[test]
    fn relative_config_file_is_rejected() {
        assert!(target("ssh -F ./config alias").is_none());
        assert!(target("ssh -F config alias").is_none());
        assert!(target("ssh -F ~/.ssh/other alias").is_some());
        assert!(target("ssh -F /etc/ssh/cfg alias").is_some());
    }

    #[test]
    fn double_dash_ends_options() {
        let t = target("ssh -p 2 -- host -p 3").unwrap();
        assert_eq!(t.label, "host:2");
    }

    #[test]
    fn identity_changes_with_pid_and_hidden_options() {
        let a = target("ssh -o HostName=server-a alias").unwrap();
        let b = target("ssh -o HostName=server-b alias").unwrap();
        assert_eq!(a.label, b.label);
        assert_ne!(a.identity(10), b.identity(10));
        assert_ne!(a.identity(10), a.identity(11));
        assert_eq!(a.identity(10), a.clone().identity(10));
    }

    #[test]
    fn config_entry_accepts_both_forms() {
        assert_eq!(config_entry("Port=22"), ("port".into(), "22".into()));
        assert_eq!(config_entry("User  me "), ("user".into(), "me".into()));
        assert_eq!(config_entry("user = me"), ("user".into(), "me".into()));
    }

    #[test]
    fn scp_args_put_sources_after_double_dash() {
        let t = target("ssh -p 2222 user@host").unwrap();
        let args = scp_args(&t, &["/a b".into(), "/c".into()], " ~ ", false);
        assert_eq!(
            args,
            vec![
                "-o",
                "BatchMode=yes",
                "-o",
                "Port=2222",
                "-o",
                "User=user",
                "-o",
                "ConnectTimeout=15",
                "--",
                "/a b",
                "/c",
                "host:"
            ]
        );
        let args = scp_args(&t, &["/d".into()], "/var/tmp", true);
        assert_eq!(args[2], "-r");
        assert_eq!(args.last().unwrap(), "host:/var/tmp/");
    }

    #[test]
    fn procargs2_layout() {
        let mut buffer = 2i32.to_ne_bytes().to_vec();
        buffer.extend(b"/usr/bin/ssh\0\0\0\0ssh\0host\0SSH_AUTH_SOCK=/tmp/agent\0HOME=/h\0\0junk");
        let (argv, env) = parse_procargs2(&buffer).unwrap();
        assert_eq!(argv, vec!["ssh", "host"]);
        assert_eq!(
            env_value(&env, "SSH_AUTH_SOCK").as_deref(),
            Some("/tmp/agent")
        );
        assert_eq!(env_value(&env, "HOME").as_deref(), Some("/h"));
        assert!(parse_procargs2(&0i32.to_ne_bytes()).is_none());
        assert!(parse_procargs2(&[1]).is_none());
    }
}
