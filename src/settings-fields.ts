// Pure helpers for the Settings window (settings.ts). No DOM or Tauri imports, so
// `pnpm test:settings` can run them under node.

/** A key event, reduced to what the hotkey recorder needs. */
export interface KeyLike {
  key: string;
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

export type RecordResult =
  | { kind: "shortcut"; value: string }
  | { kind: "pending" }
  | { kind: "cancel" }
  | { kind: "clear" }
  | { kind: "error"; message: string };

const MODIFIER_KEYS = new Set(["Control", "Alt", "Shift", "Meta", "OS", "AltGraph", "CapsLock", "Fn"]);

/** The modifiers in the order config.yaml writes them ("Control+Option+Shift+Command+A"). */
export const MODIFIERS = ["Control", "Option", "Shift", "Command"] as const;
export type Modifier = (typeof MODIFIERS)[number];

export interface KeyGroup {
  label: string;
  keys: Array<{ name: string; label: string }>;
}

const named = (pairs: Array<[string, string]>) => pairs.map(([name, label]) => ({ name, label }));
const plain = (names: string[]) => names.map((name) => ({ name, label: name }));

/**
 * The keys a hotkey can end with, named as global-hotkey parses them. F21-F24 parse, but
 * global-hotkey has no macOS key code for them, so they would register and never fire.
 */
export const KEY_GROUPS: KeyGroup[] = [
  { label: "Letters", keys: plain("ABCDEFGHIJKLMNOPQRSTUVWXYZ".split("")) },
  { label: "Digits", keys: plain("0123456789".split("")) },
  { label: "Function keys", keys: plain(Array.from({ length: 20 }, (_, i) => `F${i + 1}`)) },
  {
    label: "Editing and navigation",
    keys: named([
      ["Space", "Space"],
      ["Enter", "Enter"],
      ["Tab", "Tab"],
      ["Escape", "Escape"],
      ["Backspace", "Backspace"],
      ["Delete", "Delete"],
      ["Insert", "Insert"],
      ["Home", "Home"],
      ["End", "End"],
      ["PageUp", "Page Up"],
      ["PageDown", "Page Down"],
      ["ArrowUp", "↑ Up"],
      ["ArrowDown", "↓ Down"],
      ["ArrowLeft", "← Left"],
      ["ArrowRight", "→ Right"],
    ]),
  },
  {
    label: "Symbols",
    keys: named([
      ["Minus", "-  Minus"],
      ["Equal", "=  Equal"],
      ["BracketLeft", "[  Left bracket"],
      ["BracketRight", "]  Right bracket"],
      ["Backslash", "\\  Backslash"],
      ["Semicolon", ";  Semicolon"],
      ["Quote", "'  Quote"],
      ["Backquote", "`  Backquote"],
      ["Comma", ",  Comma"],
      ["Period", ".  Period"],
      ["Slash", "/  Slash"],
    ]),
  },
  {
    label: "Numpad",
    keys: [
      ...Array.from({ length: 10 }, (_, i) => ({ name: `Numpad${i}`, label: `Numpad ${i}` })),
      ...named([
        ["NumpadAdd", "Numpad +"],
        ["NumpadSubtract", "Numpad -"],
        ["NumpadMultiply", "Numpad *"],
        ["NumpadDivide", "Numpad /"],
        ["NumpadDecimal", "Numpad ."],
      ]),
    ],
  },
];

/**
 * Keys global-hotkey also parses but the list leaves out, because only some platforms can
 * register them (F21-F24, Scroll Lock and Pause on Windows only). Record still takes them,
 * as it did before the list existed. NumpadEqual and NumpadEnter are here because global-hotkey
 * 0.8.0 registers them on Windows as E and as the main Enter key, so picking them there would take
 * Ctrl+E or Ctrl+Enter (etc.) from every app.
 */
const OTHER_KEYS = [
  "NumpadEqual",
  "NumpadEnter",
  "CapsLock",
  "F21",
  "F22",
  "F23",
  "F24",
  "PrintScreen",
  "ScrollLock",
  "Pause",
  "NumLock",
  "AudioVolumeDown",
  "AudioVolumeUp",
  "AudioVolumeMute",
  "MediaPlay",
  "MediaPause",
  "MediaPlayPause",
  "MediaStop",
  "MediaTrackNext",
  "MediaTrackPrevious",
];

const LISTED_KEYS = KEY_GROUPS.flatMap((group) => group.keys.map((key) => key.name));
const KEY_NAMES = new Map([...LISTED_KEYS, ...OTHER_KEYS].map((name) => [name.toUpperCase(), name]));

/** Other spellings global-hotkey accepts for the same keys. */
const KEY_ALIASES: Record<string, string> = {
  UP: "ArrowUp",
  DOWN: "ArrowDown",
  LEFT: "ArrowLeft",
  RIGHT: "ArrowRight",
  ESC: "Escape",
  "-": "Minus",
  "=": "Equal",
  "[": "BracketLeft",
  "]": "BracketRight",
  "\\": "Backslash",
  ";": "Semicolon",
  "'": "Quote",
  "`": "Backquote",
  ",": "Comma",
  ".": "Period",
  "/": "Slash",
  NUMPADPLUS: "NumpadAdd",
  NUMADD: "NumpadAdd",
  NUMPLUS: "NumpadAdd",
  NUMSUBTRACT: "NumpadSubtract",
  NUMMULTIPLY: "NumpadMultiply",
  NUMDIVIDE: "NumpadDivide",
  NUMDECIMAL: "NumpadDecimal",
  NUMEQUAL: "NumpadEqual",
  NUMENTER: "NumpadEnter",
  VOLUMEDOWN: "AudioVolumeDown",
  VOLUMEUP: "AudioVolumeUp",
  VOLUMEMUTE: "AudioVolumeMute",
  PAUSEBREAK: "Pause",
  MEDIATRACKPREV: "MediaTrackPrevious",
};

const NEEDS_MODIFIER = "Use at least one modifier (Control, Option, Shift or Command), or a function key.";

/** Whether the key list offers the key. */
export function isListedKey(name: string): boolean {
  return LISTED_KEYS.includes(name);
}

/** Whether global-hotkey can parse the key (spelled as the picker and the recorder write it). */
function isParsableKey(name: string): boolean {
  return KEY_NAMES.get(name.toUpperCase()) === name;
}

/**
 * The picker's name for a key written in the config file ("KeyA", "a", "Up", ","). A key
 * global-hotkey does not know comes back as written, so it is shown and kept, not dropped.
 */
export function canonicalKey(token: string): string {
  const upper = token.toUpperCase();
  const letter = /^KEY([A-Z])$/.exec(upper);
  if (letter) return letter[1];
  const digit = /^DIGIT(\d)$/.exec(upper);
  if (digit) return digit[1];
  const numpad = /^NUM(\d)$/.exec(upper);
  if (numpad) return `Numpad${numpad[1]}`;
  return KEY_NAMES.get(upper) ?? KEY_ALIASES[upper] ?? token;
}

/**
 * CmdOrCtrl is not read: global-hotkey makes it Command on macOS and Control on Windows,
 * and rewriting it as one of them would change the hotkey on the other platform.
 */
function modifierOf(token: string): Modifier | null {
  switch (token.toUpperCase()) {
    case "CONTROL":
    case "CTRL":
      return "Control";
    case "OPTION":
    case "ALT":
      return "Option";
    case "SHIFT":
      return "Shift";
    case "COMMAND":
    case "CMD":
    case "SUPER":
      return "Command";
    default:
      return null;
  }
}

export interface ShortcutParts {
  modifiers: Modifier[];
  key: string;
  /** The value as written, when the toggles and the list cannot show it as it is. */
  raw?: string;
}

/** Only the whitespace JS and Rust (global-hotkey) both trim, so neither drops what the other keeps. */
function trimAscii(text: string): string {
  return text.replace(/^[ \t\r\n]+|[ \t\r\n]+$/g, "");
}

/**
 * Splits a config value into the toggles and the key. An empty value has neither. A value the
 * toggles cannot show exactly (an empty token, two keys, a key before a modifier, CmdOrCtrl, a key
 * global-hotkey does not know) comes back as `raw`, so the screen never shows a different hotkey
 * than the one that is saved.
 */
export function parseShortcut(value: string): ShortcutParts {
  const text = trimAscii(value);
  if (text === "") return { modifiers: [], key: "" };
  const tokens = text.split("+").map(trimAscii);
  const key = canonicalKey(tokens.pop() ?? "");
  const held = new Set<Modifier>();
  for (const token of tokens) {
    const modifier = modifierOf(token);
    if (!modifier) return { modifiers: [], key: "", raw: text };
    held.add(modifier);
  }
  if (!isParsableKey(key)) return { modifiers: [], key: "", raw: text };
  return { modifiers: MODIFIERS.filter((name) => held.has(name)), key };
}

export type BuiltShortcut = { ok: true; value: string } | { ok: false; message: string };

/** Joins the toggles and the key back into a config value. Nothing chosen disables the hotkey. */
export function buildShortcut(modifiers: readonly Modifier[], key: string): BuiltShortcut {
  const ordered = MODIFIERS.filter((name) => modifiers.includes(name));
  if (key === "") {
    return ordered.length === 0 ? { ok: true, value: "" } : { ok: false, message: "Choose a key." };
  }
  if (ordered.length === 0 && !isFunctionKey(key)) return { ok: false, message: NEEDS_MODIFIER };
  return { ok: true, value: [...ordered, key].join("+") };
}

function isFunctionKey(key: string): boolean {
  return /^F\d{1,2}$/.test(key);
}

/**
 * Turns a keydown into a global shortcut string in the format config.yaml uses
 * ("Control+Option+Command+A"). The key comes from `code` (the physical key), which is
 * what the global-hotkey crate registers, so the result does not depend on the layout.
 */
export function recordShortcut(event: KeyLike): RecordResult {
  const modifiers = [
    event.ctrlKey ? "Control" : "",
    event.altKey ? "Option" : "",
    event.shiftKey ? "Shift" : "",
    event.metaKey ? "Command" : "",
  ].filter(Boolean);
  if (MODIFIER_KEYS.has(event.key) || event.code === "" || event.code === "Unidentified") {
    return { kind: "pending" };
  }
  if (modifiers.length === 0) {
    if (event.key === "Escape") return { kind: "cancel" };
    if (event.key === "Backspace" || event.key === "Delete") return { kind: "clear" };
  }
  const key = canonicalKey(keyName(event.code));
  if (!isParsableKey(key)) {
    return { kind: "error", message: `${key} cannot be used for a global hotkey. Choose another key.` };
  }
  if (modifiers.length === 0 && !isFunctionKey(key)) {
    return { kind: "error", message: NEEDS_MODIFIER };
  }
  return { kind: "shortcut", value: [...modifiers, key].join("+") };
}

/** "KeyA" -> "A", "Digit1" -> "1"; other codes ("F5", "Space", "ArrowUp", "Comma") as they are. */
export function keyName(code: string): string {
  const letter = /^Key([A-Z])$/.exec(code);
  if (letter) return letter[1];
  const digit = /^Digit(\d)$/.exec(code);
  if (digit) return digit[1];
  return code;
}

/** One entry per non-empty line, trimmed. */
export function parseLines(text: string): string[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "");
}

export type ParsedNumbers = { ok: true; value: number[] } | { ok: false; message: string };

/**
 * Parses pane breakpoints ("1500, 3000"). Commas or spaces separate the values; an empty
 * field is an empty list (never split). The rules match the Rust side's `validate`.
 */
export function parseBreakpoints(text: string, max: number): ParsedNumbers {
  const values = text
    .split(/[\s,]+/)
    .filter((part) => part !== "")
    .map(Number);
  if (values.some((value) => !Number.isInteger(value) || value <= 0)) {
    return { ok: false, message: "Use whole numbers greater than 0." };
  }
  if (values.length > max) {
    return { ok: false, message: `Up to ${max} values.` };
  }
  if (values.some((value, i) => i > 0 && value <= values[i - 1])) {
    return { ok: false, message: "List the values in ascending order." };
  }
  return { ok: true, value: values };
}

export type ParsedMap = { ok: true; value: Record<string, string> } | { ok: false; message: string };

/**
 * Parses "NAME<separator>value" lines into a map. The first separator splits; the value
 * keeps everything after it (so values may contain the separator). Duplicate names are an
 * error rather than "last wins", so a typo does not silently drop a line.
 *
 * Environment variables (`=`) keep their value exactly, including spaces and an empty
 * value (`EMPTY=` is a valid variable). Theme entries (`:`) are trimmed and need a value.
 */
export function parseMap(text: string, separator: "=" | ":"): ParsedMap {
  const value: Record<string, string> = {};
  const lines = text.split("\n");
  const exact = separator === "=";
  for (let index = 0; index < lines.length; index++) {
    const raw = lines[index];
    if (raw.trim() === "") continue;
    const line = exact ? raw.replace(/^\s+/, "") : raw.trim();
    const at = line.indexOf(separator);
    if (at <= 0) {
      return { ok: false, message: `Line ${index + 1}: write it as name${exact ? "=" : ": "}value.` };
    }
    const name = line.slice(0, at).trim();
    const entry = exact ? line.slice(at + 1) : line.slice(at + 1).trim();
    if (name === "" || (!exact && entry === "")) {
      return { ok: false, message: `Line ${index + 1}: both the name and the value are needed.` };
    }
    if (Object.prototype.hasOwnProperty.call(value, name)) {
      return { ok: false, message: `Line ${index + 1}: ${name} appears more than once.` };
    }
    value[name] = entry;
  }
  return { ok: true, value };
}

export function formatMap(map: Record<string, string>, separator: "=" | ":"): string {
  const glue = separator === "=" ? "=" : ": ";
  return Object.entries(map)
    .map(([name, value]) => `${name}${glue}${value}`)
    .join("\n");
}

/**
 * Whether a field is controlled by config_override_command. `overridden` holds the dotted
 * leaf paths the command printed. A field is locked when it, one of its parents, or one of
 * its children is overridden (a map such as `theme` is edited as a whole).
 */
export function isOverridden(path: string, overridden: readonly string[]): boolean {
  return overridden.some(
    (key) => key === path || key.startsWith(`${path}.`) || path.startsWith(`${key}.`),
  );
}

export function getPath(root: unknown, path: string): unknown {
  let node: unknown = root;
  for (const part of path.split(".")) {
    if (node === null || typeof node !== "object") return undefined;
    node = (node as Record<string, unknown>)[part];
  }
  return node;
}

/**
 * The draft and the keys `config_override_command` overrides. The window does not see the
 * overridden values, so a condition on an overridden key counts as met (never grey out a
 * field that may be in use).
 */
export interface UsageContext {
  root: unknown;
  overridden: readonly string[];
}

/** When a field is read. Fields without a condition always are. */
export type UsedWhen = (context: UsageContext) => boolean;

export function isInUse(usedWhen: UsedWhen | undefined, context: UsageContext): boolean {
  return !usedWhen || usedWhen(context);
}

function valueIs(context: UsageContext, path: string, test: (value: unknown) => boolean): boolean {
  return isOverridden(path, context.overridden) || test(getPath(context.root, path));
}

/** A feature is on (`<prefix>.enabled`) and uses one of these providers (`<prefix>.provider`). */
function featureUses(context: UsageContext, prefix: string, providers: readonly string[]): boolean {
  return (
    valueIs(context, `${prefix}.enabled`, (value) => value === true) &&
    valueIs(context, `${prefix}.provider`, (value) => typeof value === "string" && providers.includes(value))
  );
}

/** Ask AI is on and uses one of these providers. */
export function askAiUses(providers: readonly string[]): UsedWhen {
  return (context) => featureUses(context, "ai", providers);
}

/** The tools of Available AI Tools (keys of `ai_tools`). */
export type ToolId = "claude_code" | "codex" | "fm" | "anthropic" | "openai";

/**
 * Whether a CLI tool was found (`settings_detect_tools`). `interactive`: only an interactive
 * login shell finds it, so only agent chat (started through one) can use it. `unknown`: the
 * lookup did not finish, which greys out nothing.
 */
export interface ToolStatus {
  state: "found" | "interactive" | "missing" | "unknown";
  message: string;
}

/** The tool is turned on in Available AI Tools. */
export function toolOn(tool: ToolId): UsedWhen {
  return (context) => valueIs(context, `ai_tools.${tool}.enabled`, (value) => value === true);
}

/** The tool a provider value of a feature uses (`agent_chat.provider` says `claude`). */
export function providerTool(provider: string): ToolId | undefined {
  switch (provider) {
    case "claude":
    case "claude-code":
      return "claude_code";
    case "codex":
    case "fm":
    case "anthropic":
    case "openai":
      return provider;
    default:
      return undefined;
  }
}

export type Availability = { ok: true } | { ok: false; reason: string };

/**
 * Whether a feature can use the tool: it is turned on, and a CLI tool was not reported missing.
 * `forAgentChat`: agent chat starts the CLI through an interactive shell, so `interactive` is
 * enough for it. A missing API key is not checked here: the window cannot see the environment.
 */
export function toolAvailability(
  tool: ToolId,
  context: UsageContext,
  status: ToolStatus | undefined,
  forAgentChat = false,
): Availability {
  if (!toolOn(tool)(context)) return { ok: false, reason: "turned off in Available AI Tools" };
  if (status?.state === "missing") return { ok: false, reason: "not installed" };
  if (status?.state === "interactive" && !forAgentChat) {
    return { ok: false, reason: "found only by an interactive shell" };
  }
  return { ok: true };
}

export function setPath(root: Record<string, unknown>, path: string, value: unknown): void {
  const parts = path.split(".");
  let node = root;
  for (const part of parts.slice(0, -1)) {
    const next = node[part];
    if (next === null || typeof next !== "object") {
      node[part] = {};
    }
    node = node[part] as Record<string, unknown>;
  }
  node[parts[parts.length - 1]] = value;
}

/** The YAML to put in 1Password for one secret, ready to paste into a note or field. */
export function overrideYamlSnippet(path: string): string {
  const parts = path.split(".");
  return parts
    .map((part, depth) => {
      const indent = "  ".repeat(depth);
      return depth === parts.length - 1 ? `${indent}${part}: "<paste the API key here>"\n` : `${indent}${part}:\n`;
    })
    .join("");
}

export const OP_READ_EXAMPLE = 'op read "op://<vault>/<item>/<field>"';
