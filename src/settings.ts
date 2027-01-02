// The Settings window (CYBERNEURA-DEV-1297). Edits ~/.config/astragal/config.yaml through
// the settings_* commands in src-tauri/src/settings.rs.
//
// - Shows the values in the local file, never the values merged from
//   config_override_command. Keys the command overrides are read-only here, and the Rust
//   side keeps the file's value for them when saving.
// - API keys never come to the webview. The secret fields only say whether a key is set,
//   and send "keep" / "set" / "clear" back.
// - Saving rewrites the whole file from the form (comments are lost; the first save keeps
//   <name>.bak). Open Config File and Edit as Text stay available as escape hatches.
// - Font, theme and panes apply as soon as they are saved. Astragal reads everything else once
//   at startup, so the save says when a restart is still needed (restart_needed).
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  formatMap,
  askAiUses,
  getPath,
  isInUse,
  isOverridden,
  OP_READ_EXAMPLE,
  overrideYamlSnippet,
  parseBreakpoints,
  parseLines,
  parseMap,
  buildShortcut,
  isListedKey,
  KEY_GROUPS,
  MODIFIERS,
  type Modifier,
  parseShortcut,
  recordShortcut,
  providerTool,
  setPath,
  toolAvailability,
  toolOn,
  type ToolId,
  type ToolStatus,
  type UsedWhen,
} from "./settings-fields.ts";
import { MAX_SPLITS } from "./pane-layout.ts";
import { shortcutLabel } from "./platform.ts";
import { leavePage, type LeaveResult, type UnsavedAnswer } from "./unsaved-changes.ts";

type Config = Record<string, unknown>;

interface SecretState {
  in_file: boolean;
  overridden: boolean;
}

interface ResolvedWindow {
  width: number;
  height: number;
  hide_on_blur: boolean;
}

interface Snapshot {
  path: string;
  error: string | null;
  config: Config | null;
  defaults: Config;
  window_defaults: { main: ResolvedWindow; small: ResolvedWindow };
  override_command: string;
  overridden: string[];
  anthropic_api_key: SecretState;
  openai_api_key: SecretState;
  has_comments: boolean;
  min_interval_seconds: number;
  max_notify_seconds: number;
  max_context_turns: number;
}

type SecretChange = { action: "keep" } | { action: "set"; value: string } | { action: "clear" };

interface FieldError {
  path: string;
  message: string;
}

type SaveError = { kind: "invalid"; errors: FieldError[] } | { kind: "failed"; message: string };

interface SaveOutcome {
  backup: string | null;
  /** Whether the file still has changes that only a restart applies (font, theme and panes already did). */
  restart_needed: boolean;
}

type FieldKind =
  | "text"
  | "optional-text"
  | "float"
  | "integer"
  | "optional-number"
  | "checkbox"
  | "window-bool"
  | "select"
  | "lines"
  | "breakpoints"
  | "env"
  | "theme"
  | "hotkey"
  | "secret";

interface FieldSpec {
  path: string;
  label: string;
  help: string;
  kind: FieldKind;
  options?: Array<[string, string]>;
  placeholder?: string;
  /** Greyed out while the other settings make Astragal ignore this field */
  usedWhen?: UsedWhen;
  /** A sub-heading shown above the field */
  heading?: string;
  /** The checkbox that turns this tool on; shows whether the tool was found */
  tool?: ToolId;
  /** A provider select: options for tools that cannot be used are disabled */
  providers?: boolean;
}

/** CLI tools whose command is looked up by `settings_detect_tools`. */
const CLI_TOOLS = ["claude_code", "codex", "fm"] as const;

const TOOL_LABELS: Record<ToolId, string> = {
  claude_code: "Claude Code CLI",
  codex: "Codex CLI",
  fm: "Apple Foundation Models",
  anthropic: "Anthropic API",
  openai: "OpenAI API",
};

const ASK_AI_PROVIDERS = ["anthropic", "claude-code", "codex", "fm", "openai"];

interface Section {
  title: string;
  note?: string;
  fields: FieldSpec[];
}

const IS_MAC = navigator.userAgent.includes("Mac");

const SECTIONS: Section[] = [
  {
    title: "Font",
    fields: [
      {
        path: "font.family",
        label: "Font family",
        help: "CSS font-family list, tried from left to right. Keep a CJK font in the fallbacks.",
        kind: "text",
      },
      { path: "font.size", label: "Font size", help: "In points.", kind: "float" },
    ],
  },
  {
    title: "Shell",
    fields: [
      {
        path: "shell.command",
        label: "Command",
        help: IS_MAC
          ? "The shell to start. Empty uses $SHELL, then /bin/zsh."
          : "The shell to start. Empty uses powershell.exe.",
        kind: "optional-text",
        placeholder: "Default",
      },
      {
        path: "shell.args",
        label: "Arguments",
        help: "One per line. The default -l starts a login shell so PATH includes Homebrew and the like.",
        kind: "lines",
      },
      {
        path: "shell.env",
        label: "Environment",
        help: "Extra environment variables, one NAME=value per line.",
        kind: "env",
        placeholder: "LANG=ja_JP.UTF-8",
      },
    ],
  },
  {
    title: "Terminal",
    fields: [
      {
        path: "terminal.close_on_exit",
        label: "Close the tab when the shell exits",
        help: "Turn off to keep the tab open so the output can still be read and copied. A tab whose agent chat is answering or has unsent messages stays open either way.",
        kind: "checkbox",
      },
      {
        path: "terminal.confirm_close",
        label: "Ask before closing a busy tab",
        help: IS_MAC
          ? "Asks when a command is still running, or the tab's agent chat is answering or has unsent messages. Otherwise a tab at the shell prompt closes without asking."
          : "Asks when the tab's agent chat is answering or has unsent messages. Running commands cannot be detected on Windows.",
        kind: "checkbox",
      },
      {
        path: "terminal.new_tab_directory",
        label: "New tabs start in",
        help: "The current tab's directory is the local one, also while the tab is connected with ssh. On Windows it is known only when the shell reports it (OSC 7).",
        kind: "select",
        options: [
          ["home", "Home directory"],
          ["current", "The current tab's directory"],
        ],
      },
    ],
  },
  {
    title: "Notifications",
    note: "Finished commands are followed in zsh, and in shells that print OSC 133 marks. In other shells, and in tabs opened with astragal -e, only bells work.",
    fields: [
      {
        path: "notifications.mark_finished_commands",
        label: "Mark tabs whose command finished",
        help: "A dot on a tab that is not showing, red when the command failed. It goes away when you open the tab.",
        kind: "checkbox",
      },
      { path: "notifications.mark_bells", label: "Mark tabs that rang the bell", help: "A yellow dot on a tab that is not showing.", kind: "checkbox" },
      {
        path: "notifications.notify_long_command_seconds",
        label: "Notify about commands of at least (seconds)",
        help: "Shows a notification when Astragal is not in front or the tab's window is hidden. It has the tab's first name (such as zsh 1), the outcome and the time taken, never the command or its output. 0 turns it off.",
        kind: "integer",
      },
      { path: "notifications.notify_bells", label: "Notify about bells", help: "At most one every 30 seconds for each tab.", kind: "checkbox" },
    ],
  },
  {
    title: "Windows",
    fields: [
      { path: "window.main.width", label: "Main window width", help: "Empty uses the default.", kind: "optional-number" },
      { path: "window.main.height", label: "Main window height", help: "Empty uses the default.", kind: "optional-number" },
      {
        path: "window.main.hide_on_blur",
        label: "Hide the main window when it loses focus",
        help: "Off by default.",
        kind: "window-bool",
      },
      {
        path: "window.small.width",
        label: "Small window width",
        help: "The popover that drops down from the menu bar icon.",
        kind: "optional-number",
      },
      { path: "window.small.height", label: "Small window height", help: "Empty uses the default.", kind: "optional-number" },
      {
        path: "window.small.hide_on_blur",
        label: "Hide the small window when it loses focus",
        help: "On by default.",
        kind: "window-bool",
      },
    ],
  },
  {
    title: "Panes",
    note: "Splits the terminal area of a window into panes when it is larger than these sizes (in points, the agent chat pane not counted). A new pane shows a background tab, or stays empty until you click it to start a shell. Panes that no longer fit become background tabs.",
    fields: [
      {
        path: "panes.column_breakpoints",
        label: "Add a column past these widths",
        help: "Up to 3 ascending numbers, separated by commas. Empty never splits side by side.",
        kind: "breakpoints",
      },
      {
        path: "panes.row_breakpoints",
        label: "Add a row past these heights",
        help: "Up to 3 ascending numbers, separated by commas. Empty never splits top and bottom.",
        kind: "breakpoints",
      },
    ],
  },
  {
    title: "Global hotkeys",
    note: "Turn on the modifiers and choose the key, or click Record and press the keys (there, Backspace disables the hotkey and Escape cancels). Function keys can be chosen from the list without pressing them.",
    fields: [
      { path: "hotkeys.window", label: "Show the main window", help: "Works from any app.", kind: "hotkey" },
      { path: "hotkeys.small_window", label: "Show the small window", help: "Works from any app.", kind: "hotkey" },
    ],
  },
  {
    title: "Theme",
    fields: [
      {
        path: "theme",
        label: "Colors",
        help: "xterm theme keys, one name: value per line (background, foreground, cursor, red…). Only these override the default theme.",
        kind: "theme",
        placeholder: "background: #111111",
      },
    ],
  },
  {
    title: "Available AI Tools",
    note: "Tools turned on here can be used by Ask AI, Tab names and summaries, Next-command suggestions and Agent chat. Each feature picks one with its Provider. Nothing is sent until a feature that uses them is on.",
    fields: [
      { heading: "Claude Code CLI", tool: "claude_code", path: "ai_tools.claude_code.enabled", label: "Use Claude Code", help: "Runs on your Claude subscription. Ask AI, summaries and suggestions run it without tools, in a sandbox.", kind: "checkbox" },
      { path: "ai_tools.claude_code.command", label: "CLI command", help: "Full path or name of the claude command. Empty looks for claude on the login shell's PATH.", kind: "text", placeholder: "claude" },
      { path: "ai_tools.claude_code.model", label: "Default model", help: "For Ask AI, summaries and suggestions (agent chat uses the CLI's own). Empty uses each feature's default (haiku for summaries). A feature's own Model wins.", kind: "text", placeholder: "Default", usedWhen: toolOn("claude_code") },
      { heading: "Codex CLI", tool: "codex", path: "ai_tools.codex.enabled", label: "Use Codex", help: "Runs on your ChatGPT subscription. Ask AI, summaries and suggestions run it without tools, in a read-only sandbox.", kind: "checkbox" },
      { path: "ai_tools.codex.command", label: "CLI command", help: "Full path or name of the codex command. Empty looks for codex on the login shell's PATH.", kind: "text", placeholder: "codex" },
      { path: "ai_tools.codex.model", label: "Default model", help: "For Ask AI, summaries and suggestions (agent chat uses the CLI's own). Empty uses the CLI's own default. A feature's own Model wins.", kind: "text", placeholder: "Default", usedWhen: toolOn("codex") },
      { heading: "Apple Foundation Models", tool: "fm", path: "ai_tools.fm.enabled", label: "Use Foundation Models", help: "Apple's on-device model through the fm command (macOS 26 or later). Nothing leaves the Mac.", kind: "checkbox" },
      { path: "ai_tools.fm.command", label: "CLI command", help: "Full path or name of the fm command. Empty looks for fm on the login shell's PATH.", kind: "text", placeholder: "fm" },
      { heading: "Anthropic API", tool: "anthropic", path: "ai_tools.anthropic.enabled", label: "Use the Anthropic API", help: "Billed per request to the API key.", kind: "checkbox" },
      { path: "ai_tools.anthropic.api_key", label: "API key", help: "Empty uses the ANTHROPIC_API_KEY environment variable.", kind: "secret", usedWhen: toolOn("anthropic") },
      { path: "ai_tools.anthropic.model", label: "Default model", help: "Empty uses each feature's default (Ask AI: claude-opus-5, summaries: claude-haiku-5-5). A feature's own Model wins.", kind: "text", placeholder: "Default", usedWhen: toolOn("anthropic") },
      { heading: "OpenAI API", tool: "openai", path: "ai_tools.openai.enabled", label: "Use the OpenAI API", help: "Billed per request to the API key.", kind: "checkbox" },
      { path: "ai_tools.openai.api_key", label: "API key", help: "Empty uses the OPENAI_API_KEY environment variable.", kind: "secret", usedWhen: toolOn("openai") },
      { path: "ai_tools.openai.model", label: "Default model", help: "Empty uses each feature's default (gpt-6-luna). A feature's own Model wins.", kind: "text", placeholder: "Default", usedWhen: toolOn("openai") },
    ],
  },
  {
    title: "Ask AI",
    note: "Cmd+I (Ctrl+Shift+I on Windows) asks the provider for a shell command and types it into the prompt for you to review. It never runs anything.",
    fields: [
      { path: "ai.enabled", label: "Enable Ask AI", help: "Sends your request, the OS and shell names, and the selected text to the provider.", kind: "checkbox" },
      {
        path: "ai.provider",
        label: "Provider",
        help: "A tool from Available AI Tools.",
        kind: "select",
        providers: true,
        usedWhen: askAiUses(ASK_AI_PROVIDERS),
        options: [
          ["anthropic", "Anthropic API"],
          ["claude-code", "Claude Code CLI"],
          ["codex", "Codex CLI"],
          ["fm", "Apple Foundation Models (on-device)"],
          ["openai", "OpenAI API"],
        ],
      },
      {
        path: "ai.model",
        label: "Model",
        help: "Empty uses the tool's default model, then claude-opus-5 for anthropic and the summary defaults for the others. Not used by fm.",
        kind: "text",
        placeholder: "Default",
        usedWhen: askAiUses(["anthropic", "claude-code", "codex", "openai"]),
      },
      {
        path: "ai.effort",
        label: "Effort",
        help: "For the anthropic provider. Sent as output_config.effort. Leave empty for models without effort (claude-haiku-4-5).",
        kind: "text",
        usedWhen: askAiUses(["anthropic"]),
      },
    ],
  },
  {
    title: "Tab names and summaries",
    note: "When on, the last ~120 lines of each tab that printed something are sent to the provider.",
    fields: [
      { path: "tab_summary.enabled", label: "Name and summarize tabs", help: "Off by default.", kind: "checkbox" },
      {
        path: "tab_summary.provider",
        label: "Provider",
        help: "A tool from Available AI Tools.",
        kind: "select",
        providers: true,
        options: [
          ["claude-code", "Claude Code CLI"],
          ["codex", "Codex CLI"],
          ["fm", "Apple Foundation Models (on-device)"],
          ["openai", "OpenAI API"],
          ["anthropic", "Anthropic API"],
        ],
      },
      {
        path: "tab_summary.display",
        label: "Show the summary as",
        help: "The summary always shows when you hover a tab. Bar also shows it in two lines under the tab bar.",
        kind: "select",
        options: [
          ["tooltip", "Tooltip"],
          ["bar", "Bar under the tabs"],
        ],
      },
      { path: "tab_summary.model", label: "Model", help: "Empty uses the tool's default model, then a fast model of the provider.", kind: "text", placeholder: "Default" },
      { path: "tab_summary.interval_seconds", label: "Minimum interval (seconds)", help: "The shortest time between two updates of the same tab.", kind: "integer" },
    ],
  },
  {
    title: "Next-command suggestions",
    note: "At an empty shell prompt (main window, zsh), press Down to have the provider suggest the next command. It is typed in without Enter. Down still walks the history once you have typed or pressed Up.",
    fields: [
      { path: "command_suggest.enabled", label: "Suggest with Down", help: "Sends the OS and shell names, the current directory and the last completed commands with their output. Off by default.", kind: "checkbox" },
      {
        path: "command_suggest.provider",
        label: "Provider",
        help: "A tool from Available AI Tools.",
        kind: "select",
        providers: true,
        options: [
          ["claude-code", "Claude Code CLI"],
          ["codex", "Codex CLI"],
          ["fm", "Apple Foundation Models (on-device)"],
          ["openai", "OpenAI API"],
          ["anthropic", "Anthropic API"],
        ],
      },
      { path: "command_suggest.model", label: "Model", help: "Empty uses the tool's default model, then a fast model of the provider.", kind: "text", placeholder: "Default" },
      { path: "command_suggest.context_turns", label: "Commands to send", help: "How many of the last completed commands (with output) to send, 0-20. Turns matching the agent chat blacklist are left out.", kind: "integer" },
    ],
  },
  {
    title: "Agent chat",
    note: "The chat pane of the main window, using your Claude Code / Codex CLI login.",
    fields: [
      { path: "agent_chat.enabled", label: "Enable agent chat", help: "Nothing is sent until you submit a message.", kind: "checkbox" },
      {
        path: "agent_chat.provider",
        label: "Provider",
        help: "The CLI the chat starts, with the command set in Available AI Tools.",
        kind: "select",
        providers: true,
        options: [
          ["claude", "Claude Code"],
          ["codex", "Codex"],
        ],
      },
      { path: "agent_chat.context_turns", label: "Commands to include", help: "Completed commands sent with each message (0-20).", kind: "integer" },
      { path: "agent_chat.blacklist", label: "Blacklist", help: "One case-insensitive text per line. Commands containing it are never sent.", kind: "lines" },
      { path: "agent_chat.auto_paste", label: "Paste suggested commands", help: "Types the agent's command into the prompt. Never presses Enter.", kind: "checkbox" },
    ],
  },
];

const OVERRIDE_PATH = "config_override_command";

// ── State ────────────────────────────────────────────────────────────────────

let snapshot: Snapshot;
let draft: Config = {};
let overrideCommand = "";
const secretChanges: Record<string, SecretChange> = {};
/** Per-field errors found while typing (they block saving). */
const inputErrors = new Map<string, string>();
/** Per-field errors returned by the last save. Cleared when the field changes. */
const saveErrors = new Map<string, string>();
const fieldRenderers = new Map<string, () => void>();
/** Grey out or re-enable the fields with `usedWhen` after a value changes. */
const usageUpdaters: Array<() => void> = [];
/** Whether each CLI tool was found. Missing until the lookup returns. */
let toolStatus: Partial<Record<ToolId, ToolStatus>> = {};
let detectTimer: ReturnType<typeof setTimeout> | undefined;
/** Ignores a lookup that finished after a newer one started. */
let detectGeneration = 0;
let commentsConfirmed = false;
let dirty = false;
/** Set while Edit as Text is shown instead of the form. */
let textPage: { isDirty: () => boolean; save: () => Promise<boolean> } | null = null;

const root = document.getElementById("settings")!;
const footer = document.getElementById("settings-footer")!;
const statusLine = document.getElementById("settings-status")!;

// ── Small DOM helpers ────────────────────────────────────────────────────────

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> & { className?: string } = {},
  children: Array<Node | string> = [],
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  Object.assign(node, props);
  for (const child of children) node.append(child);
  return node;
}

function button(label: string, onClick: () => void, className = ""): HTMLButtonElement {
  const node = el("button", { type: "button", textContent: label, className });
  node.addEventListener("click", onClick);
  return node;
}

function copyButton(text: () => string): HTMLButtonElement {
  const node = button("Copy", () => {
    navigator.clipboard
      .writeText(text())
      .then(() => {
        node.textContent = "Copied";
        setTimeout(() => (node.textContent = "Copy"), 1500);
      })
      .catch(() => {
        node.textContent = "Copy failed";
      });
  });
  return node;
}

function setStatus(text: string, kind: "info" | "error" | "ok" = "info"): void {
  statusLine.textContent = text;
  statusLine.dataset.kind = kind;
}

/**
 * A modal question. window.confirm is not reliable in every webview.
 * The last choice is the primary button; Esc answers the first one.
 */
function choose<T>(message: string, choices: Array<{ label: string; value: T }>): Promise<T> {
  return new Promise((resolve) => {
    const dialog = el("dialog", { className: "settings-dialog" });
    dialog.setAttribute("aria-label", message);
    const done = (answer: T) => {
      dialog.close();
      dialog.remove();
      resolve(answer);
    };
    dialog.append(
      el("p", { textContent: message }),
      el(
        "div",
        { className: "settings-dialog-buttons" },
        choices.map(({ label, value }, i) =>
          button(label, () => done(value), i === choices.length - 1 ? "primary" : ""),
        ),
      ),
    );
    dialog.addEventListener("cancel", (event) => {
      event.preventDefault();
      done(choices[0].value);
    });
    document.body.append(dialog);
    dialog.showModal();
  });
}

function ask(message: string, confirmLabel: string): Promise<boolean> {
  return choose(message, [
    { label: "Cancel", value: false },
    { label: confirmLabel, value: true },
  ]);
}

// ── Values ───────────────────────────────────────────────────────────────────

function defaultValue(path: string): unknown {
  if (path.startsWith("window.")) return null;
  if (path.startsWith("hotkeys.")) return getPath(snapshot.defaults, path);
  return structuredClone(getPath(snapshot.defaults, path));
}

function windowDefault(path: string): ResolvedWindow[keyof ResolvedWindow] {
  const [, which, key] = path.split(".") as [string, "main" | "small", keyof ResolvedWindow];
  return snapshot.window_defaults[which][key];
}

function markChanged(path: string): void {
  dirty = true;
  saveErrors.delete(path);
  updateSaveButton();
  const editedTool = CLI_TOOLS.find((tool) => path === `ai_tools.${tool}.command`);
  if (editedTool) {
    // The result of a lookup still running, and the one shown, are for the old command
    detectGeneration++;
    delete toolStatus[editedTool];
    clearTimeout(detectTimer);
    detectTimer = setTimeout(() => void detectTools(), 600);
  }
  for (const update of usageUpdaters) update();
}

/** Looks the CLI tools up with the commands typed in the form (not yet saved). */
async function detectTools(): Promise<void> {
  const generation = ++detectGeneration;
  const command = (tool: ToolId) => String(getPath(draft, `ai_tools.${tool}.command`) ?? "");
  try {
    const result = await invoke<Record<(typeof CLI_TOOLS)[number], ToolStatus>>("settings_detect_tools", {
      request: { claude_code: command("claude_code"), codex: command("codex"), fm: command("fm") },
    });
    if (generation !== detectGeneration) return;
    toolStatus = result;
  } catch (e) {
    if (generation !== detectGeneration) return;
    // Without a result nothing is greyed out: a failed lookup must not block a working tool
    toolStatus = {};
    console.error("astragal: could not look for the AI tools", e);
  }
  for (const update of usageUpdaters) update();
}

function usageContext() {
  return { root: draft, overridden: snapshot.overridden };
}

function locked(path: string): boolean {
  return isOverridden(path, snapshot.overridden);
}

// ── Fields ───────────────────────────────────────────────────────────────────

function renderField(spec: FieldSpec): HTMLElement {
  const row = el("div", { className: "field" });
  // A disabled fieldset disables every control inside, including the secret field's radios and buttons
  const control = el("fieldset", { className: "field-control" });
  const error = el("p", { className: "field-error" });
  const isLocked = locked(spec.path);
  const labelText = el("span", { className: "field-label", textContent: spec.label });
  const header = el("div", { className: "field-header" }, [labelText]);
  let reset: HTMLButtonElement | null = null;
  if (spec.kind !== "secret") {
    reset = button("Default", () => {
      setPath(draft, spec.path, defaultValue(spec.path));
      inputErrors.delete(spec.path);
      // Before rerender: it clears the last save's error, which rerender would show again
      markChanged(spec.path);
      rerender();
    }, "link");
    reset.title = "Reset to the default value";
    reset.disabled = isLocked;
    header.append(reset);
  }
  row.append(header, el("p", { className: "field-help", textContent: spec.help }), control, error);
  // The secret field explains the override itself (no file value is shown there)
  if (isLocked && spec.kind !== "secret") {
    row.classList.add("locked");
    row.append(
      el("p", {
        className: "field-locked",
        textContent:
          "Overridden by 1Password (config_override_command). The value shown is the one in the config file; change the override to change it.",
      }),
    );
  }

  const rerender = () => {
    control.replaceChildren(buildControl(spec, isLocked, () => showError()));
    showError();
  };
  const showError = () => {
    const message = inputErrors.get(spec.path) ?? saveErrors.get(spec.path) ?? "";
    error.textContent = message;
    row.classList.toggle("invalid", message !== "");
  };
  fieldRenderers.set(spec.path, rerender);
  rerender();
  if (spec.heading) {
    row.classList.add("field-group-start");
    row.prepend(el("h3", { className: "field-group", textContent: spec.heading }));
  }
  if (spec.tool) attachToolStatus(spec.tool, row, control);
  if (spec.providers) attachProviderAvailability(spec, row, control);
  if (spec.usedWhen) {
    const unusedNote = el("p", { className: "field-unused", textContent: "Not used with the current settings." });
    row.append(unusedNote);
    const applyUsage = () => {
      const inUse = isInUse(spec.usedWhen, usageContext());
      row.classList.toggle("unused", !inUse);
      control.disabled = !inUse;
      if (reset) reset.disabled = isLocked || !inUse;
      unusedNote.hidden = inUse;
    };
    usageUpdaters.push(applyUsage);
    applyUsage();
  }
  return row;
}

/**
 * The lookup result, unless 1Password overrides the command: the lookup only sees the file's
 * value, so a missing one there says nothing about the command actually used.
 */
function statusOf(tool: ToolId): ToolStatus | undefined {
  if (isOverridden(`ai_tools.${tool}.command`, snapshot.overridden)) return undefined;
  return toolStatus[tool];
}

/** The tool's checkbox: greyed out with the reason while the CLI is not found. */
function attachToolStatus(tool: ToolId, row: HTMLElement, control: HTMLFieldSetElement): void {
  if (!(CLI_TOOLS as readonly string[]).includes(tool)) return;
  const note = el("p", { className: "tool-status" });
  row.append(note);
  const apply = () => {
    const status = statusOf(tool);
    note.textContent = locked(`ai_tools.${tool}.command`)
      ? "The CLI command comes from 1Password, so it is not looked up here."
      : (status?.message ?? "Looking for the command…");
    note.dataset.state = status?.state ?? "";
    const missing = status?.state === "missing";
    row.classList.toggle("tool-missing", missing);
    control.disabled = missing;
  };
  usageUpdaters.push(apply);
  apply();
}

/** Options for tools that are off or not installed are disabled, and the reason is shown. */
function attachProviderAvailability(spec: FieldSpec, row: HTMLElement, control: HTMLFieldSetElement): void {
  const forAgentChat = spec.path === "agent_chat.provider";
  const warning = el("p", { className: "field-error provider-unavailable" });
  row.append(warning);
  const apply = () => {
    const select = control.querySelector("select");
    if (!select) return;
    warning.textContent = "";
    for (const option of Array.from(select.options)) {
      const tool = providerTool(option.value);
      if (!tool) continue;
      option.dataset.label ??= option.textContent ?? "";
      const availability = toolAvailability(tool, usageContext(), statusOf(tool), forAgentChat);
      option.disabled = !availability.ok && !option.selected;
      option.textContent = availability.ok ? option.dataset.label : `${option.dataset.label} (${availability.reason})`;
      if (!availability.ok && option.selected) {
        warning.textContent = `${TOOL_LABELS[tool]} is ${availability.reason}, so this feature cannot use it. Pick another provider, or fix it in Available AI Tools.`;
      }
    }
  };
  usageUpdaters.push(apply);
  apply();
}

function buildControl(spec: FieldSpec, isLocked: boolean, refreshError: () => void): HTMLElement {
  const value = getPath(draft, spec.path);
  const update = (next: unknown, error?: string) => {
    if (error) {
      inputErrors.set(spec.path, error);
    } else {
      inputErrors.delete(spec.path);
      setPath(draft, spec.path, next);
    }
    markChanged(spec.path);
    refreshError();
  };

  switch (spec.kind) {
    case "text":
    case "optional-text": {
      const input = el("input", {
        type: "text",
        value: (value as string | null) ?? "",
        placeholder: spec.placeholder ?? "",
        disabled: isLocked,
        spellcheck: false,
      });
      input.addEventListener("input", () => {
        const text = input.value;
        update(spec.kind === "optional-text" && text.trim() === "" ? null : text);
      });
      return input;
    }
    case "float":
    case "integer":
    case "optional-number": {
      const input = el("input", {
        type: "number",
        value: value === null || value === undefined ? "" : String(value),
        step: spec.kind === "integer" ? "1" : "any",
        disabled: isLocked,
      });
      if (spec.kind === "optional-number") {
        input.placeholder = `Default (${windowDefault(spec.path)})`;
      }
      input.addEventListener("input", () => {
        const text = input.value.trim();
        if (text === "") {
          if (spec.kind === "optional-number") return update(null);
          return update(null, "Enter a number.");
        }
        const number = Number(text);
        if (!Number.isFinite(number)) return update(null, "Enter a number.");
        if (spec.kind === "integer" && !Number.isInteger(number)) return update(null, "Enter a whole number.");
        const problem = numberProblem(spec.path, number);
        update(number, problem);
      });
      return input;
    }
    case "checkbox":
    case "window-bool": {
      const checked = spec.kind === "window-bool" ? ((value as boolean | null) ?? (windowDefault(spec.path) as boolean)) : Boolean(value);
      const input = el("input", { type: "checkbox", checked, disabled: isLocked });
      input.addEventListener("change", () => {
        if (spec.kind === "window-bool") {
          // The default differs per window; write a value only when it differs from it
          update(input.checked === windowDefault(spec.path) ? null : input.checked);
        } else {
          update(input.checked);
        }
      });
      return el("label", { className: "checkbox" }, [input, "On"]);
    }
    case "select": {
      const select = el("select", { disabled: isLocked });
      for (const [optionValue, label] of spec.options ?? []) {
        select.append(el("option", { value: optionValue, textContent: label, selected: optionValue === value }));
      }
      select.addEventListener("change", () => update(select.value));
      return select;
    }
    case "lines": {
      const area = el("textarea", {
        value: ((value as string[] | undefined) ?? []).join("\n"),
        rows: 3,
        disabled: isLocked,
        spellcheck: false,
      });
      area.addEventListener("input", () => update(parseLines(area.value)));
      return area;
    }
    case "breakpoints": {
      const input = el("input", {
        type: "text",
        value: ((value as number[] | undefined) ?? []).join(", "),
        placeholder: "Never split",
        disabled: isLocked,
        spellcheck: false,
      });
      input.addEventListener("input", () => {
        const parsed = parseBreakpoints(input.value, MAX_SPLITS - 1);
        if (parsed.ok) update(parsed.value);
        else update(null, parsed.message);
      });
      return input;
    }
    case "env":
    case "theme": {
      const separator = spec.kind === "env" ? "=" : ":";
      const area = el("textarea", {
        value: formatMap((value as Record<string, string> | undefined) ?? {}, separator),
        rows: 4,
        placeholder: spec.placeholder ?? "",
        disabled: isLocked,
        spellcheck: false,
      });
      area.addEventListener("input", () => {
        const parsed = parseMap(area.value, separator);
        if (parsed.ok) update(parsed.value);
        else update(null, parsed.message);
      });
      return area;
    }
    case "hotkey":
      return hotkeyControl(spec, isLocked, update);
    case "secret":
      return secretControl(spec);
  }
}

function numberProblem(path: string, value: number): string | undefined {
  if (path === "tab_summary.interval_seconds" && value < snapshot.min_interval_seconds) {
    return `Must be at least ${snapshot.min_interval_seconds} seconds.`;
  }
  if (path === "notifications.notify_long_command_seconds" && (value < 0 || value > snapshot.max_notify_seconds)) {
    return `Must be between 0 and ${snapshot.max_notify_seconds}.`;
  }
  if (path === "agent_chat.context_turns" && (value < 0 || value > snapshot.max_context_turns)) {
    return `Must be between 0 and ${snapshot.max_context_turns}.`;
  }
  if ((path === "font.size" || path.startsWith("window.")) && value <= 0) {
    return "Must be greater than 0.";
  }
  return undefined;
}

const MODIFIER_LABELS: Record<Modifier, { mac: string; windows: string }> = {
  Control: { mac: "⌃", windows: "Ctrl" },
  Option: { mac: "⌥", windows: "Alt" },
  Shift: { mac: "⇧", windows: "Shift" },
  Command: { mac: "⌘", windows: "Win" },
};

const MODIFIER_TITLES: Record<Modifier, { mac: string; windows: string }> = {
  Control: { mac: "Control", windows: "Ctrl" },
  Option: { mac: "Option", windows: "Alt" },
  Shift: { mac: "Shift", windows: "Shift" },
  Command: { mac: "Command", windows: "Windows key" },
};

/**
 * Two ways to set a hotkey: toggle the modifiers and pick the key from the list, or click
 * Record and press the keys. The list is there for keys the window may never see, such as
 * F-keys that macOS turns into brightness or volume keys, or a combination another app holds.
 */
function hotkeyControl(
  spec: FieldSpec,
  isLocked: boolean,
  update: (next: unknown, error?: string) => void,
): HTMLElement {
  const saved = () => (getPath(draft, spec.path) as string | null) ?? "";
  // The control is rebuilt from the draft, so an error from a half-made combination is gone with it
  inputErrors.delete(spec.path);
  let parts = parseShortcut(saved());
  let beforeRecord = { parts, error: undefined as string | undefined };
  let recordRejected = false;

  const toggles = new Map<Modifier, HTMLButtonElement>();
  for (const name of MODIFIERS) {
    const toggle = button(
      shortcutLabel(MODIFIER_LABELS[name].mac, MODIFIER_LABELS[name].windows),
      () => {
        const held = parts.modifiers.includes(name);
        parts = {
          // A value shown as written starts over from this modifier
          key: parts.raw === undefined ? parts.key : "",
          modifiers: held ? parts.modifiers.filter((m) => m !== name) : [...parts.modifiers, name],
        };
        commit();
      },
      "modifier",
    );
    toggle.title = shortcutLabel(MODIFIER_TITLES[name].mac, MODIFIER_TITLES[name].windows);
    toggle.disabled = isLocked;
    toggles.set(name, toggle);
  }

  const select = el("select", { className: "hotkey-key", disabled: isLocked });
  select.append(el("option", { value: "", textContent: "No key" }));
  for (const group of KEY_GROUPS) {
    const optgroup = el("optgroup", { label: group.label });
    for (const key of group.keys) optgroup.append(el("option", { value: key.name, textContent: key.label }));
    select.append(optgroup);
  }
  let rawOption: HTMLOptionElement | null = null;
  let unlistedOption: HTMLOptionElement | null = null;
  select.addEventListener("change", () => {
    parts = { modifiers: parts.modifiers, key: select.value };
    commit();
  });

  const record = el("input", {
    type: "text",
    readOnly: true,
    value: "Record…",
    disabled: isLocked,
    className: "hotkey",
    title: "Click, then press the whole combination",
  });
  record.addEventListener("focus", () => {
    beforeRecord = { parts, error: inputErrors.get(spec.path) };
    record.value = "Press keys…";
  });
  record.addEventListener("blur", () => {
    record.value = "Record…";
    // After the current task: a re-render after a rejected save removes the field while it has
    // focus, and the field that replaced it must keep its own errors
    queueMicrotask(() => {
      if (!recordRejected || !record.isConnected) return;
      // A rejected key press is dropped: the field goes back to what it showed before Record,
      // and the draft is not rewritten (it may hold a spelling or a value the toggles would refuse)
      recordRejected = false;
      parts = beforeRecord.parts;
      update(getPath(draft, spec.path), beforeRecord.error);
      sync();
    });
  });
  record.addEventListener("keydown", (event) => {
    event.preventDefault();
    event.stopPropagation();
    const result = recordShortcut(event);
    switch (result.kind) {
      case "pending":
        return;
      case "cancel":
        record.blur();
        return;
      case "clear":
        recordRejected = false;
        parts = { modifiers: [], key: "" };
        commit();
        record.blur();
        return;
      case "error":
        recordRejected = true;
        update(getPath(draft, spec.path), result.message);
        return;
      case "shortcut":
        recordRejected = false;
        parts = parseShortcut(result.value);
        commit();
        record.blur();
        return;
    }
  });

  const disable = button("Disable", () => {
    parts = { modifiers: [], key: "" };
    commit();
  });
  disable.disabled = isLocked;

  function sync(): void {
    for (const [name, toggle] of toggles) {
      const held = parts.modifiers.includes(name);
      toggle.classList.toggle("on", held);
      toggle.setAttribute("aria-pressed", String(held));
    }
    if (parts.key !== "" && !isListedKey(parts.key)) {
      // A key the list leaves out (recorded, or written in the file) is shown, not replaced. It is
      // not offered again once another key is chosen: some of these register as other keys on Windows
      unlistedOption ??= el("option");
      unlistedOption.value = unlistedOption.textContent = parts.key;
      select.append(unlistedOption);
    } else {
      unlistedOption?.remove();
      unlistedOption = null;
    }
    if (parts.raw !== undefined) {
      rawOption ??= el("option", { value: "\u0000raw" });
      rawOption.textContent = `${parts.raw} (as written in the file)`;
      select.prepend(rawOption);
      select.value = rawOption.value;
    } else {
      rawOption?.remove();
      rawOption = null;
      select.value = parts.key;
    }
  }

  function commit(): void {
    // A value chosen another way ends the rejected recording; its blur must not undo it
    recordRejected = false;
    sync();
    const built = buildShortcut(parts.modifiers, parts.key);
    if (built.ok) update(built.value);
    else update(getPath(draft, spec.path), built.message);
  }

  sync();
  return el("div", { className: "row hotkey-editor" }, [
    el("div", { className: "modifiers" }, [...toggles.values()]),
    el("span", { className: "hotkey-plus", textContent: "+" }),
    select,
    record,
    disable,
  ]);
}

function secretControl(spec: FieldSpec): HTMLElement {
  const state = spec.path === "ai_tools.anthropic.api_key" ? snapshot.anthropic_api_key : snapshot.openai_api_key;
  const box = el("div", { className: "secret" });
  if (state.overridden) {
    box.append(
      el("p", {
        className: "secret-status",
        textContent: "Provided by 1Password (config_override_command). Change it there; it is never written to this file.",
      }),
    );
    return box;
  }

  const status = el("p", { className: "secret-status" });
  const describe = () => {
    const change = secretChanges[spec.path] ?? { action: "keep" };
    status.textContent =
      change.action === "set"
        ? "A new key will be saved in the config file."
        : change.action === "clear"
          ? "The key will be removed from the config file."
          : state.in_file
            ? "A key is written in the config file (not shown)."
            : "Not set in the config file.";
  };
  const setChange = (change: SecretChange) => {
    secretChanges[spec.path] = change;
    markChanged(spec.path);
    describe();
  };

  // Keep what the user chose and typed when the form is redrawn (after a rejected save)
  const pending = secretChanges[spec.path];
  const useDirect = state.in_file || pending?.action === "set";
  const name = `secret-${spec.path}`;
  const viaOp = el("input", { type: "radio", name, checked: !useDirect });
  const direct = el("input", { type: "radio", name, checked: useDirect });

  const opPanel = el("div", { className: "secret-panel" }, [
    el("p", { textContent: "1. Save this YAML in a 1Password item (for example as a text field or note):" }),
    el("div", { className: "row" }, [
      el("pre", { textContent: overrideYamlSnippet(spec.path) }),
      copyButton(() => overrideYamlSnippet(spec.path)),
    ]),
    el("p", { textContent: "If other settings come from 1Password too, put them in the same YAML." }),
    el("p", { textContent: "2. Set config_override_command (on the 1Password page) to read it:" }),
    el("div", { className: "row" }, [
      el("code", { textContent: OP_READ_EXAMPLE }),
      copyButton(() => OP_READ_EXAMPLE),
      button("Use this command", () => {
        if (!overrideCommand.trim()) {
          overrideCommand = OP_READ_EXAMPLE;
          markChanged(OVERRIDE_PATH);
          fieldRenderers.get(OVERRIDE_PATH)?.();
        }
        showPage(OVERRIDE_PAGE);
        document.getElementById("override-command")?.focus();
      }),
    ]),
  ]);
  if (state.in_file) {
    opPanel.append(
      el("div", { className: "row" }, [
        el("span", { textContent: "The key written in the config file stays until you remove it." }),
        button("Remove from file", () => setChange({ action: "clear" })),
      ]),
    );
  }

  const keyInput = el("input", {
    type: "password",
    value: pending?.action === "set" ? pending.value : "",
    placeholder: state.in_file ? "Leave empty to keep the current key" : "Paste the API key",
    autocomplete: "off",
    spellcheck: false,
  });
  keyInput.addEventListener("input", () =>
    setChange(keyInput.value.trim() ? { action: "set", value: keyInput.value } : { action: "keep" }),
  );
  const directPanel = el("div", { className: "secret-panel" }, [
    el("p", { textContent: "The key is saved in plain text in the config file." }),
    el("div", { className: "row" }, [
      keyInput,
      ...(state.in_file ? [button("Remove from file", () => {
        keyInput.value = "";
        setChange({ action: "clear" });
      })] : []),
    ]),
  ]);

  const sync = () => {
    opPanel.hidden = !viaOp.checked;
    directPanel.hidden = !direct.checked;
    // Switching to 1Password discards a key typed into the direct field
    if (viaOp.checked && secretChanges[spec.path]?.action === "set") {
      keyInput.value = "";
      setChange({ action: "keep" });
    }
  };
  viaOp.addEventListener("change", sync);
  direct.addEventListener("change", sync);
  box.append(
    status,
    el("label", { className: "radio" }, [viaOp, "Get it from 1Password (recommended)"]),
    el("label", { className: "radio" }, [direct, "Enter it directly"]),
    opPanel,
    directPanel,
  );
  describe();
  sync();
  return box;
}

function renderOverrideCommand(): HTMLElement {
  const row = el("div", { className: "field" });
  const control = el("div", { className: "field-control" });
  const result = el("p", { className: "field-help" });
  const error = el("p", { className: "field-error" });
  row.append(
    el("div", { className: "field-header" }, [el("span", { className: "field-label", textContent: "Command" })]),
    el("p", {
      className: "field-help",
      textContent:
        "Runs at startup (without a shell); its stdout must be YAML, which is merged over this file. Use it to keep API keys in 1Password.",
    }),
    control,
    result,
    error,
  );
  const render = () => {
    const input = el("input", {
      type: "text",
      id: "override-command",
      value: overrideCommand,
      placeholder: OP_READ_EXAMPLE,
      spellcheck: false,
    });
    input.addEventListener("input", () => {
      overrideCommand = input.value;
      markChanged(OVERRIDE_PATH);
      error.textContent = "";
    });
    const test = button("Test", async () => {
      test.disabled = true;
      result.textContent = "Running… (1Password may ask for approval)";
      try {
        const count = await invoke<number>("settings_test_override", { command: input.value });
        result.textContent = `OK: it overrides ${count} key${count === 1 ? "" : "s"}. Values are not shown.`;
      } catch (e) {
        result.textContent = `Failed: ${String(e)}`;
      } finally {
        test.disabled = false;
      }
    });
    control.replaceChildren(el("div", { className: "row" }, [input, test]));
    error.textContent = saveErrors.get(OVERRIDE_PATH) ?? "";
  };
  fieldRenderers.set(OVERRIDE_PATH, render);
  render();
  return row;
}

// ── Pages ────────────────────────────────────────────────────────────────────

const saveButton = document.getElementById("settings-save") as HTMLButtonElement;
const revertButton = document.getElementById("settings-revert") as HTMLButtonElement;
const textButton = document.getElementById("settings-text") as HTMLButtonElement;

function updateSaveButton(): void {
  saveButton.disabled = snapshot.error !== null || inputErrors.size > 0 || !dirty;
  revertButton.disabled = !dirty;
  if (inputErrors.size > 0) setStatus("Fix the highlighted fields to save.", "error");
  else if (dirty) setStatus("Unsaved changes.");
  markPageErrors();
}

const OVERRIDE_PAGE = "1Password";
/** The page shown in the form. Kept across redraws (save, revert) so the view does not jump. */
let currentPage = SECTIONS[0].title;
const pageViews = new Map<string, { tab: HTMLButtonElement; block: HTMLElement; paths: string[] }>();

function showPage(title: string): void {
  currentPage = title;
  for (const [name, view] of pageViews) {
    const active = name === title;
    view.block.hidden = !active;
    view.tab.classList.toggle("active", active);
    view.tab.setAttribute("aria-selected", String(active));
  }
  document.querySelector(".settings-pages")?.scrollTo(0, 0);
}

/** A field with an error may be on a page that is not shown, so its tab is marked. */
function markPageErrors(): void {
  for (const view of pageViews.values()) {
    const hasError = view.paths.some((path) => inputErrors.has(path) || saveErrors.has(path));
    view.tab.classList.toggle("has-error", hasError);
  }
}

/** After a rejected save, show the first page with an error unless the current one has one. */
function showPageWithError(): void {
  markPageErrors();
  if (pageViews.get(currentPage)?.tab.classList.contains("has-error")) return;
  for (const [name, view] of pageViews) {
    if (view.tab.classList.contains("has-error")) {
      showPage(name);
      return;
    }
  }
}

function renderForm(): void {
  fieldRenderers.clear();
  usageUpdaters.length = 0;
  pageViews.clear();
  const nav = el("nav", { className: "settings-nav" });
  nav.setAttribute("role", "tablist");
  const pages = el("div", { className: "settings-pages" }, [
    el("p", { className: "settings-path" }, [
      "Editing ",
      el("code", { textContent: snapshot.path }),
      ". Changes apply the next time Astragal starts.",
    ]),
  ]);
  const addPage = (title: string, heading: string, children: HTMLElement[], paths: string[]) => {
    const block = el("section", {}, [el("h2", { textContent: heading }), ...children]);
    const tab = button(title, () => showPage(title), "settings-tab");
    tab.setAttribute("role", "tab");
    nav.append(tab);
    pages.append(block);
    pageViews.set(title, { tab, block, paths });
  };
  for (const section of SECTIONS) {
    const children: HTMLElement[] = [];
    if (section.note) children.push(el("p", { className: "section-note", textContent: section.note }));
    for (const field of section.fields) children.push(renderField(field));
    addPage(section.title, section.title, children, section.fields.map((field) => field.path));
  }
  addPage(OVERRIDE_PAGE, "1Password (config_override_command)", [renderOverrideCommand()], [OVERRIDE_PATH]);
  root.replaceChildren(el("div", { className: "settings-layout" }, [nav, pages]));
  showPage(pageViews.has(currentPage) ? currentPage : SECTIONS[0].title);
  markPageErrors();
}

function renderUnreadable(): void {
  root.replaceChildren(
    el("div", { className: "settings-unreadable" }, [
      el("h2", { textContent: "The config file cannot be read" }),
      el("pre", { textContent: snapshot.error ?? "" }),
      el("p", {
        textContent:
          "Settings only edits a file it can read, so nothing in it is lost. Fix the file with Edit as Text or Open Config File, then come back.",
      }),
    ]),
  );
}

/**
 * Take no input while the page is being saved or replaced: what was typed meanwhile would be gone with the
 * page, and a second save could start.
 */
async function freezePage<T>(work: () => Promise<T>): Promise<T> {
  const focused = document.activeElement;
  root.inert = footer.inert = true;
  try {
    return await work();
  } finally {
    root.inert = footer.inert = false;
    // inert takes the focus away. The element is gone if the page was replaced
    if (focused instanceof HTMLElement && focused.isConnected) focused.focus({ preventScroll: true });
  }
}

/** Ask about unsaved edits before they would be lost. Every way off the page must go through this. */
async function leaveCurrentPage(): Promise<LeaveResult> {
  // Closing the window can be asked for at any time: with a question up, or during a save
  if (root.inert || document.querySelector("dialog[open]")) return "stay";
  // WebKit before Safari 15.4 cannot ask. An error here would leave a window that never closes
  if (typeof HTMLDialogElement === "undefined") return hasUnsavedEdits() ? "discarded" : "clean";
  return leavePage({
    isDirty: hasUnsavedEdits,
    ask: () =>
      choose<UnsavedAnswer>("You have unsaved changes. Save them to the config file?", [
        { label: "Cancel", value: "cancel" },
        { label: "Discard Changes", value: "discard" },
        { label: "Save", value: "save" },
      ]),
    save: () => (textPage ? textPage.save() : save()),
  });
}

function hasUnsavedEdits(): boolean {
  return textPage ? textPage.isDirty() : dirty;
}

async function openTextEditor(): Promise<void> {
  if ((await leaveCurrentPage()) === "stay") return;
  await freezePage(renderTextEditor);
}

async function renderTextEditor(): Promise<void> {
  let text: string;
  try {
    text = await invoke<string>("settings_read_text");
  } catch (e) {
    setStatus(String(e), "error");
    return;
  }
  const area = el("textarea", { value: text, className: "settings-text", spellcheck: false });
  const message = el("p", { className: "field-error" });
  // Not `text`: a textarea turns CRLF into LF
  let saved = area.value;
  const isDirty = () => area.value !== saved;
  const showState = () =>
    setStatus(isDirty() ? "Editing the file as text. Unsaved changes." : "Editing the file as text.");
  const saveText = () =>
    freezePage(async () => {
      let outcome: SaveOutcome;
      try {
        outcome = await invoke<SaveOutcome>("settings_save_text", { text: area.value });
      } catch (e) {
        message.textContent = describeSaveError(e);
        return false;
      }
      saved = area.value;
      await showSaved(outcome);
      return true;
    });
  const back = async () => {
    const left = await leaveCurrentPage();
    // After a save the form is already back, with the result in the status line
    if (left === "clean" || left === "discarded") await freezePage(reload);
  };
  area.addEventListener("input", showState);
  root.replaceChildren(
    el("div", { className: "settings-text-page" }, [
      el("p", {
        className: "section-note",
        textContent:
          "The file as it is, comments included. API keys written in the file are visible here. Unknown keys are not accepted.",
      }),
      area,
      message,
      el("div", { className: "row" }, [
        button("Back to the Form", () => void back()),
        button("Save Text", () => void saveText(), "primary"),
      ]),
    ]),
  );
  textPage = { isDirty, save: saveText };
  dirty = false;
  saveButton.disabled = true;
  revertButton.disabled = true;
  textButton.disabled = true;
  showState();
}

function describeSaveError(e: unknown): string {
  const error = e as SaveError | string;
  if (typeof error === "string") return error;
  if (error.kind === "failed") return error.message;
  return error.errors.map((item) => `${item.path}: ${item.message}`).join("\n");
}

/** The file is written. Failing to read it back must not look like a failed save */
async function showSaved(outcome: SaveOutcome): Promise<void> {
  try {
    await reload();
    announceSaved(outcome);
  } catch (e) {
    setStatus(`Saved, but the file could not be read again: ${String(e)}`, "error");
  }
}

function announceSaved(outcome: SaveOutcome): void {
  const backup = outcome.backup ? ` The previous file was kept as ${outcome.backup}.` : "";
  if (outcome.restart_needed) {
    setStatus(`Saved.${backup} Font, theme and panes are applied; restart Astragal to apply the rest.`, "ok");
  } else {
    setStatus(`Saved and applied.${backup}`, "ok");
  }
  document.getElementById("settings-restart")!.hidden = !outcome.restart_needed;
}

/** @returns false if nothing was saved */
async function save(): Promise<boolean> {
  // The Save button is off then, but the question about unsaved changes offers Save too
  if (inputErrors.size > 0) {
    showPageWithError();
    updateSaveButton();
    return false;
  }
  if (snapshot.has_comments && !commentsConfirmed) {
    const name = snapshot.path.split(/[\\/]/).pop() ?? "config.yaml";
    const ok = await ask(
      `${name} has comments you wrote. Saving from Settings rewrites the file and removes them. ` +
        `A copy of the current file is kept as ${name}.bak if there is none yet.`,
      "Save Anyway",
    );
    if (!ok) return false;
    commentsConfirmed = true;
  }
  saveErrors.clear();
  saveButton.disabled = true;
  const request = {
    config: draft,
    override_command: overrideCommand,
    anthropic_api_key: secretChanges["ai_tools.anthropic.api_key"] ?? { action: "keep" },
    openai_api_key: secretChanges["ai_tools.openai.api_key"] ?? { action: "keep" },
  };
  try {
    return await freezePage(async () => {
      const outcome = await invoke<SaveOutcome>("settings_save", { request });
      dirty = false;
      await showSaved(outcome);
      return true;
    });
  } catch (e) {
    const error = e as SaveError | string;
    if (typeof error === "object" && error.kind === "invalid") {
      for (const item of error.errors) saveErrors.set(item.path, item.message);
      for (const render of fieldRenderers.values()) render();
      for (const update of usageUpdaters) update();
      showPageWithError();
      setStatus("Not saved: fix the highlighted fields.", "error");
    } else {
      setStatus(`Not saved: ${describeSaveError(e)}`, "error");
    }
    updateSaveButtonAfterError();
    return false;
  }
}

function updateSaveButtonAfterError(): void {
  saveButton.disabled = inputErrors.size > 0;
}

async function reload(): Promise<void> {
  snapshot = await invoke<Snapshot>("settings_snapshot");
  draft = structuredClone(snapshot.config ?? {});
  overrideCommand = snapshot.override_command;
  for (const key of Object.keys(secretChanges)) delete secretChanges[key];
  inputErrors.clear();
  saveErrors.clear();
  dirty = false;
  textPage = null;
  textButton.disabled = false;
  if (snapshot.error) {
    renderUnreadable();
    setStatus("The config file has an error.", "error");
  } else {
    renderForm();
    setStatus("");
    void detectTools();
  }
  updateSaveButton();
}

// ── Start ────────────────────────────────────────────────────────────────────

window.addEventListener("load", async () => {
  saveButton.addEventListener("click", () => void save());
  revertButton.addEventListener("click", () => void reload());
  textButton.addEventListener("click", () => void openTextEditor());
  document.getElementById("settings-open")!.addEventListener("click", () => {
    invoke("settings_open_file").catch((e: unknown) => setStatus(`Could not open the file: ${String(e)}`, "error"));
  });
  document.getElementById("settings-restart")!.addEventListener("click", async () => {
    if ((await leaveCurrentPage()) === "stay") return;
    if (await ask("Restart Astragal now? All open tabs and their shells are closed.", "Restart")) {
      invoke("settings_restart").catch((e: unknown) => setStatus(String(e), "error"));
    }
  });
  // While this listener exists Tauri keeps the window open and leaves closing to the page
  // (onCloseRequested destroys it unless prevented, which needs core:window:allow-destroy)
  getCurrentWindow()
    .onCloseRequested(async (event) => {
      if ((await leaveCurrentPage()) === "stay") event.preventDefault();
    })
    .catch((e: unknown) => console.error("astragal: cannot ask before the settings window closes", e));
  try {
    await reload();
  } catch (e) {
    setStatus(`Could not load the settings: ${String(e)}`, "error");
  }
  // Show the window only after the DOM is filled (the webview starts white). Not inside
  // requestAnimationFrame: WebKit stops frames for hidden pages, so it would never show.
  invoke("settings_window_ready").catch((e: unknown) => {
    console.error("astragal: failed to show the settings window", e);
  });
});
