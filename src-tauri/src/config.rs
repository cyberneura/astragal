//! Loading `~/.config/astragal/config.yaml`.
//!
//! If `config_override_command:` is set, the line is split into argv and run, and the YAML on its
//! standard output is merged recursively into the config tree (the same mechanism as queryfolio).
//! It is the hook for pulling settings from 1Password and the like, and runs without a shell.

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const CONFIG_OVERRIDE_COMMAND_KEY: &str = "config_override_command";

/// Timeout for running config_override_command.
/// Required: if it hung forever waiting on 1Password authentication, the app would never start.
const OVERRIDE_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// Environment variable that replaces the location of the config file (for development and testing).
const CONFIG_PATH_ENV: &str = "ASTRAGAL_CONFIG";

/// Nerd Fonts have no CJK glyphs, so CJK fonts are placed as fallbacks.
/// Menlo / Hiragino Sans are for macOS, Cascadia Mono / Consolas / MS Gothic for Windows.
/// Fonts that are not installed are skipped, so both sets are put in a single list.
const DEFAULT_FONT_FAMILY: &str = "'RobotoMono Nerd Font', 'Roboto Mono', Menlo, \
     'Cascadia Mono', Consolas, 'Hiragino Sans', 'MS Gothic', monospace";

/// The shell started on Windows when shell.command is not set. It is Windows PowerShell, which
/// is always present on Windows 10 / 11 (PowerShell 7's pwsh.exe needs a separate
/// installation).
const WINDOWS_DEFAULT_SHELL: &str = "powershell.exe";

/// Default model for Ask AI. It only returns one short line, so effort is low to cut the wait.
/// To favor speed, write `ai.model: claude-haiku-4-5` and `ai.effort: ""`.
pub(crate) const DEFAULT_AI_MODEL: &str = "claude-opus-5";
const DEFAULT_AI_EFFORT: &str = "low";
/// Environment variable read when `ai_tools.anthropic.api_key` is empty.
const ANTHROPIC_API_KEY_ENV: &str = "ANTHROPIC_API_KEY";
/// Environment variable read when `ai_tools.openai.api_key` is empty.
const OPENAI_API_KEY_ENV: &str = "OPENAI_API_KEY";
/// Default shortest interval (seconds) between regenerating a tab's name and summary. A CLI provider
/// takes several to tens of seconds per call and uses up the subscription's quota, so even a tab
/// that keeps printing is not summarized too often.
const DEFAULT_TAB_SUMMARY_INTERVAL_SECS: u64 = 120;
/// Lower bound of the interval (seconds). Keeps a 0 or 1 from starting the CLI on every output.
pub(crate) const MIN_TAB_SUMMARY_INTERVAL_SECS: u64 = 15;

/// Default for `notifications.notify_long_command_seconds`.
const DEFAULT_NOTIFY_SECS: u64 = 20;
/// Largest value for it (one day).
pub(crate) const MAX_NOTIFY_SECS: u64 = 86_400;

pub(crate) const MAIN_WINDOW_DEFAULT: ResolvedWindow = ResolvedWindow {
    width: 900.0,
    height: 580.0,
    hide_on_blur: false,
};

pub(crate) const SMALL_WINDOW_DEFAULT: ResolvedWindow = ResolvedWindow {
    width: 800.0,
    height: 600.0,
    hide_on_blur: true,
};

pub(crate) const CONFIG_TEMPLATE: &str = r##"# Astragal config file
# https://github.com/cyberneura/astragal
#
# Only the keys you write here override the defaults.
# You can also edit these settings from Settings… (the menu bar icon's menu, or
# Astragal > Settings… on macOS). Saving from there rewrites this file without comments.

# font:
#   # CSS font-family list passed to xterm, tried from left to right.
#   # Nerd Fonts have no CJK glyphs, so keep a CJK font in the fallbacks.
#   family: "'RobotoMono Nerd Font', Menlo, 'Hiragino Sans', monospace"
#   size: 13

# shell:
#   # Defaults to $SHELL, then /bin/zsh. On Windows defaults to powershell.exe
#   # (for PowerShell 7, write pwsh.exe).
#   command: /bin/zsh
#   # Defaults to ["-l"] (login shell). An app launched from the GUI does not
#   # read .zprofile otherwise, so PATH stays minimal. Use [] to run a
#   # non-shell command. On Windows defaults to [].
#   args: ["-l"]
#   # Extra environment for the pty. TERM and LANG can be overridden here too.
#   env:
#     LANG: ja_JP.UTF-8

# terminal:
#   # Close the tab when its shell process exits. Set to false to keep the tab
#   # open, so the output stays on screen and can be copied.
#   # A shell that exits before you type anything in that tab keeps its tab
#   # either way, so a shell that fails to start stays readable. So does a tab
#   # whose agent chat is answering or has queued messages or an unsent draft.
#   close_on_exit: true
#   # Ask before closing a tab where a command is still running, or whose agent
#   # chat is answering or has queued messages or an unsent draft.
#   confirm_close: true
#   # Where a new tab starts: home, or current for the directory of the tab you
#   # open it from.
#   new_tab_directory: home

# Finished commands and bells you did not see. Commands are followed in zsh, and in
# shells that print OSC 133 marks; elsewhere only bells work. A tab that is not
# showing gets a dot (red when the command failed) until you open it. A notification
# is shown when Astragal is not in front or the tab's window is hidden. It has the
# tab's first name (zsh 1), the outcome and the time taken, never the command or its
# output.
# notifications:
#   mark_finished_commands: true
#   mark_bells: true
#   # Notify about commands that took at least this many seconds. 0 turns it off.
#   notify_long_command_seconds: 20
#   notify_bells: true

# Global hotkeys. Set an empty string to disable one.
# Modifiers: Control / Option (Alt) / Shift / Command (Cmd, Super).
# On Windows, Command / Super is the Windows key.
# hotkeys:
#   window: "Control+Option+Command+A"
#   small_window: "Shift+Option+Command+A"

# window:
#   main:
#     width: 900
#     height: 580
#     # Set to true to hide the main window when it loses focus.
#     hide_on_blur: false
#   # The popover that drops down from the menu bar icon.
#   small:
#     width: 800
#     height: 600
#     hide_on_blur: true

# Split the terminal area into panes when it gets large. Measured in points on
# the terminal area only (the agent chat pane is not counted). Each list holds
# up to 3 ascending values, so the grid goes up to 4 x 4. Going past a value
# adds a column (or a row). A new pane shows a background tab, or stays empty
# until you click it to start a shell.
# Panes that no longer fit become background tabs. Use [] to never split in
# that direction.
# panes:
#   column_breakpoints: [1100]
#   row_breakpoints: [800]

# xterm theme. Only the keys you write here override the default theme.
# theme:
#   background: "#111111"
#   foreground: "#e6e6e6"
#   cursor: "#ffffff"

# AI tools used by Ask AI, tab names and summaries, next-command suggestions and agent
# chat. Each feature picks one with its provider; a tool turned off here cannot be
# picked. All are on by default; nothing is sent until a feature that uses them is on.
# ai_tools:
#   claude_code:            # the Claude Code CLI, on your Claude subscription
#     enabled: true
#     command: ""           # path or name of the CLI; empty uses claude on PATH
#     model: ""             # default model for Ask AI, summaries and suggestions
#                           # (not agent chat); empty uses each feature's default
#   codex:                  # the Codex CLI, on your ChatGPT subscription
#     enabled: true
#     command: ""
#     model: ""
#   fm:                     # Apple's on-device Foundation Models; nothing leaves the Mac
#     enabled: true
#     command: ""
#   anthropic:              # the Anthropic API
#     enabled: true
#     # Empty uses the ANTHROPIC_API_KEY environment variable. Rather than writing the
#     # key here, put it in the YAML that config_override_command prints.
#     api_key: ""
#     model: ""
#   openai:                 # the OpenAI API (empty api_key uses OPENAI_API_KEY)
#     enabled: true
#     api_key: ""
#     model: ""

# Ask AI (Cmd+I, Ctrl+Shift+I on Windows): describe what you want to do and get a
# shell command typed into the prompt for you to review. It never runs anything by
# itself. Off by default. What is sent to the provider: your request, the OS and shell
# names, and the terminal text you had selected when you opened the bar (if any).
# ai:
#   enabled: true
#   # anthropic / claude-code / codex / fm / openai (a tool in ai_tools). The CLIs run
#   # without tools, in an empty directory, with sandboxing required.
#   provider: anthropic
#   # Empty uses the tool's model, then the default (anthropic: claude-opus-5, the
#   # others as for tab_summary).
#   model: ""
#   # Sent as output_config.effort (anthropic only). Use "" for models without effort
#   # (claude-haiku-4-5).
#   effort: low

# Tab names and summaries: name each tab (up to 10 full-width / 20 half-width
# characters, unique among the open tabs) and summarize what is going on in it, from
# the last lines of its output. Off by default. When on, the last ~120 lines of each
# tab that printed something are sent to the provider below, at most once per
# interval_seconds per tab.
# tab_summary:
#   enabled: true
#   # claude-code / codex / fm / openai / anthropic (a tool in ai_tools)
#   provider: claude-code
#   # Where to show the summary: tooltip (hover a tab) or bar (also two lines under the tab bar)
#   display: tooltip
#   # Empty uses the tool's model, then the default (claude-code: haiku, openai:
#   # gpt-6-luna, anthropic: claude-haiku-5-5, codex: the CLI's own default).
#   model: ""
#   # The shortest time between two updates of the same tab (seconds, at least 15).
#   interval_seconds: 120

# Next-command suggestions (main window, zsh only): at an empty shell prompt, press
# Down to have the provider suggest the next command. It is typed in without Enter;
# you decide whether to run it. Down still walks the history once you have typed or
# pressed Up. Off by default. What is sent: the OS and shell names, the current
# directory, and the last context_turns completed commands with their output
# (turns matching agent_chat.blacklist or the built-in secret words are left out).
# command_suggest:
#   enabled: true
#   provider: claude-code  # a tool in ai_tools, as for tab_summary
#   model: ""
#   context_turns: 3  # 0-20

# Agent chat (main window only). Opens Claude Code / Codex (ai_tools.claude_code /
# ai_tools.codex) using your CLI login.
# Nothing is sent until you submit a chat message.
# agent_chat:
#   enabled: true
#   provider: claude  # claude or codex
#   context_turns: 3  # 0-20 completed commands, adjustable in the toolbar
#   blacklist: []    # Additional case-insensitive substrings; matching turns are omitted
#   auto_paste: true # Paste an agent's suggested command; never press Enter

# config_override_command runs a command whose stdout must be YAML, and merges
# that YAML over this file. Mappings are merged recursively; scalars and lists
# are replaced wholesale.
# It runs without a shell, so the command must be on PATH or an absolute path.
# The line is split like a POSIX shell, so on Windows write paths with forward
# slashes or in single quotes (a bare backslash escapes the next character).
#
# config_override_command: op read "op://development/astragal/config-yaml"
"##;

// ── Config tree ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub font: FontConfig,
    pub shell: ShellConfig,
    pub terminal: TerminalConfig,
    pub notifications: NotificationsConfig,
    pub window: WindowsConfig,
    pub hotkeys: HotkeyConfig,
    pub panes: PanesConfig,
    /// Passed as-is to xterm's theme. Overlaid key by key on top of the default theme.
    pub theme: BTreeMap<String, String>,
    pub ai_tools: AiToolsConfig,
    pub ai: AiConfig,
    pub tab_summary: TabSummaryConfig,
    pub command_suggest: CommandSuggestConfig,
    pub agent_chat: AgentChatConfig,
}

/// AI tool settings (Available AI Tools in Settings). Ask AI, tab summaries, command suggestions and
/// agent chat pick from the tools enabled here. API keys and CLI paths live only here.
///
/// All are enabled by default. Disabling them by default would stop features that used to work as
/// soon as the app is updated.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiToolsConfig {
    pub claude_code: CliToolConfig,
    pub codex: CliToolConfig,
    pub fm: FmToolConfig,
    pub anthropic: ApiToolConfig,
    pub openai: ApiToolConfig,
}

/// The Claude Code / Codex CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CliToolConfig {
    pub enabled: bool,
    /// Command to start (a path or a name). Empty means claude / codex
    pub command: String,
    /// Model used when a feature's model is empty. If this is empty too, each feature's built-in default
    pub model: String,
}

impl Default for CliToolConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            command: String::new(),
            model: String::new(),
        }
    }
}

/// `fm` (Foundation Models) has no model field because the model cannot be chosen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FmToolConfig {
    pub enabled: bool,
    pub command: String,
}

impl Default for FmToolConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            command: String::new(),
        }
    }
}

/// The Anthropic / OpenAI API.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiToolConfig {
    pub enabled: bool,
    /// Empty means the environment variable (`Config::api_key`)
    pub api_key: String,
    pub model: String,
}

impl Default for ApiToolConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            api_key: String::new(),
            model: String::new(),
        }
    }
}

/// Masked in Debug so that the API key does not show up in logs or panic messages.
impl std::fmt::Debug for ApiToolConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiToolConfig")
            .field("enabled", &self.enabled)
            .field("api_key", &if self.api_key.is_empty() { "" } else { "***" })
            .field("model", &self.model)
            .finish()
    }
}

/// A value written in the config. None if it is only whitespace.
fn non_empty(value: &str) -> Option<&str> {
    Some(value.trim()).filter(|value| !value.is_empty())
}

fn env_key(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
}

impl Config {
    /// Whether the tool is enabled in Available AI Tools.
    pub fn tool_enabled(&self, provider: TabSummaryProvider) -> bool {
        let tools = &self.ai_tools;
        match provider {
            TabSummaryProvider::ClaudeCode => tools.claude_code.enabled,
            TabSummaryProvider::Codex => tools.codex.enabled,
            TabSummaryProvider::Fm => tools.fm.enabled,
            TabSummaryProvider::Anthropic => tools.anthropic.enabled,
            TabSummaryProvider::OpenAi => tools.openai.enabled,
        }
    }

    /// Command a CLI tool starts. None if empty (the caller uses claude / codex / fm).
    pub fn tool_command(&self, provider: TabSummaryProvider) -> Option<String> {
        let tools = &self.ai_tools;
        let command = match provider {
            TabSummaryProvider::ClaudeCode => &tools.claude_code.command,
            TabSummaryProvider::Codex => &tools.codex.command,
            TabSummaryProvider::Fm => &tools.fm.command,
            TabSummaryProvider::Anthropic | TabSummaryProvider::OpenAi => return None,
        };
        non_empty(command).map(str::to_string)
    }

    /// The tool's default model. None if empty.
    pub fn tool_model(&self, provider: TabSummaryProvider) -> Option<&str> {
        let tools = &self.ai_tools;
        match provider {
            TabSummaryProvider::ClaudeCode => non_empty(&tools.claude_code.model),
            TabSummaryProvider::Codex => non_empty(&tools.codex.model),
            TabSummaryProvider::Anthropic => non_empty(&tools.anthropic.model),
            TabSummaryProvider::OpenAi => non_empty(&tools.openai.model),
            TabSummaryProvider::Fm => None,
        }
    }

    /// Key used by an API tool. From the tool's settings, or the environment variable if empty.
    pub fn api_key(&self, provider: TabSummaryProvider) -> Option<String> {
        let (configured, env) = match provider {
            TabSummaryProvider::Anthropic => (&self.ai_tools.anthropic.api_key, ANTHROPIC_API_KEY_ENV),
            TabSummaryProvider::OpenAi => (&self.ai_tools.openai.api_key, OPENAI_API_KEY_ENV),
            _ => return None,
        };
        non_empty(configured)
            .map(str::to_string)
            .or_else(|| env_key(env))
    }
}

/// Suggests the next command to type with the Down key (command_suggest.rs). Disabled by default.
///
/// It sends the latest completed commands and their output to the provider, so like tab_summary it
/// is OFF by default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CommandSuggestConfig {
    pub enabled: bool,
    pub provider: TabSummaryProvider,
    /// Empty means the tool's default model, and if that is empty too, the provider's default
    /// (`default_model` in tab_summary.rs)
    pub model: String,
    /// Number of completed commands to send (0-20)
    pub context_turns: usize,
}

impl Default for CommandSuggestConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: TabSummaryProvider::ClaudeCode,
            model: String::new(),
            context_turns: 3,
        }
    }
}


/// Main-window agent chat. Additional blacklist entries never replace built-ins.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentChatConfig {
    pub enabled: bool,
    pub provider: ChatProvider,
    pub context_turns: usize,
    pub blacklist: Vec<String>,
    pub auto_paste: bool,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatProvider {
    Claude,
    Codex,
}
impl Default for AgentChatConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: ChatProvider::Claude,
            context_turns: 3,
            blacklist: Vec::new(),
            auto_paste: true,
        }
    }
}

/// Where tab names and summaries are generated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TabSummaryProvider {
    /// The Claude Code CLI (`claude -p`). Meant to be used with a subscription
    ClaudeCode,
    /// The Codex CLI (`codex exec`). Meant to be used with a subscription
    Codex,
    /// macOS's on-device Foundation Models (`fm respond`)
    Fm,
    #[serde(rename = "openai")]
    OpenAi,
    Anthropic,
}

/// Where the summary is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabSummaryDisplay {
    /// A tooltip when the mouse is over the tab
    Tooltip,
    /// Two lines below the tab bar
    Bar,
}

/// Automatic tab names and summaries (tab_summary.rs). Disabled by default.
///
/// When enabled, the last lines of a tab that printed output are sent to the provider. Unlike Ask AI,
/// this sends the terminal's contents themselves, so it is OFF by default and the README states what
/// is sent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TabSummaryConfig {
    pub enabled: bool,
    pub provider: TabSummaryProvider,
    pub display: TabSummaryDisplay,
    /// Empty means the tool's default model, and if that is empty too, the provider's default
    /// (`default_model` in tab_summary.rs)
    pub model: String,
    pub interval_seconds: u64,
}

impl Default for TabSummaryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: TabSummaryProvider::ClaudeCode,
            display: TabSummaryDisplay::Tooltip,
            model: String::new(),
            interval_seconds: DEFAULT_TAB_SUMMARY_INTERVAL_SECS,
        }
    }
}

/// Command suggestions with Cmd+I (Ask AI). Disabled by default; it works only when `enabled: true` is
/// written.
///
/// Even when enabled, it never sends the terminal's contents on its own. It sends only the request
/// typed in the input field, the names of the OS and the shell, and the text that was selected when
/// the input field was opened (if there was a selection, the input field says so).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiConfig {
    pub enabled: bool,
    /// For anthropic, ai.rs calls the Messages API directly. Others are left to `tab_summary::ask_with`
    pub provider: TabSummaryProvider,
    /// Empty means the tool's default model, and if that is empty too, the provider's default
    /// (`DEFAULT_AI_MODEL` for anthropic, `default_model` in tab_summary.rs for the others)
    pub model: String,
    /// `output_config.effort`. Not sent when empty (for models that do not accept effort).
    /// Used only for anthropic
    pub effort: String,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: TabSummaryProvider::Anthropic,
            model: String::new(),
            effort: DEFAULT_AI_EFFORT.to_string(),
        }
    }
}

/// Dots on tabs and OS notifications for finished commands and bells (activity.rs / notify.rs).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotificationsConfig {
    pub mark_finished_commands: bool,
    pub mark_bells: bool,
    /// The shortest command worth an OS notification. 0 turns them off
    pub notify_long_command_seconds: u64,
    pub notify_bells: bool,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            mark_finished_commands: true,
            mark_bells: true,
            notify_long_command_seconds: DEFAULT_NOTIFY_SECS,
            notify_bells: true,
        }
    }
}

impl NotificationsConfig {
    /// Whether the start and end of commands matter, which takes the shell integration
    pub fn follows_commands(&self) -> bool {
        self.mark_finished_commands || self.notify_long_command_seconds > 0
    }
}

/// Where a new tab starts (`terminal.new_tab_directory`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewTabDirectory {
    Home,
    /// The directory of the tab it is opened from
    Current,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalConfig {
    /// Whether to close the tab when the shell exits. When false, the tab only notes that the shell
    /// exited and stays open (for when you want to copy the output).
    pub close_on_exit: bool,
    /// Whether to ask before closing a tab where a command is still running (foreground.rs) or
    /// whose agent chat is not idle. A tab at the shell's prompt closes without asking.
    pub confirm_close: bool,
    pub new_tab_directory: NewTabDirectory,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            close_on_exit: true,
            confirm_close: true,
            new_tab_directory: NewTabDirectory::Home,
        }
    }
}

/// Thresholds (logical points) for splitting a large terminal area into panes.
/// Each value exceeded adds one column (row).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PanesConfig {
    pub column_breakpoints: Vec<u32>,
    pub row_breakpoints: Vec<u32>,
}

/// Maximum number of breakpoints in each direction. Beyond 4 x 4 the panes are too narrow to be useful.
pub(crate) const MAX_PANE_BREAKPOINTS: usize = 3;

impl Default for PanesConfig {
    fn default() -> Self {
        Self {
            column_breakpoints: vec![1100],
            row_breakpoints: vec![800],
        }
    }
}

/// Settings applied without a restart (font, theme, pane splits). Passed as-is to the webview
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DisplayConfig {
    pub font: FontConfig,
    pub theme: BTreeMap<String, String>,
    pub panes: PanesConfig,
}

impl DisplayConfig {
    pub fn from_config(config: &Config) -> Self {
        Self {
            font: config.font.clone(),
            theme: config.theme.clone(),
            panes: config.panes.clone(),
        }
    }
}

/// Drops zeros and makes the list ascending, without duplicates and within the limit. Returns the
/// reason when it fixed something.
fn sanitize_breakpoints(name: &str, values: &mut Vec<u32>, warnings: &mut Vec<String>) {
    let mut fixed: Vec<u32> = values.iter().copied().filter(|&v| v > 0).collect();
    fixed.sort_unstable();
    fixed.dedup();
    fixed.truncate(MAX_PANE_BREAKPOINTS);
    if fixed != *values {
        warnings.push(format!(
            "panes.{name} must be up to {MAX_PANE_BREAKPOINTS} ascending numbers greater \
             than 0 (got {values:?}); using {fixed:?}"
        ));
        *values = fixed;
    }
}

/// Global hotkeys. An empty string or null means none is registered.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HotkeyConfig {
    pub window: Option<String>,
    pub small_window: Option<String>,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            window: Some("Control+Option+Command+A".to_string()),
            small_window: Some("Shift+Option+Command+A".to_string()),
        }
    }
}

impl HotkeyConfig {
    pub fn window(&self) -> Option<&str> {
        shortcut(&self.window)
    }

    pub fn small_window(&self) -> Option<&str> {
        shortcut(&self.small_window)
    }
}

fn shortcut(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FontConfig {
    pub family: String,
    pub size: f32,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: DEFAULT_FONT_FAMILY.to_string(),
            size: 13.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShellConfig {
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            command: None,
            // An app launched from the GUI gets a minimal environment, and unless the shell starts as a
            // login shell, the PATH from .zprofile (Homebrew etc.) is missing.
            // The default shell on Windows (PowerShell) has no -l, and passing it makes it fail to start.
            args: if cfg!(windows) {
                Vec::new()
            } else {
                vec!["-l".to_string()]
            },
            env: BTreeMap::new(),
        }
    }
}

impl ShellConfig {
    pub fn resolve_command(&self) -> PathBuf {
        if let Some(command) = self.command.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            return expand_tilde(command);
        }
        // $SHELL is ignored on Windows. When launched from inside Git for Windows / MSYS2 it holds an
        // MSYS path such as /usr/bin/bash, which ConPTY cannot start.
        if cfg!(windows) {
            return PathBuf::from(WINDOWS_DEFAULT_SHELL);
        }
        match std::env::var("SHELL") {
            Ok(shell) if !shell.trim().is_empty() => PathBuf::from(shell),
            _ => PathBuf::from("/bin/zsh"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowsConfig {
    pub main: WindowSpec,
    pub small: WindowSpec,
}

/// Held as Option to tell "not set" from the default. The defaults differ per window (main does
/// not hide / small hides), so Default cannot express them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowSpec {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub hide_on_blur: Option<bool>,
}

impl WindowSpec {
    fn sanitize(&mut self, label: &str, warnings: &mut Vec<String>) {
        for (name, value) in [("width", &mut self.width), ("height", &mut self.height)] {
            let Some(size) = *value else {
                continue;
            };
            if !(size.is_finite() && size > 0.0) {
                warnings.push(format!(
                    "window.{label}.{name} must be a positive number (got {size}); \
                     using the default"
                ));
                *value = None;
            }
        }
    }

    fn resolve(&self, defaults: ResolvedWindow) -> ResolvedWindow {
        ResolvedWindow {
            width: self.width.unwrap_or(defaults.width),
            height: self.height.unwrap_or(defaults.height),
            hide_on_blur: self.hide_on_blur.unwrap_or(defaults.hide_on_blur),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ResolvedWindow {
    pub width: f64,
    pub height: f64,
    pub hide_on_blur: bool,
}

impl Config {
    /// Resets unusable values to the defaults and returns the reasons.
    ///
    /// A size of 0, a negative value or NaN passed through as-is fails to create the window and
    /// takes setup down with it (= a config mistake keeps the app from starting). The font size is
    /// the same: 0 makes the fit calculation NaN and breaks rendering.
    pub(crate) fn sanitize(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        self.window.main.sanitize("main", &mut warnings);
        self.window.small.sanitize("small", &mut warnings);
        sanitize_breakpoints("column_breakpoints", &mut self.panes.column_breakpoints, &mut warnings);
        sanitize_breakpoints("row_breakpoints", &mut self.panes.row_breakpoints, &mut warnings);
        if !(self.font.size.is_finite() && self.font.size > 0.0) {
            warnings.push(format!(
                "font.size must be a positive number (got {}); using the default",
                self.font.size
            ));
            self.font.size = FontConfig::default().size;
        }
        if self.tab_summary.interval_seconds < MIN_TAB_SUMMARY_INTERVAL_SECS {
            warnings.push(format!(
                "tab_summary.interval_seconds must be at least {MIN_TAB_SUMMARY_INTERVAL_SECS} \
                 (got {}); using {MIN_TAB_SUMMARY_INTERVAL_SECS}",
                self.tab_summary.interval_seconds
            ));
            self.tab_summary.interval_seconds = MIN_TAB_SUMMARY_INTERVAL_SECS;
        }
        if self.notifications.notify_long_command_seconds > MAX_NOTIFY_SECS {
            warnings.push(format!(
                "notifications.notify_long_command_seconds must be at most {MAX_NOTIFY_SECS} \
                 (got {}); using {MAX_NOTIFY_SECS}",
                self.notifications.notify_long_command_seconds
            ));
            self.notifications.notify_long_command_seconds = MAX_NOTIFY_SECS;
        }
        warnings
    }

    pub fn main_window(&self) -> ResolvedWindow {
        self.window.main.resolve(MAIN_WINDOW_DEFAULT)
    }

    pub fn small_window(&self) -> ResolvedWindow {
        self.window.small.resolve(SMALL_WINDOW_DEFAULT)
    }
}

// ── Loading ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub config: Config,
    pub path: PathBuf,
    /// Why the config could not be read. Startup is not stopped; the frontend shows it as a warning.
    pub warning: Option<String>,
    /// Keys overridden by config_override_command (dot-separated leaves such as `font.size`).
    /// Used to make them read-only in the Settings window and to keep them from being written back to
    /// the local file on save
    pub override_keys: Vec<String>,
    /// The same keys as override_keys, held as per-level names instead of joined. Environment variable
    /// names and theme color names can contain dots, so this is used where a dot-separated string
    /// cannot tell the levels apart
    pub override_segments: Vec<Vec<String>>,
}

/// Loads the config. On failure it keeps starting with the defaults and puts the reason in warning
/// (a config mistake that makes the terminal impossible to open at all would be worse).
pub fn load() -> LoadedConfig {
    let path = config_path();
    match load_with_overrides(&path) {
        Ok((config, warning, override_segments)) => LoadedConfig {
            config,
            path,
            warning,
            override_keys: override_segments.iter().map(|segments| segments.join(".")).collect(),
            override_segments,
        },
        Err(warning) => LoadedConfig {
            config: Config::default(),
            path,
            warning: Some(warning),
            override_keys: Vec::new(),
            override_segments: Vec::new(),
        },
    }
}

#[cfg(test)]
fn load_from(path: &Path) -> Result<(Config, Option<String>), String> {
    load_with_overrides(path).map(|(config, warning, _)| (config, warning))
}

/// A list of keys expressed as per-level names (like `["shell", "env", "APP.MODE"]`)
type KeySegments = Vec<Vec<String>>;

/// Loads the config and also returns the warnings and the keys overridden by config_override_command.
fn load_with_overrides(path: &Path) -> Result<(Config, Option<String>, KeySegments), String> {
    let mut warnings: Vec<String> = ensure_config_file(path).err().into_iter().collect();

    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let local = parse_mapping(&text, &path.display().to_string())?;

    let mut merged = None;
    let mut override_keys = Vec::new();
    match override_command(&local) {
        Ok(Some(command)) => match fetch_override(&command) {
            Ok(overrides) => {
                // Keep the local side, to fall back to when the merged result is unusable.
                let mut doc = local.clone();
                merge_mapping(&mut doc, &overrides);
                merged = Some(doc);
                override_keys = leaf_segments(&overrides);
            }
            // Even if it cannot be fetched, start with the local config. Dropping it silently would
            // hide that "the override is not in effect", so it is kept as a warning.
            Err(e) => warnings.push(e),
        },
        Ok(None) => {}
        Err(e) => warnings.push(e),
    }

    let mut config = match merged {
        Some(doc) => match parse_config(doc, path) {
            Ok(config) => config,
            // Even if the merged result is broken, the local config is still good. Giving up here
            // would drop every setting to its default because of one value from the source.
            Err(e) => {
                warnings.push(format!("{e} (ignored the override)"));
                override_keys.clear();
                parse_config(local, path)?
            }
        },
        None => parse_config(local, path)?,
    };

    warnings.extend(config.sanitize());
    Ok((
        config,
        (!warnings.is_empty()).then(|| warnings.join("\n")),
        override_keys,
    ))
}

/// Lists the keys of the mapping's leaves (values that are not mappings), dot-separated.
/// `config_override_command` is not a setting, so it is not counted. Empty mappings override nothing,
/// so they are not counted.
pub(crate) fn leaf_paths(doc: &Mapping) -> Vec<String> {
    leaf_segments(doc)
        .iter()
        .map(|segments| segments.join("."))
        .collect()
}

/// Returns the same leaves as leaf_paths, as lists of per-level names
pub(crate) fn leaf_segments(doc: &Mapping) -> Vec<Vec<String>> {
    fn walk(map: &Mapping, prefix: &[String], out: &mut Vec<Vec<String>>) {
        for (key, value) in map {
            let Some(key) = key_text(key) else {
                continue;
            };
            if prefix.is_empty() && key == CONFIG_OVERRIDE_COMMAND_KEY {
                continue;
            }
            let mut path = prefix.to_vec();
            path.push(key);
            match value {
                Value::Mapping(child) => walk(child, &path, out),
                _ => out.push(path),
            }
        }
    }
    let mut out = Vec::new();
    walk(doc, &[], &mut out);
    out
}

/// Reads a YAML key as a string (number and boolean keys become strings too).
fn key_text(key: &Value) -> Option<String> {
    match key {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(crate) fn parse_config(mut doc: Mapping, path: &Path) -> Result<Config, String> {
    // Already applied, so drop it (even if the fetched YAML has one, it is not fetched recursively).
    doc.remove(CONFIG_OVERRIDE_COMMAND_KEY);
    serde_yaml::from_value::<Config>(Value::Mapping(doc))
        .map_err(|e| format!("Invalid config in {}: {e}", path.display()))
}

pub(crate) fn fetch_override(command: &str) -> Result<Mapping, String> {
    let yaml = run_override_command(command, OVERRIDE_COMMAND_TIMEOUT)?;
    parse_mapping(&yaml, &format!("{CONFIG_OVERRIDE_COMMAND_KEY}: {command}"))
}

pub fn config_dir() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    home.join(".config").join("astragal")
}

/// Path of the config file to read. Prefers config.yaml, then config.yml, and if neither exists
/// returns config.yaml (to be created).
pub fn config_path() -> PathBuf {
    if let Some(path) = std::env::var_os(CONFIG_PATH_ENV) {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return path;
        }
    }
    let dir = config_dir();
    let yaml = dir.join("config.yaml");
    if yaml.exists() {
        return yaml;
    }
    let yml = dir.join("config.yml");
    if yml.exists() {
        return yml;
    }
    yaml
}

/// Writes the template if there is no config file. Its contents are all comments, so reading it back
/// still gives the defaults.
fn ensure_config_file(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
    }
    std::fs::write(path, CONFIG_TEMPLATE)
        .map_err(|e| format!("Failed to create {}: {e}", path.display()))
}

pub(crate) fn parse_mapping(text: &str, source: &str) -> Result<Mapping, String> {
    let value: Value = serde_yaml::from_str(text)
        .map_err(|e| format!("Failed to parse YAML from {source}: {e}"))?;
    match value {
        // A file of only comments / an empty file is treated as "overrides nothing".
        Value::Null => Ok(Mapping::new()),
        Value::Mapping(mapping) => Ok(mapping),
        _ => Err(format!("{source} is not a YAML mapping")),
    }
}

pub(crate) fn override_command(doc: &Mapping) -> Result<Option<String>, String> {
    let Some(value) = doc.get(CONFIG_OVERRIDE_COMMAND_KEY) else {
        return Ok(None);
    };
    let command = value
        .as_str()
        .map(str::trim)
        .ok_or_else(|| format!("{CONFIG_OVERRIDE_COMMAND_KEY} must be a string"))?;
    if command.is_empty() {
        return Err(format!("{CONFIG_OVERRIDE_COMMAND_KEY} is empty"));
    }
    Ok(Some(command.to_string()))
}

/// Mappings are merged recursively; scalars and lists are replaced whole
/// (lists are not merged per element, because there is no way to decide what "the same item" is).
pub(crate) fn merge_mapping(base: &mut Mapping, overrides: &Mapping) {
    for (key, over_value) in overrides {
        match (base.get_mut(key), over_value) {
            (Some(Value::Mapping(base_map)), Value::Mapping(over_map)) => {
                merge_mapping(base_map, over_map);
            }
            _ => {
                base.insert(key.clone(), over_value.clone());
            }
        }
    }
}

fn run_override_command(command: &str, timeout: Duration) -> Result<String, String> {
    let argv = shlex::split(command).ok_or_else(|| {
        format!("Failed to parse {CONFIG_OVERRIDE_COMMAND_KEY} (unbalanced quotes?): {command}")
    })?;
    let Some((program, args)) = argv.split_first() else {
        return Err(format!("{CONFIG_OVERRIDE_COMMAND_KEY} is empty"));
    };

    let mut child = Command::new(program)
        .args(args)
        // A GUI app launched from Finder / the Dock has a minimal PATH that cannot find Homebrew's op
        // and the like, so the usual paths are added.
        .env("PATH", supplemented_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to run {CONFIG_OVERRIDE_COMMAND_KEY}: {command}: {e}"))?;

    // Start reading before waiting, so that the child does not block on a full pipe.
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = stdout_tx.send(read_all(&mut stdout_pipe));
    });
    std::thread::spawn(move || {
        let _ = stderr_tx.send(read_all(&mut stderr_pipe));
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    // Leaving a child that hung waiting for authentication would add one per restart.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "{CONFIG_OVERRIDE_COMMAND_KEY} timed out ({}s): {command} \
                         (it may be waiting on a 1Password or other auth prompt)",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("Failed to wait for {command}: {e}")),
        }
    };

    // Reading to the end is also waited for within the deadline. If the child exits first and leaves a
    // grandchild that inherited stdout, try_wait returns but the pipe stays open, and waiting the wrong
    // way never returns.
    let Ok(stdout) = stdout_rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    else {
        return Err(format!(
            "{CONFIG_OVERRIDE_COMMAND_KEY} timed out ({}s) while reading its output: {command} \
             (a process it started may still be holding the pipe open)",
            timeout.as_secs()
        ));
    };
    // stderr only goes into the error message, so lossy is fine.
    let stderr = String::from_utf8_lossy(
        &stderr_rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_default(),
    )
    .into_owned();

    if !status.success() {
        return Err(format!(
            "{CONFIG_OVERRIDE_COMMAND_KEY} exited with an error (code={:?}): {command}\nstderr: {}",
            status.code(),
            stderr.trim()
        ));
    }
    // Converting lossily would let broken bytes pass as YAML as U+FFFD, putting garbled values into
    // the config. Output that cannot be read is rejected.
    let stdout = String::from_utf8(stdout).map_err(|_| {
        format!("{CONFIG_OVERRIDE_COMMAND_KEY} produced output that is not valid UTF-8: {command}")
    })?;
    if stdout.trim().is_empty() {
        return Err(format!(
            "{CONFIG_OVERRIDE_COMMAND_KEY} produced no output: {command}"
        ));
    }
    Ok(stdout)
}

fn read_all<R: Read>(pipe: &mut Option<R>) -> Vec<u8> {
    let mut buffer = Vec::new();
    if let Some(pipe) = pipe.as_mut() {
        let _ = pipe.read_to_end(&mut buffer);
    }
    buffer
}

pub fn supplemented_path() -> String {
    supplement_path(&std::env::var("PATH").unwrap_or_default())
}

/// Adds Homebrew's usual paths to the PATH of a macOS GUI app. Does nothing on Windows, where the PATH
/// separator is `;` and GUI apps inherit the user's PATH anyway.
fn supplement_path(base: &str) -> String {
    if cfg!(windows) {
        return base.to_string();
    }
    let mut path = base.to_string();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin"] {
        if base.split(':').any(|entry| entry == extra) {
            continue;
        }
        if !path.is_empty() {
            path.push(':');
        }
        path.push_str(extra);
    }
    path
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if path == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn mapping(yaml: &str) -> Mapping {
        parse_mapping(yaml, "test").expect("should parse")
    }

    fn child<'a>(map: &'a Mapping, key: &str) -> &'a Mapping {
        map.get(key)
            .and_then(Value::as_mapping)
            .unwrap_or_else(|| panic!("{key} should be a mapping"))
    }

    #[test]
    fn merge_is_recursive_for_mappings() {
        // Arrange
        let mut base = mapping("font:\n  family: Menlo\n  size: 13\nshell:\n  args: ['-l']\n");
        let overrides = mapping("font:\n  size: 20\n");

        // Act
        merge_mapping(&mut base, &overrides);

        // Assert
        let font = child(&base, "font");
        assert_eq!(font.get("family").and_then(Value::as_str), Some("Menlo"));
        assert_eq!(font.get("size").and_then(Value::as_i64), Some(20));
        assert!(base.contains_key("shell"));
    }

    #[test]
    fn merge_replaces_lists_wholesale() {
        // Arrange
        let mut base = mapping("shell:\n  args: ['-l', '-i']\n");
        let overrides = mapping("shell:\n  args: ['-c', 'true']\n");

        // Act
        merge_mapping(&mut base, &overrides);

        // Assert
        let args = child(&base, "shell")
            .get("args")
            .and_then(Value::as_sequence)
            .expect("args should be a list");
        assert_eq!(args.len(), 2);
        assert_eq!(args[0].as_str(), Some("-c"));
    }

    #[test]
    fn empty_document_is_an_empty_mapping() {
        // Arrange
        let text = "# comments only\n";

        // Act
        let parsed = parse_mapping(text, "test").expect("should parse");

        // Assert
        assert!(parsed.is_empty());
    }

    #[test]
    fn non_mapping_document_is_rejected() {
        // Arrange
        let text = "- a\n- b\n";

        // Act
        let parsed = parse_mapping(text, "test");

        // Assert
        assert!(parsed.unwrap_err().contains("not a YAML mapping"));
    }

    #[test]
    fn partial_config_keeps_defaults() {
        // Arrange
        let doc = mapping("font:\n  size: 18\n");

        // Act
        let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Assert
        assert_eq!(config.font.size, 18.0);
        assert_eq!(config.font.family, DEFAULT_FONT_FAMILY);
        // -l is not passed to the default shell on Windows (PowerShell)
        let expected_args: Vec<String> = if cfg!(windows) {
            Vec::new()
        } else {
            vec!["-l".to_string()]
        };
        assert_eq!(config.shell.args, expected_args);
    }

    #[test]
    fn tabs_close_on_exit_unless_turned_off() {
        // Arrange
        let default_doc = mapping("font:\n  size: 18\n");
        let doc = mapping("terminal:\n  close_on_exit: false\n");

        // Act
        let default_config: Config =
            serde_yaml::from_value(Value::Mapping(default_doc)).expect("should parse");
        let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Assert
        assert!(default_config.terminal.close_on_exit);
        assert!(!config.terminal.close_on_exit);
    }

    #[test]
    fn closing_a_busy_tab_asks_unless_turned_off() {
        let parse = |text: &str| -> Config {
            serde_yaml::from_value(Value::Mapping(mapping(text))).expect("should parse")
        };
        assert!(parse("terminal:\n  close_on_exit: false\n").terminal.confirm_close);
        assert!(!parse("terminal:\n  confirm_close: false\n").terminal.confirm_close);
        assert_eq!(parse("terminal: {}\n").terminal.new_tab_directory, NewTabDirectory::Home);
        assert_eq!(
            parse("terminal:\n  new_tab_directory: current\n").terminal.new_tab_directory,
            NewTabDirectory::Current
        );
    }

    #[test]
    fn tab_summary_is_off_unless_turned_on() {
        // Arrange
        let doc = mapping(
            "tab_summary:\n  enabled: true\n  provider: openai\n  display: bar\n",
        );

        // Act
        let default_config = Config::default();
        let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Assert
        assert!(!default_config.tab_summary.enabled);
        assert_eq!(
            default_config.tab_summary.provider,
            TabSummaryProvider::ClaudeCode
        );
        assert_eq!(
            default_config.tab_summary.display,
            TabSummaryDisplay::Tooltip
        );
        assert!(config.tab_summary.enabled);
        assert_eq!(config.tab_summary.provider, TabSummaryProvider::OpenAi);
        assert_eq!(config.tab_summary.display, TabSummaryDisplay::Bar);
    }

    #[test]
    fn tab_summary_provider_names_parse() {
        for (name, provider) in [
            ("claude-code", TabSummaryProvider::ClaudeCode),
            ("codex", TabSummaryProvider::Codex),
            ("fm", TabSummaryProvider::Fm),
            ("openai", TabSummaryProvider::OpenAi),
            ("anthropic", TabSummaryProvider::Anthropic),
        ] {
            // Act
            let doc = mapping(&format!("tab_summary:\n  provider: {name}\n"));
            let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

            // Assert
            assert_eq!(config.tab_summary.provider, provider, "{name}");
        }
    }

    #[test]
    fn default_pane_breakpoints_split_once_each_way() {
        // Arrange
        let doc = mapping("font:\n  size: 18\n");

        // Act
        let mut config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");
        let warnings = config.sanitize();

        // Assert
        assert_eq!(config.panes.column_breakpoints, vec![1100]);
        assert_eq!(config.panes.row_breakpoints, vec![800]);
        assert!(warnings.is_empty());
    }

    #[test]
    fn valid_pane_breakpoints_are_kept_as_written() {
        // Arrange
        let doc = mapping("panes:\n  column_breakpoints: [1200, 2400, 3600]\n  row_breakpoints: []\n");
        let mut config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act
        let warnings = config.sanitize();

        // Assert
        assert_eq!(config.panes.column_breakpoints, vec![1200, 2400, 3600]);
        assert!(config.panes.row_breakpoints.is_empty());
        assert!(warnings.is_empty());
    }

    #[test]
    fn unusable_pane_breakpoints_are_fixed_with_a_warning() {
        // Arrange
        let doc = mapping("panes:\n  column_breakpoints: [3000, 0, 1000, 1000, 2000, 4000]\n");
        let mut config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act
        let warnings = config.sanitize();

        // Assert
        assert_eq!(config.panes.column_breakpoints, vec![1000, 2000, 3000]);
        assert_eq!(config.panes.row_breakpoints, vec![800]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("panes.column_breakpoints"));
    }

    #[test]
    fn notifications_are_on_by_default_and_can_be_turned_off_one_by_one() {
        let parse = |yaml: &str| -> Config { serde_yaml::from_str(yaml).unwrap() };
        let default_config = parse("terminal: {}\n").notifications;
        assert!(default_config.mark_finished_commands && default_config.mark_bells);
        assert!(default_config.notify_bells);
        assert_eq!(default_config.notify_long_command_seconds, 20);

        let marks_only = parse("notifications:\n  notify_long_command_seconds: 0\n").notifications;
        assert!(marks_only.follows_commands());
        let off = parse(
            "notifications:\n  notify_long_command_seconds: 0\n  mark_finished_commands: false\n",
        )
        .notifications;
        assert!(!off.follows_commands());
        assert!(off.mark_bells && off.notify_bells);
    }

    #[test]
    fn a_threshold_beyond_a_day_is_lowered_with_a_warning() {
        let parse = |yaml: &str| -> Config { serde_yaml::from_str(yaml).unwrap() };
        let mut config = parse("notifications:\n  notify_long_command_seconds: 100000\n");
        let warnings = config.sanitize();
        assert_eq!(config.notifications.notify_long_command_seconds, MAX_NOTIFY_SECS);
        assert!(warnings.iter().any(|w| w.contains("notify_long_command_seconds")));
    }

    #[test]
    fn too_short_tab_summary_interval_is_raised() {
        // Arrange
        let doc = mapping("tab_summary:\n  interval_seconds: 1\n");
        let mut config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act
        let warnings = config.sanitize();

        // Assert
        assert_eq!(
            config.tab_summary.interval_seconds,
            MIN_TAB_SUMMARY_INTERVAL_SECS
        );
        assert!(warnings.iter().any(|w| w.contains("interval_seconds")));
    }

    #[test]
    fn ai_is_off_unless_turned_on() {
        // Arrange
        let default_doc = mapping("font:\n  size: 18\n");
        let doc = mapping("ai:\n  enabled: true\n");

        // Act
        let default_config: Config =
            serde_yaml::from_value(Value::Mapping(default_doc)).expect("should parse");
        let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Assert
        assert!(!default_config.ai.enabled);
        assert!(config.ai.enabled);
        assert_eq!(config.ai.provider, TabSummaryProvider::Anthropic);
        assert_eq!(config.ai.model, "");
        assert_eq!(config.ai.effort, DEFAULT_AI_EFFORT);
    }

    #[test]
    fn empty_ai_model_is_kept_without_a_warning() {
        // Arrange
        let mut config: Config =
            serde_yaml::from_value(Value::Mapping(mapping("ai:\n  model: \"\"\n")))
                .expect("should parse");

        // Act
        let warnings = config.sanitize();

        // Assert
        assert_eq!(config.ai.model, "");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn tools_are_on_by_default() {
        // Act
        let config = Config::default();

        // Assert
        for provider in [
            TabSummaryProvider::ClaudeCode,
            TabSummaryProvider::Codex,
            TabSummaryProvider::Fm,
            TabSummaryProvider::Anthropic,
            TabSummaryProvider::OpenAi,
        ] {
            assert!(config.tool_enabled(provider), "{provider:?}");
        }
    }

    #[test]
    fn api_keys_are_read_from_their_own_tool() {
        // Arrange
        let doc = mapping("ai_tools:\n  anthropic:\n    api_key: sk-ant\n");
        let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act
        let anthropic = config.api_key(TabSummaryProvider::Anthropic);
        let openai = config.api_key(TabSummaryProvider::OpenAi);

        // Assert
        assert_eq!(anthropic.as_deref(), Some("sk-ant"));
        // OPENAI_API_KEY may be set on the machine running the tests, so only the leak is asserted
        assert_ne!(openai.as_deref(), Some("sk-ant"));
        assert_eq!(config.api_key(TabSummaryProvider::Codex), None);
    }

    #[test]
    fn api_keys_are_masked_in_debug_output() {
        // Arrange
        let doc = mapping("ai_tools:\n  openai:\n    api_key: sk-secret-value\n");
        let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act
        let debug = format!("{config:?}");

        // Assert
        assert!(!debug.contains("sk-secret-value"), "{debug}");
    }

    #[test]
    fn tool_command_is_trimmed_and_only_for_cli_tools() {
        // Arrange
        let doc = mapping("ai_tools:\n  codex:\n    command: \" /opt/codex \"\n");
        let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act / Assert
        assert_eq!(
            config.tool_command(TabSummaryProvider::Codex).as_deref(),
            Some("/opt/codex")
        );
        assert_eq!(config.tool_command(TabSummaryProvider::ClaudeCode), None);
        assert_eq!(config.tool_command(TabSummaryProvider::OpenAi), None);
    }

    #[test]
    fn removed_keys_are_rejected() {
        for yaml in [
            "ai:\n  api_key: sk\n",
            "tab_summary:\n  api_key: sk\n",
            "tab_summary:\n  command: claude\n",
            "command_suggest:\n  command: claude\n",
        ] {
            // Act
            let result: Result<Config, _> = serde_yaml::from_value(Value::Mapping(mapping(yaml)));

            // Assert
            assert!(result.is_err(), "{yaml}");
        }
    }

    #[test]
    fn unknown_key_is_rejected() {
        // Arrange
        let doc = mapping("fnot:\n  size: 18\n");

        // Act
        let parsed = serde_yaml::from_value::<Config>(Value::Mapping(doc));

        // Assert
        assert!(parsed.is_err());
    }

    #[test]
    fn window_defaults_differ_per_window() {
        // Arrange
        let doc = mapping("window:\n  small:\n    width: 600\n");
        let config: Config = serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act
        let main = config.main_window();
        let small = config.small_window();

        // Assert
        assert!(!main.hide_on_blur);
        assert!(small.hide_on_blur);
        assert_eq!(small.width, 600.0);
        assert_eq!(small.height, SMALL_WINDOW_DEFAULT.height);
    }

    #[test]
    fn shell_command_falls_back_when_unset() {
        // Arrange
        let config = ShellConfig {
            command: Some("  ".to_string()),
            ..ShellConfig::default()
        };

        // Act
        let resolved = config.resolve_command();

        // Assert
        let expected = if cfg!(windows) {
            WINDOWS_DEFAULT_SHELL.to_string()
        } else {
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string())
        };
        assert_eq!(resolved, PathBuf::from(expected));
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn override_command_output_is_merged_over_the_file() {
        // Arrange
        let mut base = mapping("font:\n  family: Menlo\n  size: 13\n");
        let command = r#"/bin/echo {"font": {"size": 20}}"#;

        // Act
        let overrides = fetch_override(command).expect("should fetch");
        merge_mapping(&mut base, &overrides);

        // Assert
        let font = child(&base, "font");
        assert_eq!(font.get("size").and_then(Value::as_i64), Some(20));
        assert_eq!(font.get("family").and_then(Value::as_str), Some("Menlo"));
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn override_command_with_no_output_is_rejected() {
        // Arrange
        let command = "/usr/bin/true";

        // Act
        let result = run_override_command(command, Duration::from_secs(10));

        // Assert
        assert!(result.unwrap_err().contains("produced no output"));
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn override_command_times_out() {
        // Arrange
        let command = "/bin/sleep 30";

        // Act
        let result = run_override_command(command, Duration::from_millis(100));

        // Assert
        assert!(result.unwrap_err().contains("timed out"));
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn non_utf8_override_output_is_rejected() {
        // Arrange
        let command = r"/usr/bin/printf 'font: \377'";

        // Act
        let result = run_override_command(command, Duration::from_secs(10));

        // Assert
        assert!(result.unwrap_err().contains("not valid UTF-8"));
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn override_command_times_out_while_reading_output() {
        // Arrange
        // The parent exits at once, but a grandchild that inherited stdout stays and holds the pipe.
        let command = "/bin/sh -c 'sleep 30 & exit 0'";

        // Act
        let result = run_override_command(command, Duration::from_millis(200));

        // Assert
        assert!(
            result.unwrap_err().contains("while reading its output"),
            "should not block on the inherited pipe"
        );
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn override_command_failure_reports_stderr() {
        // Arrange
        let command = "/bin/sh -c 'echo boom >&2; exit 3'";

        // Act
        let result = run_override_command(command, Duration::from_secs(10));

        // Assert
        let error = result.unwrap_err();
        assert!(error.contains("code=Some(3)"));
        assert!(error.contains("boom"));
    }

    #[test]
    fn unbalanced_quotes_are_reported() {
        // Arrange
        let command = "op read \"op://unclosed";

        // Act
        let result = run_override_command(command, Duration::from_secs(10));

        // Assert
        assert!(result.unwrap_err().contains("unbalanced quotes"));
    }

    /// Temporary directory for tests (a different name for each test).
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("astragal-test-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("should create temp dir");
        dir
    }

    #[test]
    fn missing_config_file_is_created_from_the_template() {
        // Arrange
        let path = temp_dir("template").join("config.yaml");

        // Act
        let (config, warning) = load_from(&path).expect("should load");

        // Assert
        assert!(path.exists());
        assert!(warning.is_none());
        assert_eq!(config.font.family, DEFAULT_FONT_FAMILY);
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn override_command_result_is_applied_to_the_file() {
        // Arrange
        let path = temp_dir("override").join("config.yaml");
        std::fs::write(
            &path,
            "font:\n  size: 13\n  family: Menlo\n\
             config_override_command: '/bin/echo {\"font\": {\"size\": 22}}'\n",
        )
        .expect("should write config");

        // Act
        let (config, warning) = load_from(&path).expect("should load");

        // Assert
        assert_eq!(config.font.size, 22.0);
        assert_eq!(config.font.family, "Menlo");
        assert!(warning.is_none(), "unexpected warning: {warning:?}");
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn overridden_keys_are_recorded_as_dotted_leaves() {
        // Arrange
        let path = temp_dir("override-keys").join("config.yaml");
        std::fs::write(
            &path,
            "config_override_command: \
             '/bin/echo {\"ai\": {\"model\": \"m\"}, \"font\": {\"size\": 20}}'\n",
        )
        .expect("should write config");

        // Act
        let (_, warning, keys) = load_with_overrides(&path).expect("should load");

        // Assert
        assert!(warning.is_none(), "unexpected warning: {warning:?}");
        assert_eq!(
            keys,
            vec![
                vec!["ai".to_string(), "model".to_string()],
                vec!["font".to_string(), "size".to_string()]
            ]
        );
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn invalid_override_value_keeps_the_local_config() {
        // Arrange
        let path = temp_dir("override-invalid").join("config.yaml");
        std::fs::write(
            &path,
            "font:\n  size: 15\n  family: Menlo\n\
             config_override_command: '/bin/echo {\"font\": {\"size\": \"nope\"}}'\n",
        )
        .expect("should write config");

        // Act
        let (config, warning) = load_from(&path).expect("should load");

        // Assert
        assert_eq!(config.font.size, 15.0);
        assert_eq!(config.font.family, "Menlo");
        assert!(warning.expect("should warn").contains("ignored the override"));
    }

    // Uses Unix commands in /bin (not run on Windows CI)
    #[cfg(unix)]
    #[test]
    fn failing_override_command_keeps_the_local_config() {
        // Arrange
        let path = temp_dir("override-fails").join("config.yaml");
        std::fs::write(
            &path,
            "font:\n  size: 17\nconfig_override_command: /usr/bin/false\n",
        )
        .expect("should write config");

        // Act
        let (config, warning) = load_from(&path).expect("should load");

        // Assert
        assert_eq!(config.font.size, 17.0);
        assert!(warning.expect("should warn").contains("exited with an error"));
    }

    #[test]
    fn unusable_sizes_fall_back_with_a_warning() {
        // Arrange
        let doc = mapping("window:\n  small:\n    width: 0\n    height: -1\nfont:\n  size: 0\n");
        let mut config: Config =
            serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act
        let warnings = config.sanitize();

        // Assert
        assert_eq!(config.small_window().width, SMALL_WINDOW_DEFAULT.width);
        assert_eq!(config.small_window().height, SMALL_WINDOW_DEFAULT.height);
        assert_eq!(config.font.size, FontConfig::default().size);
        assert_eq!(warnings.len(), 3, "{warnings:?}");
    }

    #[test]
    fn usable_sizes_are_kept() {
        // Arrange
        let doc = mapping("window:\n  small:\n    width: 640\n");
        let mut config: Config =
            serde_yaml::from_value(Value::Mapping(doc)).expect("should parse");

        // Act
        let warnings = config.sanitize();

        // Assert
        assert_eq!(config.small_window().width, 640.0);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    // PATH is not supplemented on Windows (see the description of supplement_path)
    #[cfg(unix)]
    #[test]
    fn path_is_supplemented_without_duplicates() {
        // Arrange
        let base = "/usr/bin:/opt/homebrew/bin";

        // Act
        let supplemented = supplement_path(base);

        // Assert
        assert_eq!(supplemented, "/usr/bin:/opt/homebrew/bin:/usr/local/bin");
    }
}
