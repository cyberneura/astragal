//! `~/.config/astragal/config.yaml` の読み込み。
//!
//! `config_override_command:` が書かれていれば、その行を argv に分解して実行し、
//! 標準出力の YAML を設定ツリーへ再帰マージする (queryfolio と同じ機構)。
//! 1Password 等から設定を引くための口で、シェルを介さずに実行する。

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const CONFIG_OVERRIDE_COMMAND_KEY: &str = "config_override_command";

/// config_override_command の実行タイムアウト。
/// 1Password の認証待ちで無限ハングするとアプリが永久に起動しないため必須。
const OVERRIDE_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// 設定ファイルの場所を差し替える環境変数 (開発・検証用)。
const CONFIG_PATH_ENV: &str = "ASTRAGAL_CONFIG";

/// Nerd Font には CJK グリフが無いため、フォールバックに CJK フォントを置く。
/// Menlo / Hiragino Sans は macOS、Cascadia Mono / Consolas / MS Gothic は Windows 用。
/// 無いフォントは飛ばされるので、両方を 1 本の列に並べている。
const DEFAULT_FONT_FAMILY: &str = "'RobotoMono Nerd Font', 'Roboto Mono', Menlo, \
     'Cascadia Mono', Consolas, 'Hiragino Sans', 'MS Gothic', monospace";

/// Windows で shell.command を書かなかった時に起動するシェル。Windows 10 / 11 に
/// 必ず入っている Windows PowerShell にする (PowerShell 7 の pwsh.exe は別途
/// インストールが要る)。
const WINDOWS_DEFAULT_SHELL: &str = "powershell.exe";

/// Ask AI の既定モデル。短い 1 行を返すだけなので effort は low にして待ち時間を詰める。
/// 速さを優先したければ `ai.model: claude-haiku-4-5` と `ai.effort: ""` を書く。
pub(crate) const DEFAULT_AI_MODEL: &str = "claude-opus-5";
const DEFAULT_AI_EFFORT: &str = "low";
/// `ai_tools.anthropic.api_key` が空の時に読む環境変数。
const ANTHROPIC_API_KEY_ENV: &str = "ANTHROPIC_API_KEY";
/// `ai_tools.openai.api_key` が空の時に読む環境変数。
const OPENAI_API_KEY_ENV: &str = "OPENAI_API_KEY";
/// タブ名と要約を作り直す最短の間隔の既定値 (秒)。CLI の provider は 1 回に数秒〜数十秒
/// かかり、サブスクリプションの利用枠も食うので、出力が続くタブでも詰めすぎない。
const DEFAULT_TAB_SUMMARY_INTERVAL_SECS: u64 = 120;
/// 間隔の下限 (秒)。0 や 1 を書かれて出力のたびに CLI が起動するのを防ぐ。
pub(crate) const MIN_TAB_SUMMARY_INTERVAL_SECS: u64 = 15;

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
#   # either way, so a shell that fails to start stays readable.
#   close_on_exit: true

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

// ── 設定ツリー ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub font: FontConfig,
    pub shell: ShellConfig,
    pub terminal: TerminalConfig,
    pub window: WindowsConfig,
    pub hotkeys: HotkeyConfig,
    pub panes: PanesConfig,
    /// xterm の theme にそのまま渡す。既定テーマの上にキー単位で被せる。
    pub theme: BTreeMap<String, String>,
    pub ai_tools: AiToolsConfig,
    pub ai: AiConfig,
    pub tab_summary: TabSummaryConfig,
    pub command_suggest: CommandSuggestConfig,
    pub agent_chat: AgentChatConfig,
}

/// AI ツールの設定 (Settings の Available AI Tools)。Ask AI・タブ要約・コマンド提案・
/// Agent chat は、ここで有効なツールから選ぶ。API キーと CLI のパスはここだけに置く。
///
/// 既定はすべて有効。既定を無効にすると、更新した時点で今まで動いていた機能が止まる。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiToolsConfig {
    pub claude_code: CliToolConfig,
    pub codex: CliToolConfig,
    pub fm: FmToolConfig,
    pub anthropic: ApiToolConfig,
    pub openai: ApiToolConfig,
}

/// Claude Code / Codex の CLI。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CliToolConfig {
    pub enabled: bool,
    /// 起動するコマンド (パスか名前)。空なら claude / codex
    pub command: String,
    /// 機能の model が空の時に使うモデル。これも空なら機能ごとの組み込みの既定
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

/// `fm` (Foundation Models) はモデルを選べないので model を持たない。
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

/// Anthropic / OpenAI の API。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiToolConfig {
    pub enabled: bool,
    /// 空なら環境変数 (`Config::api_key`)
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

/// API キーをログやパニックのメッセージに出さないよう、Debug では伏せる。
impl std::fmt::Debug for ApiToolConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiToolConfig")
            .field("enabled", &self.enabled)
            .field("api_key", &if self.api_key.is_empty() { "" } else { "***" })
            .field("model", &self.model)
            .finish()
    }
}

/// 設定に書いた値。空白だけなら None。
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
    /// Available AI Tools で有効か。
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

    /// CLI のツールで起動するコマンド。空なら None (呼び出し側が claude / codex / fm を使う)。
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

    /// ツールの既定モデル。空なら None。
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

    /// API のツールで使うキー。ツールの設定、空なら環境変数。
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

/// ↓ キーで次に打つコマンドを提案する (command_suggest.rs)。既定は無効。
///
/// 直近の完了したコマンドと出力を provider へ送るので、tab_summary と同じく既定は OFF。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CommandSuggestConfig {
    pub enabled: bool,
    pub provider: TabSummaryProvider,
    /// 空ならツールの既定モデル、それも空なら provider ごとの既定 (tab_summary.rs の `default_model`)
    pub model: String,
    /// 送る完了したコマンドの数 (0-20)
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

/// タブ名と要約の生成元。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TabSummaryProvider {
    /// Claude Code の CLI (`claude -p`)。サブスクリプションで使う想定
    ClaudeCode,
    /// Codex の CLI (`codex exec`)。サブスクリプションで使う想定
    Codex,
    /// macOS のオンデバイス Foundation Models (`fm respond`)
    Fm,
    #[serde(rename = "openai")]
    OpenAi,
    Anthropic,
}

/// 要約を出す場所。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabSummaryDisplay {
    /// タブにマウスを載せた時のツールチップ
    Tooltip,
    /// タブバーの下の 2 行
    Bar,
}

/// タブ名と要約の自動生成 (tab_summary.rs)。既定は無効。
///
/// 有効にすると、出力のあったタブの末尾の行を provider へ送る。Ask AI と違って
/// ターミナルの中身そのものを送る機能なので、既定は OFF にして README に送る範囲を書く。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TabSummaryConfig {
    pub enabled: bool,
    pub provider: TabSummaryProvider,
    pub display: TabSummaryDisplay,
    /// 空ならツールの既定モデル、それも空なら provider ごとの既定 (tab_summary.rs の `default_model`)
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

/// Cmd+I のコマンド提案 (Ask AI)。既定は無効で、`enabled: true` を書いた時だけ動く。
///
/// 有効にしても、ターミナルの内容を勝手に送ることはしない。送るのは入力欄に書いた依頼と
/// OS・シェルの名前、それに入力欄を開いた時に選択していたテキストだけ (選択していれば
/// 入力欄にその旨を出す)。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiConfig {
    pub enabled: bool,
    /// anthropic は ai.rs が Messages API を直接呼ぶ。それ以外は `tab_summary::ask_with` に任せる
    pub provider: TabSummaryProvider,
    /// 空ならツールの既定モデル、それも空なら provider ごとの既定 (anthropic は
    /// `DEFAULT_AI_MODEL`、他は tab_summary.rs の `default_model`)
    pub model: String,
    /// `output_config.effort`。空文字なら送らない (effort を受け付けないモデル用)。
    /// anthropic の時だけ使う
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalConfig {
    /// シェルが終了した時にタブを閉じるか。false にすると、終了した旨だけ書いて
    /// タブを残す (出力をコピーしたい時のため)。
    pub close_on_exit: bool,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            close_on_exit: true,
        }
    }
}

/// ターミナル領域が大きい時にペインへ分割する境目 (論理ポイント)。
/// 値を超えるごとに列 (行) が 1 つ増える。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PanesConfig {
    pub column_breakpoints: Vec<u32>,
    pub row_breakpoints: Vec<u32>,
}

/// 縦横それぞれのブレークポイントの上限。4 x 4 を超えるとペインが狭すぎて使い物にならない。
pub(crate) const MAX_PANE_BREAKPOINTS: usize = 3;

impl Default for PanesConfig {
    fn default() -> Self {
        Self {
            column_breakpoints: vec![1100],
            row_breakpoints: vec![800],
        }
    }
}

/// 再起動せずに反映する設定 (フォント・テーマ・ペインの分割)。webview にそのまま渡す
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

/// 0 を捨てて昇順・重複なし・上限個数に揃える。直したら理由を返す。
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

/// グローバルホットキー。空文字・null にすると登録しない。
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
            // GUI から起動したアプリの環境は最小構成で、ログインシェルとして
            // 起動しないと .zprofile 由来の PATH (Homebrew 等) が入らない。
            // Windows の既定シェル (PowerShell) に -l は無く、渡すと起動に失敗する。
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
        // Windows では $SHELL を見ない。Git for Windows / MSYS2 の中から起動されると
        // /usr/bin/bash のような MSYS 側のパスが入っていて、ConPTY からは起動できない。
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

/// 未指定を既定値と区別するため Option で持つ。既定値はウインドウごとに
/// 異なる (main は隠れない / small は隠れる) ので Default では表現できない。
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
    /// 使えない値を既定値に戻し、その理由を返す。
    ///
    /// 0 や負値・NaN のサイズをそのまま渡すと、ウインドウが作れずに setup ごと
    /// 失敗する (= 設定ミスでアプリが起動しなくなる)。フォントサイズも同様で、
    /// 0 だと fit の計算が NaN になって描画が壊れる。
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
        warnings
    }

    pub fn main_window(&self) -> ResolvedWindow {
        self.window.main.resolve(MAIN_WINDOW_DEFAULT)
    }

    pub fn small_window(&self) -> ResolvedWindow {
        self.window.small.resolve(SMALL_WINDOW_DEFAULT)
    }
}

// ── 読み込み ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub config: Config,
    pub path: PathBuf,
    /// 設定を読めなかった理由。起動は止めず、フロントで警告として表示する。
    pub warning: Option<String>,
    /// config_override_command が上書きしたキー (`font.size` のようなドット区切りの葉)。
    /// Settings ウインドウで読み取り専用にし、保存時にローカルへ書き戻さないために使う
    pub override_keys: Vec<String>,
    /// override_keys と同じキーを、区切らずに階層ごとの名前で持つ。環境変数名やテーマの色名には
    /// ドットを含められるので、ドット区切りの文字列では階層を区別できない場面に使う
    pub override_segments: Vec<Vec<String>>,
}

/// 設定を読み込む。失敗しても既定値で起動を続け、理由を warning に載せる
/// (設定ミスでターミナルが一切開けなくなる方が困る)。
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

/// 階層ごとの名前で表したキーの一覧 (`["shell", "env", "APP.MODE"]` のように)
type KeySegments = Vec<Vec<String>>;

/// 設定を読み込み、警告と config_override_command が上書きしたキーも返す。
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
                // ローカル側は残しておく。マージ結果が使えなかった時に戻すため。
                let mut doc = local.clone();
                merge_mapping(&mut doc, &overrides);
                merged = Some(doc);
                override_keys = leaf_segments(&overrides);
            }
            // 取得できなくてもローカルの設定で起動する。黙って落とすと
            // 「上書きが効いていない」ことに気付けないので warning に残す。
            Err(e) => warnings.push(e),
        },
        Ok(None) => {}
        Err(e) => warnings.push(e),
    }

    let mut config = match merged {
        Some(doc) => match parse_config(doc, path) {
            Ok(config) => config,
            // マージ結果が壊れていてもローカルの設定は生きている。ここで
            // 諦めると、取得先の 1 つの値のせいで全設定が既定値に落ちる。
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

/// mapping の葉 (mapping 以外の値) のキーをドット区切りで並べる。
/// `config_override_command` は設定ではないので数えない。空の mapping は何も上書きしないので数えない。
pub(crate) fn leaf_paths(doc: &Mapping) -> Vec<String> {
    leaf_segments(doc)
        .iter()
        .map(|segments| segments.join("."))
        .collect()
}

/// leaf_paths と同じ葉を、階層ごとの名前の列で返す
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

/// YAML のキーを文字列として読む (数値や真偽値のキーも文字列にする)。
fn key_text(key: &Value) -> Option<String> {
    match key {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(crate) fn parse_config(mut doc: Mapping, path: &Path) -> Result<Config, String> {
    // 適用済みなので落とす (取得 YAML 側が持っていても再帰取得はしない)。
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

/// 読み込む設定ファイルのパス。config.yaml を優先し、無ければ config.yml、
/// どちらも無ければ (これから作る) config.yaml を返す。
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

/// 設定ファイルが無ければテンプレートを置く。中身は全てコメントなので、
/// 読み直しても既定値のままになる。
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
        // 全行コメント / 空ファイルは「何も上書きしない」として扱う。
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

/// mapping 同士は再帰的に混ぜ、スカラーとリストは丸ごと置き換える
/// (リストの要素単位マージは「同じ項目」を決められないので行わない)。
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
        // Finder / Dock から起動した GUI の PATH は最小構成で、Homebrew の
        // op 等が見つからないため定番パスを補う。
        .env("PATH", supplemented_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to run {CONFIG_OVERRIDE_COMMAND_KEY}: {command}: {e}"))?;

    // パイプが埋まって子がブロックしないよう、待つ前から読み出しておく。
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
                    // 認証待ちでハングした子を残すと、再起動のたびに増える。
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

    // 読み切りも締め切りの内側で待つ。子が stdout を継いだ孫を残して先に終了すると、
    // try_wait は抜けるのにパイプは開いたままで、待ち方を間違えると永久に返らない。
    let Ok(stdout) = stdout_rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    else {
        return Err(format!(
            "{CONFIG_OVERRIDE_COMMAND_KEY} timed out ({}s) while reading its output: {command} \
             (a process it started may still be holding the pipe open)",
            timeout.as_secs()
        ));
    };
    // stderr はエラーメッセージに載せるだけなので lossy で構わない。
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
    // lossy に変換すると、壊れたバイトが U+FFFD になったまま YAML として
    // 通ってしまい、化けた値が設定に入る。読めない出力は受け取らない。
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

/// macOS の GUI アプリの PATH に Homebrew の定番パスを足す。Windows では PATH の
/// 区切りが `;` で、そもそも GUI アプリもユーザーの PATH を受け継ぐので何もしない。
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
        // Windows の既定シェル (PowerShell) には -l を渡さない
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
    #[cfg(unix)]
    #[test]
    fn override_command_times_out_while_reading_output() {
        // Arrange
        // 親はすぐ終了するが、stdout を継いだ孫がパイプを掴んだまま残る。
        let command = "/bin/sh -c 'sleep 30 & exit 0'";

        // Act
        let result = run_override_command(command, Duration::from_millis(200));

        // Assert
        assert!(
            result.unwrap_err().contains("while reading its output"),
            "should not block on the inherited pipe"
        );
    }

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    /// テスト用の一時ディレクトリ (テストごとに別名にする)。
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    // /bin の Unix コマンドを使う (Windows の CI では走らせない)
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

    // Windows では PATH を補わない (supplement_path の説明を参照)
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
