//! OS notifications for commands that finished, and bells that rang, while the user was elsewhere
//! (CYBERNEURA-DEV-1665).
//!
//! The text has only the tab's name, the outcome and the time it took. **Never the command or its
//! output**: notifications stay in the OS's notification center, out of Astragal's control.

use crate::activity::Activity;
use crate::config::NotificationsConfig;
use std::time::{Duration, Instant};
use tauri::AppHandle;

/// Shortest time between two bell notifications of the same tab
const BELL_INTERVAL: Duration = Duration::from_secs(30);
/// Shortest time between two looks at the windows for a bell. A program can ring without end, and each
/// look waits for the main thread
const BELL_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// Characters of the tab's name kept
const NAME_MAX_CHARS: usize = 60;

/// Decides which activities of one tab are worth a notification
#[derive(Default)]
pub struct Gate {
    bell_checked: Option<Instant>,
    bell_shown: Option<Instant>,
}

impl Gate {
    /// `away` tells whether the user cannot be looking at the tab's window. It is only asked when the
    /// answer matters.
    pub fn admits(
        &mut self,
        activity: Activity,
        config: &NotificationsConfig,
        now: Instant,
        away: impl FnOnce() -> bool,
    ) -> bool {
        match activity {
            Activity::Finished { elapsed, .. } => {
                let threshold = config.notify_long_command_seconds;
                threshold > 0 && elapsed >= Duration::from_secs(threshold) && away()
            }
            Activity::Bell => {
                let within = |last: Option<Instant>, interval| {
                    last.is_some_and(|last| now.saturating_duration_since(last) < interval)
                };
                if !config.notify_bells
                    || within(self.bell_shown, BELL_INTERVAL)
                    || within(self.bell_checked, BELL_CHECK_INTERVAL)
                {
                    return false;
                }
                self.bell_checked = Some(now);
                if !away() {
                    return false;
                }
                self.bell_shown = Some(now);
                true
            }
        }
    }
}

/// The title and the body
pub fn text(tab_name: &str, activity: Activity) -> (String, String) {
    let mut name: String = tab_name
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MAX_CHARS)
        .collect();
    if name.trim().is_empty() {
        name = "Terminal".into();
    }
    let body = match activity {
        Activity::Finished { exit_code, elapsed } => {
            let took = format_elapsed(elapsed);
            match exit_code {
                Some(0) => format!("Command finished in {took}"),
                Some(code) => format!("Command failed after {took} (exit code {code})"),
                None => format!("Command ended after {took}"),
            }
        }
        Activity::Bell => "Bell".into(),
    };
    (name, body)
}

/// `42s` / `1m 42s` / `1h 2m`
fn format_elapsed(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    }
}

/// Names the tab in a notification, for the click. It has this process's PID: a notification left by an
/// earlier Astragal must not open whichever tab has the number now.
fn identifier(label: &str, tab_id: u32) -> String {
    format!("{}/{label}/{tab_id}", std::process::id())
}

fn parse_identifier(identifier: &str) -> Option<(&str, u32)> {
    let mut parts = identifier.splitn(3, '/');
    if parts.next()?.parse::<u32>().ok()? != std::process::id() {
        return None;
    }
    Some((parts.next()?, parts.next()?.parse().ok()?))
}

/// Shows a notification. A newer one of the same tab takes the place of the older one. Clicking it shows
/// the tab.
pub fn show(app: &AppHandle, label: &str, tab_id: u32, title: String, body: String) {
    let handle = app.clone();
    let identifier = identifier(label, tab_id);
    // Not the thread that reads the pty: the OS's notification service can take its time to answer
    let shown = app.run_on_main_thread(move || platform::show(&handle, &identifier, &title, &body));
    if let Err(e) = shown {
        eprintln!("astragal: failed to show a notification: {e}");
    }
}

fn clicked(app: &AppHandle, identifier: &str) {
    if let Some((label, tab_id)) = parse_identifier(identifier) {
        crate::reveal_tab(app, label, tab_id);
    }
}

#[cfg(target_os = "macos")]
mod platform {
    //! `NSUserNotificationCenter` (macos/notification.m). It is deprecated, but it is what
    //! tauri-plugin-notification uses too, and that plugin does not tell about clicks.
    use std::ffi::{c_char, CStr, CString};
    use std::sync::OnceLock;
    use tauri::AppHandle;

    static APP: OnceLock<AppHandle> = OnceLock::new();

    extern "C" {
        fn astragal_notify(
            identifier: *const c_char,
            title: *const c_char,
            body: *const c_char,
            clicked: extern "C" fn(*const c_char),
        ) -> bool;
    }

    extern "C" fn on_click(identifier: *const c_char) {
        // SAFETY: a NUL-terminated string that lives until this returns
        let identifier = unsafe { CStr::from_ptr(identifier) };
        if let (Some(app), Ok(identifier)) = (APP.get(), identifier.to_str()) {
            super::clicked(app, identifier);
        }
    }

    pub fn show(app: &AppHandle, identifier: &str, title: &str, body: &str) {
        APP.get_or_init(|| app.clone());
        let (Ok(identifier), Ok(title), Ok(body)) =
            (CString::new(identifier), CString::new(title), CString::new(body))
        else {
            return;
        };
        // SAFETY: called on the main thread; the strings are copied inside
        let shown =
            unsafe { astragal_notify(identifier.as_ptr(), title.as_ptr(), body.as_ptr(), on_click) };
        if !shown {
            eprintln!("astragal: notifications are only available in the bundled app");
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A test binary has no bundle, so all this can check is that the .m is linked and refuses quietly
        #[test]
        fn nothing_happens_outside_a_bundle() {
            let text = CString::new("test").unwrap();
            let shown = unsafe { astragal_notify(text.as_ptr(), text.as_ptr(), text.as_ptr(), on_click) };
            assert!(!shown);
        }
    }
}

#[cfg(windows)]
mod platform {
    use tauri::AppHandle;
    use tauri_winrt_notification::Toast;

    pub fn show(app: &AppHandle, identifier: &str, title: &str, body: &str) {
        let handle = app.clone();
        let identifier = identifier.to_string();
        // The installer registers the identifier with the Start menu shortcut. Without one (a
        // development build) Windows drops the toast
        let shown = Toast::new(&app.config().identifier)
            .title(title)
            .text1(body)
            .on_activated(move |_| {
                // Called on a thread of the system
                let (app, identifier) = (handle.clone(), identifier.clone());
                let _ = handle.run_on_main_thread(move || super::clicked(&app, &identifier));
                Ok(())
            })
            .show();
        if let Err(e) = shown {
            eprintln!("astragal: failed to show a notification: {e}");
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use tauri::AppHandle;

    /// Linux is not distributed
    pub fn show(app: &AppHandle, identifier: &str, title: &str, body: &str) {
        eprintln!("astragal: notification: {title}: {body}");
        // The click handler has no other user on this platform
        let _ = || super::clicked(app, identifier);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finished(exit_code: Option<i32>, seconds: u64) -> Activity {
        Activity::Finished {
            exit_code,
            elapsed: Duration::from_secs(seconds),
        }
    }

    #[test]
    fn only_long_commands_are_told_and_only_when_away() {
        let config = NotificationsConfig::default();
        let now = Instant::now();
        let mut gate = Gate::default();
        assert!(gate.admits(finished(Some(0), 20), &config, now, || true));
        assert!(gate.admits(finished(Some(1), 3600), &config, now, || true));
        assert!(!gate.admits(finished(Some(0), 3600), &config, now, || false));
        assert!(!gate.admits(finished(Some(0), 19), &config, now, || panic!("not asked")));
    }

    #[test]
    fn zero_seconds_turns_command_notifications_off() {
        let config = NotificationsConfig {
            notify_long_command_seconds: 0,
            ..Default::default()
        };
        assert!(!Gate::default().admits(finished(Some(0), 3600), &config, Instant::now(), || true));
    }

    #[test]
    fn repeated_bells_are_thinned_out() {
        let config = NotificationsConfig::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut gate = Gate::default();
        assert!(gate.admits(Activity::Bell, &config, at(0), || true));
        for secs in 1..30 {
            assert!(!gate.admits(Activity::Bell, &config, at(secs), || panic!("not asked")));
        }
        assert!(gate.admits(Activity::Bell, &config, at(30), || true));
        // A command that finishes in between is still told
        assert!(gate.admits(finished(Some(0), 25), &config, at(31), || true));
    }

    #[test]
    fn a_bell_the_user_was_there_for_does_not_hold_back_the_next_one() {
        let config = NotificationsConfig::default();
        let start = Instant::now();
        let mut gate = Gate::default();
        assert!(!gate.admits(Activity::Bell, &config, start, || false));
        assert!(!gate.admits(Activity::Bell, &config, start, || panic!("asked again at once")));
        assert!(gate.admits(Activity::Bell, &config, start + Duration::from_secs(1), || true));
    }

    #[test]
    fn bell_notifications_can_be_turned_off() {
        let config = NotificationsConfig {
            notify_bells: false,
            ..Default::default()
        };
        assert!(!Gate::default().admits(Activity::Bell, &config, Instant::now(), || true));
    }

    #[test]
    fn the_text_has_the_name_the_outcome_and_the_time() {
        let pair = |title: &str, body: &str| (title.to_string(), body.to_string());
        assert_eq!(text("zsh 1", finished(Some(0), 102)), pair("zsh 1", "Command finished in 1m 42s"));
        assert_eq!(
            text("build", finished(Some(1), 25)),
            pair("build", "Command failed after 25s (exit code 1)")
        );
        assert_eq!(text("build", finished(None, 3720)), pair("build", "Command ended after 1h 2m"));
        assert_eq!(text(" \u{1b}", Activity::Bell), pair("Terminal", "Bell"));
        assert_eq!(text(&"あ".repeat(100), Activity::Bell).0.chars().count(), NAME_MAX_CHARS);
    }

    #[test]
    fn a_click_finds_the_tab_unless_another_run_made_the_notification() {
        assert_eq!(parse_identifier(&identifier("small", 12)), Some(("small", 12)));
        let other = std::process::id() + 1;
        assert_eq!(parse_identifier(&format!("{other}/small/12")), None);
        assert_eq!(parse_identifier("small/12"), None);
        assert_eq!(parse_identifier(""), None);
    }
}
