//! Where a new tab starts when it is opened from another tab (`terminal.new_tab_directory: current`,
//! CYBERNEURA-DEV-1664).

use std::path::{Path, PathBuf};

/// What runs in the foreground of the tab
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Foreground {
    /// The shell itself, at its prompt
    Shell,
    /// A command, which can be another shell with a directory of its own
    Command,
    /// A connection to another machine
    Remote,
}

/// The directory the tab reported with OSC 7, else the one its shell process is in, else `None`.
///
/// The reported directory is output of the tab, which can be anything (a server's path, a directory
/// deleted since), so it is not used without looking at the disk. At the prompt it must also be where the
/// shell really is: the last report can be a server's, from an ssh that has ended.
pub fn resolve(
    reported: Option<&str>,
    shell_directory: Option<PathBuf>,
    foreground: Foreground,
) -> Option<PathBuf> {
    reported
        .filter(|_| foreground != Foreground::Remote)
        .and_then(|path| local_form(path, cfg!(windows)))
        .map(PathBuf::from)
        .filter(|path| enterable(path))
        .filter(|path| match &shell_directory {
            Some(real) if foreground == Foreground::Shell => is_same(path, real),
            _ => true,
        })
        .or_else(|| shell_directory.filter(|path| enterable(path)))
}

/// Whether both lead to the same directory. The shell reports the path the user took, with its symbolic
/// links, and the OS the one without
fn is_same(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Whether the program is found in the same place from any directory. A relative one, or a relative
/// entry in PATH, would run whatever has the shell's name in the directory of the new tab
pub fn found_from_anywhere(program: &Path, path: Option<&std::ffi::OsStr>) -> bool {
    // Windows looks it up from Astragal's own directory
    cfg!(windows)
        || program.is_absolute()
        || (program.components().count() == 1
            && path.is_some_and(|path| std::env::split_paths(path).all(|dir| dir.is_absolute())))
}

/// Programs whose output comes from another machine, including the directories in it
pub fn reports_another_host(program: &str) -> bool {
    matches!(program, "ssh" | "autossh" | "mosh-client")
}

/// The path of a `file:` URL as the OS writes it: `/C:/Users` is `C:/Users` on Windows. Other paths are
/// refused there: `//server/share` would connect to the server just by being looked at, and `/home/me`
/// is a server's, not this machine's
fn local_form(path: &str, windows: bool) -> Option<&str> {
    if !windows {
        return Some(path);
    }
    match path.as_bytes() {
        [b'/', drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => Some(&path[1..]),
        _ => None,
    }
}

fn enterable(path: &Path) -> bool {
    path.is_absolute() && path.is_dir() && searchable(path)
}

/// Whether chdir would succeed. The shell would not start at all in a directory it may not enter
#[cfg(unix)]
fn searchable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: path is a NUL-terminated string that outlives the call
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

#[cfg(not(unix))]
fn searchable(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok()
}

/// The current directory of a process
#[cfg(target_os = "macos")]
pub fn process_directory(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let pid = i32::try_from(pid).ok()?;
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>();
    // SAFETY: a plain C struct of integers and char arrays, for which all zeros is a valid value
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is `size` bytes long, and the kernel writes no more than that
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&mut info as *mut libc::proc_vnodepathinfo).cast(),
            size as libc::c_int,
        )
    };
    if usize::try_from(written).ok()? < size {
        return None;
    }
    // vip_path is char[MAXPATHLEN], which the libc crate declares as an array of arrays
    let path: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .iter()
        .flatten()
        .map(|c| *c as u8)
        .take_while(|c| *c != 0)
        .collect();
    (!path.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&path)))
}

#[cfg(target_os = "linux")]
pub fn process_directory(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn process_directory(_pid: u32) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own per test, removed at the end
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "astragal-{name}-{}-{}",
                std::process::id(),
                std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The path as it stands in a `file:` URL
    fn url_path(path: &Path) -> String {
        let path = path.to_str().unwrap().replace('\\', "/");
        if path.starts_with('/') { path } else { format!("/{path}") }
    }

    #[test]
    fn the_reported_directory_comes_before_the_shells() {
        let dir = TempDir::new("reported");
        let reported = dir.0.join("日本語 100% #1");
        std::fs::create_dir(&reported).unwrap();
        let found = resolve(
            Some(&url_path(&reported)),
            Some(dir.0.clone()),
            Foreground::Command,
        );
        assert_eq!(found, Some(reported));
    }

    #[test]
    fn a_directory_that_cannot_be_used_falls_back_to_the_shells() {
        let dir = TempDir::new("fallback");
        let file = dir.0.join("file");
        std::fs::write(&file, "").unwrap();
        let missing = dir.0.join("missing");
        let (missing_url, file_url) = (url_path(&missing), url_path(&file));
        for reported in [None, Some(""), Some("."), Some(&*missing_url), Some(&*file_url), Some("/a\0b")] {
            assert_eq!(
                resolve(reported, Some(dir.0.clone()), Foreground::Command),
                Some(dir.0.clone()),
                "{reported:?}"
            );
        }
        assert_eq!(resolve(Some(&missing_url), Some(missing.clone()), Foreground::Command), None);
        assert_eq!(resolve(None, None, Foreground::Shell), None);
    }

    #[test]
    fn a_servers_directory_is_not_used() {
        let dir = TempDir::new("remote");
        let (local, server) = (dir.0.join("local"), dir.0.join("server"));
        std::fs::create_dir(&local).unwrap();
        std::fs::create_dir(&server).unwrap();
        let from = |foreground, shell| resolve(Some(&url_path(&server)), shell, foreground);
        assert_eq!(from(Foreground::Remote, Some(local.clone())), Some(local.clone()));
        assert_eq!(from(Foreground::Remote, None), None);
        // Left over from an ssh that has ended
        assert_eq!(from(Foreground::Shell, Some(local.clone())), Some(local));
        // Where the shell cannot be asked, the report is all there is
        assert_eq!(from(Foreground::Shell, None), Some(server));
    }

    #[cfg(unix)]
    #[test]
    fn at_the_prompt_the_path_keeps_its_symbolic_links() {
        let dir = TempDir::new("link");
        let (real, link) = (dir.0.join("real"), dir.0.join("link"));
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let found = resolve(Some(&url_path(&link)), Some(real), Foreground::Shell);
        assert_eq!(found, Some(link));
    }

    #[cfg(unix)]
    #[test]
    fn only_a_shell_found_from_anywhere_may_start_elsewhere() {
        let found = |program: &str, path: Option<&str>| {
            found_from_anywhere(Path::new(program), path.map(std::ffi::OsStr::new))
        };
        assert!(found("/bin/zsh", None));
        assert!(found("zsh", Some("/usr/bin:/bin")));
        for path in [Some("/usr/bin:."), Some("/usr/bin:"), Some("bin:/bin"), None] {
            assert!(!found("zsh", path), "{path:?}");
        }
        assert!(!found("./zsh", Some("/bin")));
        assert!(!found("bin/zsh", Some("/bin")));
    }

    #[test]
    fn only_drive_paths_are_local_on_windows() {
        assert_eq!(local_form("/C:/Users/日本語", true), Some("C:/Users/日本語"));
        assert_eq!(local_form("/C:/Users/me", false), Some("/C:/Users/me"));
        for other in ["//server/share", "/home/me", "/C:", "C:/Users", ""] {
            assert_eq!(local_form(other, true), None, "{other}");
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_directory_of_a_real_process_is_read() {
        // Canonical, since the temporary directory of macOS is behind a symbolic link
        let dir = TempDir::new("process");
        let cwd = dir.0.join("日本語 100%").to_path_buf();
        std::fs::create_dir(&cwd).unwrap();
        let cwd = cwd.canonicalize().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .current_dir(&cwd)
            .spawn()
            .unwrap();
        let found = process_directory(child.id());
        child.kill().unwrap();
        let _ = child.wait();
        assert_eq!(found, Some(cwd));
        assert_eq!(process_directory(u32::MAX), None);
    }
}
