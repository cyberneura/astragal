//! Reading and writing the config file for the Settings window (CYBERNEURA-DEV-1297).
//!
//! Policy (the same as Flashcap's Preferences):
//! - The GUI reads and writes only the local config file. Values from `config_override_command`
//!   (secrets pulled from 1Password etc.) are not mixed with the local values before the merge and are
//!   never written back to the file. Overridden keys keep "the value that was in the file" on save
//! - A file that cannot be read (a YAML error, an unknown key) is not rewritten. The user fixes it with
//!   Edit as Text
//! - Writes are serialized and replace the file by renaming a temporary file in the same directory.
//!   A symlink has its target rewritten (a link managed by dotfiles is not clobbered by a real file)
//! - The file is rewritten from the structure, so comments are lost. `<name>.bak` is kept before the
//!   first overwrite
//! - API key values are never passed to the webview. Only "whether one is set" is returned

use crate::config::{self, Config, CONFIG_OVERRIDE_COMMAND_KEY, MAX_PANE_BREAKPOINTS};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;

/// Serializes writes (so that repeated Save clicks or a race with a text save never write a
/// half-finished file).
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Keys treated as secrets. Their values are never passed to the webview, and on save the file's value
/// is kept unless it was explicitly changed
const ANTHROPIC_API_KEY: &str = "ai_tools.anthropic.api_key";
const OPENAI_API_KEY: &str = "ai_tools.openai.api_key";
/// Lines put at the top of a file saved from the GUI. Comment detection (`has_hand_written_comments`)
/// treats them, like the template's lines, as "not hand-written"
const SAVED_HEADER: &str = "# Astragal config file (saved from Settings…).\n\
# Every option is described in https://github.com/cyberneura/astragal#configuration\n";

/// Maximum number of turns included in the context (the same as the agent_chat section of the README)
const MAX_CONTEXT_TURNS: usize = 20;

#[derive(Debug, Clone, Serialize)]
pub struct SecretState {
    /// Whether the local config file has a value
    pub in_file: bool,
    /// Whether config_override_command outputs a value
    pub overridden: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowDefaults {
    pub main: config::ResolvedWindow,
    pub small: config::ResolvedWindow,
}

/// What is passed when the Settings window opens.
#[derive(Debug, Clone, Serialize)]
pub struct SettingsSnapshot {
    pub path: String,
    /// Why the file cannot be read. When Some, the GUI does not allow editing (it points to Edit as Text)
    pub error: Option<String>,
    /// The values of the local config file (before the override). API keys are emptied
    pub config: Option<Config>,
    pub defaults: Config,
    pub window_defaults: WindowDefaults,
    pub override_command: String,
    /// Keys overridden by config_override_command (as read at startup)
    pub overridden: Vec<String>,
    pub anthropic_api_key: SecretState,
    pub openai_api_key: SecretState,
    /// Whether there are hand-written comments. The user is asked once before saving
    pub has_comments: bool,
    pub min_interval_seconds: u64,
    pub max_notify_seconds: u64,
    pub max_context_turns: usize,
}

/// A change to an API key field. `Keep` leaves the value in the file as it is.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(tag = "action", content = "value", rename_all = "lowercase")]
pub enum SecretChange {
    Keep,
    Set(String),
    Clear,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveRequest {
    pub config: Config,
    pub override_command: String,
    pub anthropic_api_key: SecretChange,
    pub openai_api_key: SecretChange,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FieldError {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SaveOutcome {
    /// Path of the backup created for the first time by this save
    pub backup: Option<String>,
    /// Whether the file has changes that take effect only after a restart (including those from earlier
    /// saves). Filled in by the caller (lib.rs) by comparing with the running config
    pub restart_needed: bool,
    /// The written contents, read the same way as at startup (without the override). Used to pick out
    /// the settings applied without a restart. Contains API keys, so it is not sent to the webview
    #[serde(skip)]
    pub config: Config,
    /// The config_override_command of the written contents
    #[serde(skip)]
    pub override_command: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SaveError {
    /// Invalid input. Says which field, so that the error is shown right there
    Invalid { errors: Vec<FieldError> },
    /// Reading or writing the file failed
    Failed { message: String },
}

impl From<String> for SaveError {
    fn from(message: String) -> Self {
        SaveError::Failed { message }
    }
}

// ── Loading ──────────────────────────────────────────────────────────────────

pub fn snapshot(path: &Path, overridden: &[String]) -> SettingsSnapshot {
    let defaults = Config::default();
    let secret = |key: &str, local: Option<&Mapping>| SecretState {
        in_file: local
            .and_then(|doc| get_path(doc, key))
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty()),
        overridden: overridden.iter().any(|path| path == key),
    };
    let base = SettingsSnapshot {
        path: path.display().to_string(),
        error: None,
        config: None,
        defaults,
        window_defaults: WindowDefaults {
            main: config::MAIN_WINDOW_DEFAULT,
            small: config::SMALL_WINDOW_DEFAULT,
        },
        override_command: String::new(),
        overridden: overridden.to_vec(),
        anthropic_api_key: secret(ANTHROPIC_API_KEY, None),
        openai_api_key: secret(OPENAI_API_KEY, None),
        has_comments: false,
        min_interval_seconds: config::MIN_TAB_SUMMARY_INTERVAL_SECS,
        max_notify_seconds: config::MAX_NOTIFY_SECS,
        max_context_turns: MAX_CONTEXT_TURNS,
    };
    match read_local(path) {
        Ok((text, doc, mut local)) => {
            clear_secrets(&mut local);
            SettingsSnapshot {
                config: Some(local),
                override_command: doc
                    .get(CONFIG_OVERRIDE_COMMAND_KEY)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                anthropic_api_key: secret(ANTHROPIC_API_KEY, Some(&doc)),
                openai_api_key: secret(OPENAI_API_KEY, Some(&doc)),
                has_comments: has_hand_written_comments(&text),
                ..base
            }
        }
        Err(error) => SettingsSnapshot {
            error: Some(error),
            ..base
        },
    }
}

/// Clears the values that are not passed to the webview.
fn clear_secrets(config: &mut Config) {
    config.ai_tools.anthropic.api_key.clear();
    config.ai_tools.openai.api_key.clear();
}

/// Reads the local config file (without running the override). A missing file is treated as empty.
fn read_local(path: &Path) -> Result<(String, Mapping, Config), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Failed to read {}: {e}", path.display())),
    };
    let doc = config::parse_mapping(&text, &path.display().to_string())?;
    config::override_command(&doc)?;
    let local = config::parse_config(doc.clone(), path)?;
    Ok((text, doc, local))
}

/// Whether there are comments other than the template's and the GUI's header.
///
/// Counts ` #` after a value as well as comments at the start of a line (a `#` inside quotes can be a
/// false positive, but that only shows the confirmation dialog once more, so it errs on the safe side).
fn has_hand_written_comments(text: &str) -> bool {
    let known: std::collections::HashSet<&str> = config::CONFIG_TEMPLATE
        .lines()
        .chain(SAVED_HEADER.lines())
        .map(str::trim)
        .collect();
    text.lines().map(str::trim).any(|line| {
        if line.starts_with('#') {
            return !known.contains(line);
        }
        line.contains(" #") || line.contains("\t#")
    })
}

// ── Validation ───────────────────────────────────────────────────────────────

/// Returns the values that cannot be saved, per field. `sanitize` at startup silently resets them to
/// the defaults, but the GUI does not save and has the user fix them on the spot.
pub fn validate(config: &Config, override_command: &str) -> Vec<FieldError> {
    let mut errors = Vec::new();
    let mut push = |path: &str, message: String| {
        errors.push(FieldError {
            path: path.to_string(),
            message,
        })
    };

    if config.font.family.trim().is_empty() {
        push("font.family", "Enter at least one font name.".into());
    }
    if !(config.font.size.is_finite() && config.font.size > 0.0) {
        push("font.size", "Must be a number greater than 0.".into());
    }
    for (name, spec) in [
        ("main", &config.window.main),
        ("small", &config.window.small),
    ] {
        for (field, value) in [("width", spec.width), ("height", spec.height)] {
            if let Some(size) = value {
                if !(size.is_finite() && size > 0.0) {
                    push(
                        &format!("window.{name}.{field}"),
                        "Must be a number greater than 0, or empty for the default.".into(),
                    );
                }
            }
        }
    }
    for (path, values) in [
        ("panes.column_breakpoints", &config.panes.column_breakpoints),
        ("panes.row_breakpoints", &config.panes.row_breakpoints),
    ] {
        let ascending = values.windows(2).all(|pair| pair[0] < pair[1]);
        if values.len() > MAX_PANE_BREAKPOINTS || values.contains(&0) || !ascending {
            push(
                path,
                format!(
                    "Up to {MAX_PANE_BREAKPOINTS} ascending numbers greater than 0, \
                     or empty to never split."
                ),
            );
        }
    }
    for (path, value) in [
        ("hotkeys.window", &config.hotkeys.window),
        ("hotkeys.small_window", &config.hotkeys.small_window),
    ] {
        let Some(shortcut) = value.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Err(e) = tauri_plugin_global_shortcut::Shortcut::from_str(shortcut) {
            push(path, format!("Not a valid shortcut: {e}"));
        }
    }
    for key in config.shell.env.keys() {
        if key.trim().is_empty() || key.contains('=') || key.contains('\0') {
            push(
                "shell.env",
                format!("{key:?} is not a valid environment variable name."),
            );
        }
    }
    for (key, value) in &config.theme {
        if key.trim().is_empty() || value.trim().is_empty() {
            push(
                "theme",
                "Every theme entry needs a name and a value.".into(),
            );
            break;
        }
    }
    if config.tab_summary.interval_seconds < config::MIN_TAB_SUMMARY_INTERVAL_SECS {
        push(
            "tab_summary.interval_seconds",
            format!(
                "Must be at least {} seconds.",
                config::MIN_TAB_SUMMARY_INTERVAL_SECS
            ),
        );
    }
    if config.notifications.notify_long_command_seconds > config::MAX_NOTIFY_SECS {
        push(
            "notifications.notify_long_command_seconds",
            format!("Must be between 0 and {}.", config::MAX_NOTIFY_SECS),
        );
    }
    if config.agent_chat.context_turns > MAX_CONTEXT_TURNS {
        push(
            "agent_chat.context_turns",
            format!("Must be between 0 and {MAX_CONTEXT_TURNS}."),
        );
    }
    if config.command_suggest.context_turns > MAX_CONTEXT_TURNS {
        push(
            "command_suggest.context_turns",
            format!("Must be between 0 and {MAX_CONTEXT_TURNS}."),
        );
    }
    let command = override_command.trim();
    if !command.is_empty() && shlex::split(command).is_none_or(|argv| argv.is_empty()) {
        push(
            CONFIG_OVERRIDE_COMMAND_KEY,
            "Could not split the command line (unbalanced quotes?).".into(),
        );
    }
    errors
}

// ── Writing ──────────────────────────────────────────────────────────────────

/// Whether `path` itself, a parent or a child is overridden (the same check as the frontend's
/// `isOverridden`).
fn is_overridden(path: &str, overridden: &[String]) -> bool {
    overridden.iter().any(|key| {
        key == path || key.starts_with(&format!("{path}.")) || path.starts_with(&format!("{key}."))
    })
}

/// Rewrites the file with the contents of the GUI.
pub fn save(
    path: &Path,
    request: &SaveRequest,
    overridden: &[String],
) -> Result<SaveOutcome, SaveError> {
    let mut errors = validate(&request.config, &request.override_command);
    // Overridden keys only keep the file's value, so they are not validated. Even if the file's value is
    // invalid, the app runs on the overridden value, and the GUI shows it read-only so it cannot be fixed
    errors.retain(|error| !is_overridden(&error.path, overridden));
    if !errors.is_empty() {
        return Err(SaveError::Invalid { errors });
    }
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let target = write_target(path)?;
    // A file that cannot be read is not rewritten (the user fixes it; the GUI does not guess and discard
    // its contents)
    let (_, old_doc, _) = read_local(&target).map_err(|e| {
        format!("{e}\nAstragal does not overwrite a file it cannot read. Fix it with Edit as Text.")
    })?;
    let doc = build_document(request, &old_doc, overridden)?;
    // Before writing, make sure it can be read the same way as at startup
    let config = config::parse_config(doc.clone(), &target)?;
    let override_command = config::override_command(&doc)?;
    let yaml = serde_yaml::to_string(&Value::Mapping(doc))
        .map_err(|e| format!("Failed to write the settings as YAML: {e}"))?;
    let text = if yaml.trim() == "{}" {
        SAVED_HEADER.to_string()
    } else {
        format!("{SAVED_HEADER}{yaml}")
    };
    let backup = write_with_backup(&target, &text)?;
    Ok(SaveOutcome {
        backup,
        restart_needed: false,
        config,
        override_command,
    })
}

/// Rewrites the file with the contents of Edit as Text. Contents that cannot be read the same way as
/// at startup (without the override) are not written.
pub fn save_text(path: &Path, text: &str) -> Result<SaveOutcome, SaveError> {
    let source = path.display().to_string();
    let doc = config::parse_mapping(text, &source)?;
    let override_command = config::override_command(&doc)?;
    let config = config::parse_config(doc, path)?;
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let target = write_target(path)?;
    let backup = write_with_backup(&target, text)?;
    Ok(SaveOutcome {
        backup,
        restart_needed: false,
        config,
        override_command,
    })
}

/// The config_override_command that was in the file at startup. None if it cannot be read
pub fn file_override_command(path: &Path) -> Option<String> {
    read_local(path)
        .ok()
        .and_then(|(_, doc, _)| config::override_command(&doc).ok().flatten())
}

/// Whether settings that take effect only after a restart differ between the saved contents and the
/// running config. `saved` is sanitized before comparing, like `running` (so that values fixed at
/// startup do not say "restart needed" every time).
///
/// The font, theme and panes (applied by live_display) and keys overridden by config_override_command
/// (the file's values are not used) are not compared. Some keys contain dots (environment variable
/// names and theme color names), so neither the paths nor the override keys are joined with dots:
/// they are compared as per-level names.
pub fn needs_restart(saved: &Config, running: &Config, overridden: &[Vec<String>]) -> bool {
    let saved = sanitized(saved);
    let (Ok(saved), Ok(running)) = (to_mapping(&saved), to_mapping(running)) else {
        return true;
    };
    fn differs(a: Option<&Value>, b: Option<&Value>, path: &mut Vec<String>, overridden: &[Vec<String>]) -> bool {
        // An overridden key or a key below it is not compared (ancestor mappings are still walked)
        if overridden.iter().any(|key| path.starts_with(key)) {
            return false;
        }
        match (a, b) {
            (Some(Value::Mapping(a)), Some(Value::Mapping(b))) => a.keys().chain(b.keys()).any(|key| {
                path.push(key.as_str().map(str::to_string).unwrap_or_else(|| format!("{key:?}")));
                let changed = differs(a.get(key), b.get(key), path, overridden);
                path.pop();
                changed
            }),
            _ => a != b,
        }
    }
    saved.keys().chain(running.keys()).any(|key| {
        let name = key.as_str().unwrap_or_default();
        if ["font", "theme", "panes"].contains(&name) {
            return false;
        }
        differs(saved.get(key), running.get(key), &mut vec![name.to_string()], overridden)
    })
}

/// Builds the settings applied without a restart from the saved contents. `saved` is sanitized first,
/// as at startup (a text save skips the per-field validation, so unusable values are fixed to what a
/// restart would give).
///
/// Keys overridden by config_override_command keep the value in effect now (`current`), not the
/// file's. The override result is from startup and is not rerun on every save (saving would stall
/// waiting for 1Password approval).
pub fn live_display(saved: &Config, current: &config::DisplayConfig, overridden: &[Vec<String>]) -> config::DisplayConfig {
    // An overridden key itself or its ancestor (compared as per-level names; theme color names can
    // contain dots)
    let keep = |path: &[&str]| {
        overridden
            .iter()
            .any(|key| path.len() >= key.len() && key.iter().zip(path).all(|(a, b)| a == b))
    };
    let saved = &sanitized(saved);
    let mut display = config::DisplayConfig::from_config(saved);
    if keep(&["font", "family"]) {
        display.font.family = current.font.family.clone();
    }
    if keep(&["font", "size"]) {
        display.font.size = current.font.size;
    }
    let names: Vec<String> = saved.theme.keys().chain(current.theme.keys()).cloned().collect();
    for name in names {
        if !keep(&["theme", name.as_str()]) {
            continue;
        }
        match current.theme.get(&name) {
            Some(value) => display.theme.insert(name, value.clone()),
            None => display.theme.remove(&name),
        };
    }
    if keep(&["panes", "column_breakpoints"]) {
        display.panes.column_breakpoints = current.panes.column_breakpoints.clone();
    }
    if keep(&["panes", "row_breakpoints"]) {
        display.panes.row_breakpoints = current.panes.row_breakpoints.clone();
    }
    display
}

/// The config fixed the same way as at startup (warnings are discarded)
fn sanitized(config: &Config) -> Config {
    let mut fixed = config.clone();
    fixed.sanitize();
    fixed
}

/// The file's contents shown in Edit as Text. Empty if there is no file.
pub fn read_text(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("Failed to read {}: {e}", path.display())),
    }
}

/// Builds the YAML tree to save. Values equal to the defaults are not written (keeping the file's
/// promise that "only the keys written override the defaults"). Overridden keys and unchanged API keys
/// keep the file's values.
fn build_document(
    request: &SaveRequest,
    old_doc: &Mapping,
    overridden: &[String],
) -> Result<Mapping, String> {
    let mut config = request.config.clone();
    // null means "no hotkey", but if pruning against the defaults removed it, the default hotkey would
    // come back. Write an empty string instead (which also means none)
    for hotkey in [&mut config.hotkeys.window, &mut config.hotkeys.small_window] {
        if hotkey.is_none() {
            *hotkey = Some(String::new());
        }
    }
    clear_secrets(&mut config);

    let mut doc = to_mapping(&config)?;
    let defaults = to_mapping(&Config::default())?;
    prune_defaults(&mut doc, &defaults);

    for (key, change) in [
        (ANTHROPIC_API_KEY, &request.anthropic_api_key),
        (OPENAI_API_KEY, &request.openai_api_key),
    ] {
        match change {
            SecretChange::Keep => copy_path(&mut doc, old_doc, key),
            SecretChange::Set(value) if !value.trim().is_empty() => {
                set_path(&mut doc, key, Value::String(value.trim().to_string()))
            }
            SecretChange::Set(_) | SecretChange::Clear => remove_path(&mut doc, key),
        }
    }
    // Overridden keys keep the value that was in the file, not the GUI's. The GUI shows them read-only,
    // but this also makes sure a merged value that slipped in is never written back to the local file
    for key in overridden {
        copy_path(&mut doc, old_doc, key);
    }

    let command = request.override_command.trim();
    if !command.is_empty() {
        doc.insert(
            Value::String(CONFIG_OVERRIDE_COMMAND_KEY.to_string()),
            Value::String(command.to_string()),
        );
    }
    Ok(doc)
}

fn to_mapping(config: &Config) -> Result<Mapping, String> {
    match serde_yaml::to_value(config) {
        Ok(Value::Mapping(map)) => Ok(map),
        Ok(_) => Err("The settings did not serialize to a mapping".to_string()),
        Err(e) => Err(format!("Failed to serialize the settings: {e}")),
    }
}

/// Drops values equal to the defaults, nulls and mappings that became empty.
fn prune_defaults(doc: &mut Mapping, defaults: &Mapping) {
    let keys: Vec<Value> = doc.keys().cloned().collect();
    for key in keys {
        let default = defaults.get(&key);
        let remove = match doc.get_mut(&key) {
            Some(Value::Null) => true,
            Some(Value::Mapping(child)) => {
                match default {
                    Some(Value::Mapping(default_child)) => prune_defaults(child, default_child),
                    _ => prune_defaults(child, &Mapping::new()),
                }
                child.is_empty()
            }
            Some(value) => default == Some(value),
            None => false,
        };
        if remove {
            doc.remove(&key);
        }
    }
}

fn split_path(path: &str) -> Vec<Value> {
    path.split('.')
        .map(|part| Value::String(part.to_string()))
        .collect()
}

fn get_path<'a>(doc: &'a Mapping, path: &str) -> Option<&'a Value> {
    let parts = split_path(path);
    let (last, parents) = parts.split_last()?;
    let mut map = doc;
    for part in parents {
        map = map.get(part)?.as_mapping()?;
    }
    map.get(last)
}

fn set_path(doc: &mut Mapping, path: &str, value: Value) {
    let parts = split_path(path);
    let Some((last, parents)) = parts.split_last() else {
        return;
    };
    let mut map = doc;
    for part in parents {
        let entry = map
            .entry(part.clone())
            .or_insert_with(|| Value::Mapping(Mapping::new()));
        if !entry.is_mapping() {
            *entry = Value::Mapping(Mapping::new());
        }
        map = entry.as_mapping_mut().expect("just made a mapping");
    }
    map.insert(last.clone(), value);
}

/// Removes the key, and also parent mappings that became empty.
fn remove_path(doc: &mut Mapping, path: &str) {
    fn walk(map: &mut Mapping, parts: &[Value]) {
        let Some((first, rest)) = parts.split_first() else {
            return;
        };
        if rest.is_empty() {
            map.remove(first);
            return;
        }
        let empty = match map.get_mut(first).and_then(Value::as_mapping_mut) {
            Some(child) => {
                walk(child, rest);
                child.is_empty()
            }
            None => false,
        };
        if empty {
            map.remove(first);
        }
    }
    walk(doc, &split_path(path));
}

/// Copies the value in `from` to `to`. If `from` has none, removes it from `to` too.
fn copy_path(to: &mut Mapping, from: &Mapping, path: &str) {
    match get_path(from, path) {
        Some(value) => set_path(to, path, value.clone()),
        None => remove_path(to, path),
    }
}

/// The real file to write. For a symlink, its target is written.
fn write_target(path: &Path) -> Result<PathBuf, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(path).map_err(|e| {
            format!(
                "{} is a symbolic link whose target cannot be resolved: {e}",
                path.display()
            )
        }),
        _ => Ok(path.to_path_buf()),
    }
}

fn backup_path(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| "config.yaml".into());
    name.push(".bak");
    target.with_file_name(name)
}

/// Keeps a backup the first time only, then replaces the file with a temporary file + rename.
fn write_with_backup(target: &Path, text: &str) -> Result<Option<String>, String> {
    let dir = target
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;

    let mut backup = None;
    if target.exists() {
        let bak = backup_path(target);
        // Checked with symlink_metadata (so a broken symlink is not taken as "missing" and written through)
        if std::fs::symlink_metadata(&bak).is_err() {
            std::fs::copy(target, &bak).map_err(|e| {
                format!(
                    "Failed to back up {} to {}: {e}",
                    target.display(),
                    bak.display()
                )
            })?;
            backup = Some(bak.display().to_string());
        }
    }

    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.yaml".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{file_name}.{}-{nanos}.tmp", std::process::id()));
    // create_new: never open an existing file or symlink (so a planted link cannot break another file).
    // API keys may be written, so the file is readable only by the owner from the moment it is created
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(&tmp)
        .map_err(|e| format!("Failed to write {}: {e}", tmp.display()))?;
    let result = (|| -> std::io::Result<()> {
        use std::io::Write;
        // Take over the permissions of the existing file if there is one (otherwise stay 0600)
        if let Ok(meta) = std::fs::metadata(target) {
            file.set_permissions(meta.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, target)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Failed to write {}: {e}", target.display()));
    }
    Ok(backup)
}

// ── Test run of config_override_command ──────────────────────────────────────

/// Runs the override command and returns only the number of keys it overrides (never the values).
///
/// It fails if the merged result contains an unusable value, but serde's message can contain the value
/// (`invalid type: string "sk-…"`), so only the key names are returned.
pub fn test_override(path: &Path, command: &str) -> Result<usize, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("Enter a command first.".to_string());
    }
    let overrides = config::fetch_override(command).map_err(|e| override_failure(&e))?;
    let keys = config::leaf_paths(&overrides);
    let mut doc = match read_local(path) {
        Ok((_, doc, _)) => doc,
        Err(_) => Mapping::new(),
    };
    config::merge_mapping(&mut doc, &overrides);
    if config::parse_config(doc, path).is_err() {
        return Err(format!(
            "The command printed {} key(s), but Astragal cannot use the result (an unknown key \
             or a value of the wrong type). Keys: {}",
            keys.len(),
            keys.join(", ")
        ));
    }
    Ok(keys.len())
}

/// Turns an override failure into fixed wording that contains no values.
///
/// The error from `fetch_override` contains the whole command (the values themselves, for a command
/// that prints YAML with `echo`) and the child's stderr (a helper may log the YAML it fetched), so it is
/// not passed to the webview: only the stage that failed and the exit code are returned. For details,
/// the user runs it in a terminal.
fn override_failure(error: &str) -> String {
    let reason = if error.contains("unbalanced quotes") {
        "Could not split the command line (unbalanced quotes?).".to_string()
    } else if error.contains("Failed to run") {
        "Could not start the command. Check that the program exists (on PATH or as an \
         absolute path)."
            .to_string()
    } else if error.contains("timed out") {
        "The command timed out (it may be waiting for 1Password or another approval).".to_string()
    } else if error.contains("exited with an error") {
        let code = error
            .split_once("(code=")
            .and_then(|(_, rest)| rest.split_once(')'))
            .map(|(code, _)| code.trim_start_matches("Some(").to_string())
            .unwrap_or_else(|| "unknown".to_string());
        format!("The command failed (exit code {code}).")
    } else if error.contains("produced no output") {
        "The command printed nothing.".to_string()
    } else if error.contains("not valid UTF-8") {
        "The command printed something that is not UTF-8 text.".to_string()
    } else if error.contains("Failed to parse YAML") || error.contains("is not a YAML mapping") {
        "The command's output is not a YAML mapping.".to_string()
    } else {
        "The command failed.".to_string()
    };
    format!("{reason} Run it in a terminal to see its output.")
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("astragal-settings-test-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("should create temp dir");
        dir
    }

    fn request(config: Config) -> SaveRequest {
        SaveRequest {
            config,
            override_command: String::new(),
            anthropic_api_key: SecretChange::Keep,
            openai_api_key: SecretChange::Keep,
        }
    }

    fn reload(path: &Path) -> Config {
        read_local(path).expect("saved file should load").2
    }

    #[test]
    fn saved_settings_round_trip() {
        // Arrange
        let path = temp_dir("round-trip").join("config.yaml");
        let mut config = Config::default();
        config.font.size = 17.0;
        config.font.family = "Menlo".into();
        config.shell.command = Some("/bin/bash".into());
        config.shell.env.insert("LANG".into(), "ja_JP.UTF-8".into());
        config.window.small.width = Some(640.0);
        config.window.main.hide_on_blur = Some(true);
        config.theme.insert("background".into(), "#000000".into());
        config.tab_summary.enabled = true;
        config.tab_summary.interval_seconds = 300;
        config.agent_chat.blacklist = vec!["secret".into()];

        // Act
        save(&path, &request(config.clone()), &[]).expect("should save");

        // Assert
        let loaded = reload(&path);
        assert_eq!(
            serde_yaml::to_value(&loaded).unwrap(),
            serde_yaml::to_value(&config).unwrap()
        );
    }

    #[test]
    fn only_values_different_from_the_defaults_are_written() {
        // Arrange
        let path = temp_dir("minimal").join("config.yaml");
        let mut config = Config::default();
        config.font.size = 15.0;

        // Act
        save(&path, &request(config), &[]).expect("should save");

        // Assert
        let text = std::fs::read_to_string(&path).unwrap();
        let doc = config::parse_mapping(&text, "test").unwrap();
        assert_eq!(config::leaf_paths(&doc), vec!["font.size".to_string()]);
    }

    #[test]
    fn disabled_hotkey_stays_disabled() {
        // Arrange
        let path = temp_dir("hotkey").join("config.yaml");
        let mut config = Config::default();
        config.hotkeys.window = None;

        // Act
        save(&path, &request(config), &[]).expect("should save");

        // Assert
        assert!(reload(&path).hotkeys.window().is_none());
        assert!(reload(&path).hotkeys.small_window().is_some());
    }

    #[test]
    fn overridden_keys_keep_the_local_value() {
        // Arrange
        let path = temp_dir("override").join("config.yaml");
        std::fs::write(&path, "font:\n  size: 13.5\n").unwrap();
        let mut config = Config::default();
        // Suppose the merged value (the value the override output) was sent
        config.font.size = 30.0;
        config.font.family = "Menlo".into();
        let overridden = vec!["font.size".to_string(), "theme.background".to_string()];
        config.theme.insert("background".into(), "#123456".into());

        // Act
        save(&path, &request(config), &overridden).expect("should save");

        // Assert
        let loaded = reload(&path);
        assert_eq!(loaded.font.size, 13.5);
        assert_eq!(loaded.font.family, "Menlo");
        assert!(!loaded.theme.contains_key("background"));
    }

    #[test]
    fn api_keys_are_kept_unless_changed() {
        // Arrange
        let path = temp_dir("secret-keep").join("config.yaml");
        std::fs::write(&path, "ai_tools:\n  anthropic:\n    api_key: sk-local\n").unwrap();
        let snapshot = snapshot(&path, &[]);
        let config = snapshot.config.clone().expect("should read");

        // Act
        save(&path, &request(config), &[]).expect("should save");

        // Assert
        assert_eq!(
            snapshot.config.unwrap().ai_tools.anthropic.api_key,
            "",
            "the key must not reach the webview"
        );
        assert!(snapshot.anthropic_api_key.in_file);
        assert!(!snapshot.openai_api_key.in_file);
        assert_eq!(reload(&path).ai_tools.anthropic.api_key, "sk-local");
    }

    #[test]
    fn api_keys_can_be_set_and_cleared() {
        // Arrange
        let path = temp_dir("secret-change").join("config.yaml");
        std::fs::write(&path, "ai_tools:\n  anthropic:\n    api_key: sk-old\n").unwrap();
        let mut req = request(Config::default());
        req.anthropic_api_key = SecretChange::Clear;
        req.openai_api_key = SecretChange::Set(" sk-new ".into());

        // Act
        save(&path, &req, &[]).expect("should save");

        // Assert
        let loaded = reload(&path);
        assert_eq!(loaded.ai_tools.anthropic.api_key, "");
        assert_eq!(loaded.ai_tools.openai.api_key, "sk-new");
    }

    #[test]
    fn overridden_api_key_is_never_written() {
        // Arrange
        let path = temp_dir("secret-override").join("config.yaml");
        std::fs::write(&path, "config_override_command: op read x\n").unwrap();
        let mut req = request(Config::default());
        req.override_command = "op read x".into();
        req.anthropic_api_key = SecretChange::Set("sk-merged".into());

        // Act
        save(&path, &req, &[ANTHROPIC_API_KEY.to_string()]).expect("should save");

        // Assert
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("sk-merged"), "{text}");
        assert!(
            text.contains("config_override_command: op read x"),
            "{text}"
        );
    }

    #[test]
    fn backup_is_made_before_the_first_overwrite_only() {
        // Arrange
        let path = temp_dir("backup").join("config.yml");
        std::fs::write(&path, "# my notes\nfont:\n  size: 14\n").unwrap();
        let bak = path.with_file_name("config.yml.bak");

        // Act
        let first = save(&path, &request(Config::default()), &[]).expect("should save");
        let second = save(&path, &request(Config::default()), &[]).expect("should save again");

        // Assert
        assert_eq!(
            first.backup.as_deref(),
            Some(bak.display().to_string().as_str())
        );
        assert!(second.backup.is_none());
        assert_eq!(
            std::fs::read_to_string(&bak).unwrap(),
            "# my notes\nfont:\n  size: 14\n"
        );
    }

    #[test]
    fn unreadable_file_is_not_overwritten() {
        // Arrange
        let path = temp_dir("unreadable").join("config.yaml");
        std::fs::write(&path, "fonts:\n  size: 14\n").unwrap();

        // Act
        let result = save(&path, &request(Config::default()), &[]);

        // Assert
        assert!(matches!(result, Err(SaveError::Failed { .. })));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "fonts:\n  size: 14\n"
        );
        assert!(snapshot(&path, &[]).error.is_some());
    }

    #[test]
    fn invalid_values_are_reported_per_field_and_not_saved() {
        // Arrange
        let path = temp_dir("invalid").join("config.yaml");
        let mut config = Config::default();
        config.font.size = 0.0;
        config.tab_summary.interval_seconds = 5;
        config.notifications.notify_long_command_seconds = 100_000;
        config.hotkeys.window = Some("Control+Nope".into());
        config.window.main.width = Some(-1.0);

        // Act
        let result = save(&path, &request(config), &[]);

        // Assert
        let Err(SaveError::Invalid { errors }) = result else {
            panic!("should be invalid: {result:?}");
        };
        let paths: Vec<&str> = errors.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "font.size",
                "window.main.width",
                "hotkeys.window",
                "tab_summary.interval_seconds",
                "notifications.notify_long_command_seconds"
            ]
        );
        assert!(!path.exists());
    }

    #[test]
    fn unusable_pane_breakpoints_are_reported_and_not_saved() {
        // Arrange
        let path = temp_dir("panes-invalid").join("config.yaml");
        let mut config = Config::default();
        config.panes.column_breakpoints = vec![2000, 1000];
        config.panes.row_breakpoints = vec![500, 1000, 1500, 2000];

        // Act
        let result = save(&path, &request(config), &[]);

        // Assert
        let Err(SaveError::Invalid { errors }) = result else {
            panic!("should be invalid: {result:?}");
        };
        let paths: Vec<&str> = errors.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, vec!["panes.column_breakpoints", "panes.row_breakpoints"]);
        assert!(!path.exists());
    }

    #[test]
    fn empty_pane_breakpoints_are_written_so_splitting_stays_off() {
        // Arrange
        let path = temp_dir("panes-empty").join("config.yaml");
        let mut config = Config::default();
        config.panes.row_breakpoints = Vec::new();

        // Act
        save(&path, &request(config), &[]).expect("should save");

        // Assert
        let loaded = reload(&path);
        assert!(loaded.panes.row_breakpoints.is_empty());
        assert_eq!(loaded.panes.column_breakpoints, vec![1100]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("column_breakpoints"), "defaults are pruned: {text}");
    }

    #[test]
    fn live_display_takes_the_saved_font_theme_and_panes() {
        // Arrange
        let current = config::DisplayConfig::from_config(&Config::default());
        let mut saved = Config::default();
        saved.font.size = 16.0;
        saved.theme.insert("background".into(), "#000000".into());
        saved.panes.column_breakpoints = vec![1200, 2400];

        // Act
        let display = live_display(&saved, &current, &[]);

        // Assert
        assert_eq!(display.font.size, 16.0);
        assert_eq!(display.theme.get("background").map(String::as_str), Some("#000000"));
        assert_eq!(display.panes.column_breakpoints, vec![1200, 2400]);
    }

    #[test]
    fn live_display_keeps_the_values_the_override_command_set() {
        // Arrange: the override made the font 20 and the background red at startup
        let mut running = Config::default();
        running.font.size = 20.0;
        running.theme.insert("background".into(), "#ff0000".into());
        running.panes.row_breakpoints = vec![900];
        let current = config::DisplayConfig::from_config(&running);
        let overridden: Vec<Vec<String>> = [["font", "size"], ["theme", "background"], ["panes", "row_breakpoints"]]
            .iter()
            .map(|key| key.iter().map(|part| part.to_string()).collect())
            .collect();
        let mut saved = Config::default();
        saved.font.size = 14.0;
        saved.font.family = "Menlo".into();
        saved.theme.insert("foreground".into(), "#eeeeee".into());

        // Act
        let display = live_display(&saved, &current, &overridden);

        // Assert
        assert_eq!(display.font.size, 20.0);
        assert_eq!(display.font.family, "Menlo");
        assert_eq!(display.theme.get("background").map(String::as_str), Some("#ff0000"));
        assert_eq!(display.theme.get("foreground").map(String::as_str), Some("#eeeeee"));
        assert_eq!(display.panes.row_breakpoints, vec![900]);
    }

    #[test]
    fn an_overridden_theme_key_does_not_pin_another_whose_name_it_extends() {
        // Arrange: the override sets the theme key "background.extra"; the user changes "background"
        let mut running = Config::default();
        running.theme.insert("background.extra".into(), "#ff0000".into());
        let current = config::DisplayConfig::from_config(&running);
        let mut saved = running.clone();
        saved.theme.insert("background".into(), "#000000".into());
        let overridden = vec![vec!["theme".to_string(), "background.extra".to_string()]];

        // Act
        let display = live_display(&saved, &current, &overridden);

        // Assert
        assert_eq!(display.theme.get("background").map(String::as_str), Some("#000000"));
        assert_eq!(display.theme.get("background.extra").map(String::as_str), Some("#ff0000"));
    }

    #[test]
    fn text_saved_unusable_values_apply_as_a_restart_would() {
        // Arrange: Edit as Text is not validated field by field; the font runs at 20 now
        let mut running = Config::default();
        running.font.size = 20.0;
        let current = config::DisplayConfig::from_config(&running);
        let mut saved = Config::default();
        saved.font.size = 0.0;
        saved.panes.column_breakpoints = vec![3000, 0, 1000];

        // Act
        let display = live_display(&saved, &current, &[]);

        // Assert
        assert_eq!(display.font.size, Config::default().font.size);
        assert_eq!(display.panes.column_breakpoints, vec![1000, 3000]);
    }

    #[test]
    fn values_fixed_at_startup_do_not_ask_for_a_restart_on_every_save() {
        // Arrange: the file says 5; startup raised it to the minimum
        let mut running = Config::default();
        running.tab_summary.interval_seconds = 5;
        running.sanitize();
        let mut saved = Config::default();
        saved.tab_summary.interval_seconds = 5;

        // Act
        let restart = needs_restart(&saved, &running, &[]);

        // Assert
        assert!(!restart);
    }

    #[test]
    fn an_overridden_variable_does_not_hide_another_whose_name_extends_it() {
        // Arrange: the override sets APP; the user changes APP.MODE, a different variable
        let mut running = Config::default();
        running.shell.env.insert("APP".into(), "from-override".into());
        running.shell.env.insert("APP.MODE".into(), "dev".into());
        let mut saved = running.clone();
        saved.shell.env.insert("APP.MODE".into(), "prod".into());
        let overridden = vec![vec!["shell".to_string(), "env".to_string(), "APP".to_string()]];

        // Act
        let restart = needs_restart(&saved, &running, &overridden);

        // Assert
        assert!(restart);
    }

    #[test]
    fn a_changed_environment_variable_with_a_dot_needs_a_restart() {
        // Arrange
        let mut running = Config::default();
        running.shell.env.insert("APP.MODE".into(), "dev".into());
        let mut saved = running.clone();
        saved.shell.env.insert("APP.MODE".into(), "prod".into());

        // Act
        let restart = needs_restart(&saved, &running, &[]);

        // Assert
        assert!(restart);
    }

    #[test]
    fn font_theme_and_pane_changes_need_no_restart() {
        // Arrange
        let running = Config::default();
        let mut saved = Config::default();
        saved.font.size = 18.0;
        saved.theme.insert("background".into(), "#000000".into());
        saved.panes.column_breakpoints = vec![900];

        // Act
        let restart = needs_restart(&saved, &running, &[]);

        // Assert
        assert!(!restart);
    }

    #[test]
    fn other_changes_need_a_restart_unless_overridden() {
        // Arrange
        let running = Config::default();
        let mut saved = Config::default();
        saved.terminal.close_on_exit = false;

        // Act
        let plain = needs_restart(&saved, &running, &[]);
        let overridden = needs_restart(&saved, &running, &[vec!["terminal".to_string(), "close_on_exit".to_string()]]);

        // Assert
        assert!(plain);
        assert!(!overridden, "the file value of an overridden key is not used");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_target_is_written() {
        // Arrange
        let dir = temp_dir("symlink");
        let real = dir.join("real.yaml");
        std::fs::write(&real, "font:\n  size: 14\n").unwrap();
        let link = dir.join("config.yaml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut config = Config::default();
        config.font.size = 18.0;

        // Act
        save(&link, &request(config), &[]).expect("should save");

        // Assert
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(reload(&real).font.size, 18.0);
        assert!(dir.join("real.yaml.bak").exists());
    }

    #[test]
    fn text_save_rejects_unknown_keys() {
        // Arrange
        let path = temp_dir("text").join("config.yaml");
        std::fs::write(&path, "font:\n  size: 14\n").unwrap();

        // Act
        let bad = save_text(&path, "fontz: {}\n");
        let good = save_text(&path, "# hi\nfont:\n  size: 16\n");

        // Assert
        assert!(bad.is_err());
        assert!(good.is_ok());
        assert_eq!(reload(&path).font.size, 16.0);
    }

    #[test]
    fn invalid_overridden_values_do_not_block_saving() {
        // Arrange
        let path = temp_dir("invalid-overridden").join("config.yaml");
        std::fs::write(&path, "font:\n  size: 0\n").unwrap();
        let mut config = read_local(&path).unwrap().2;
        config.ai.enabled = true;

        // Act
        let result = save(&path, &request(config), &["font.size".to_string()]);

        // Assert
        assert!(result.is_ok(), "{result:?}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("size: 0"), "{text}");
        assert!(reload(&path).ai.enabled);
    }

    #[test]
    fn ask_ai_provider_and_tool_settings_are_saved_and_reloaded() {
        // Arrange
        let path = temp_dir("ask-ai-provider").join("config.yaml");
        std::fs::write(&path, "ai:\n  enabled: true\n").unwrap();
        let mut config = read_local(&path).unwrap().2;
        config.ai.provider = config::TabSummaryProvider::Codex;
        config.ai_tools.codex.command = "/opt/codex/bin/codex".to_string();
        config.ai_tools.fm.enabled = false;

        // Act
        let result = save(&path, &request(config), &[]);

        // Assert
        assert!(result.is_ok(), "{result:?}");
        let loaded = reload(&path);
        assert_eq!(loaded.ai.provider, config::TabSummaryProvider::Codex);
        assert_eq!(loaded.ai_tools.codex.command, "/opt/codex/bin/codex");
        assert!(!loaded.ai_tools.fm.enabled);
        assert!(loaded.ai_tools.claude_code.enabled);
        assert_eq!(loaded.ai.model, "");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("provider: codex"), "{text}");
        assert!(!text.contains("model:"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn new_file_is_private_and_existing_permissions_are_kept() {
        use std::os::unix::fs::PermissionsExt;
        // Arrange
        let dir = temp_dir("permissions");
        let fresh = dir.join("fresh.yaml");
        let existing = dir.join("existing.yaml");
        std::fs::write(&existing, "").unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o640)).unwrap();

        // Act
        save(&fresh, &request(Config::default()), &[]).expect("should save");
        save(&existing, &request(Config::default()), &[]).expect("should save");

        // Assert
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&fresh), 0o600);
        assert_eq!(mode(&existing), 0o640);
    }

    #[cfg(unix)]
    #[test]
    fn override_test_errors_do_not_echo_the_command() {
        // Arrange
        let path = temp_dir("override-error").join("config.yaml");

        // Act
        let message = test_override(&path, "/bin/echo 'ai: [sk-secret'").expect_err("broken YAML");

        // Assert
        assert!(!message.contains("sk-secret"), "{message}");
    }

    #[cfg(unix)]
    #[test]
    fn override_test_failures_do_not_show_the_child_output() {
        // Arrange
        let path = temp_dir("override-stderr").join("config.yaml");

        // Act
        let message = test_override(&path, "/bin/sh -c 'echo sk-secret >&2; exit 3'")
            .expect_err("should fail");

        // Assert
        assert!(!message.contains("sk-secret"), "{message}");
        assert!(message.contains("exit code 3"), "{message}");
    }

    #[test]
    fn secret_changes_parse_from_the_webview_json() {
        let parse = |json: &str| serde_json::from_str::<SecretChange>(json).unwrap();
        assert_eq!(parse(r#"{"action":"keep"}"#), SecretChange::Keep);
        assert_eq!(parse(r#"{"action":"clear"}"#), SecretChange::Clear);
        assert_eq!(
            parse(r#"{"action":"set","value":"sk"}"#),
            SecretChange::Set("sk".into())
        );
    }

    #[test]
    fn comments_from_the_template_and_header_are_not_hand_written() {
        assert!(!has_hand_written_comments(config::CONFIG_TEMPLATE));
        assert!(!has_hand_written_comments(&format!(
            "{SAVED_HEADER}font:\n  size: 14\n"
        )));
        assert!(!has_hand_written_comments(
            "theme:\n  background: \"#111111\"\n"
        ));
        assert!(has_hand_written_comments("# mine\nfont:\n  size: 14\n"));
        assert!(has_hand_written_comments("font:\n  size: 14 # bigger\n"));
    }

    #[cfg(unix)]
    #[test]
    fn override_test_reports_only_the_key_count() {
        // Arrange
        let path = temp_dir("override-test").join("config.yaml");

        // Act
        let ok = test_override(
            &path,
            r#"/bin/echo '{"ai_tools": {"anthropic": {"api_key": "sk-secret"}}, "font": {"size": 20}}'"#,
        );
        let bad = test_override(&path, r#"/bin/echo '{"ai_tools": {"anthropic": {"api_key": 3, "nope": 1}}}'"#);

        // Assert
        assert_eq!(ok, Ok(2));
        let message = bad.expect_err("unknown key should fail");
        assert!(message.contains("ai_tools.anthropic.nope"), "{message}");
        assert!(!message.contains("sk-secret"));
    }
}
