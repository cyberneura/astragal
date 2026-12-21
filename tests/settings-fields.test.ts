// Tests for the pure parts of the Settings window (src/settings-fields.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  buildShortcut,
  canonicalKey,
  formatMap,
  KEY_GROUPS,
  askAiUses,
  getPath,
  isInUse,
  isOverridden,
  keyName,
  overrideYamlSnippet,
  parseBreakpoints,
  providerTool,
  parseLines,
  parseMap,
  parseShortcut,
  recordShortcut,
  setPath,
  toolAvailability,
  toolOn,
} from "../src/settings-fields.ts";

const key = (overrides: Partial<Parameters<typeof recordShortcut>[0]>) => ({
  key: "a",
  code: "KeyA",
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...overrides,
});

test("records modifiers in the config file's order", () => {
  const result = recordShortcut(key({ ctrlKey: true, altKey: true, metaKey: true, shiftKey: true }));
  assert.deepEqual(result, { kind: "shortcut", value: "Control+Option+Shift+Command+A" });
});

test("uses the physical key, not the typed character", () => {
  // Option+A types "å" on a US layout; the shortcut is still A
  assert.deepEqual(recordShortcut(key({ key: "å", altKey: true })), {
    kind: "shortcut",
    value: "Option+A",
  });
  assert.deepEqual(recordShortcut(key({ key: "!", code: "Digit1", shiftKey: true })), {
    kind: "shortcut",
    value: "Shift+1",
  });
});

test("waits while only modifiers are held", () => {
  assert.deepEqual(recordShortcut(key({ key: "Control", code: "ControlLeft", ctrlKey: true })), {
    kind: "pending",
  });
});

test("Escape cancels and Backspace clears when no modifier is held", () => {
  assert.deepEqual(recordShortcut(key({ key: "Escape", code: "Escape" })), { kind: "cancel" });
  assert.deepEqual(recordShortcut(key({ key: "Backspace", code: "Backspace" })), { kind: "clear" });
});

test("a plain key needs a modifier, but a function key does not", () => {
  assert.equal(recordShortcut(key({})).kind, "error");
  assert.deepEqual(recordShortcut(key({ key: "F5", code: "F5" })), { kind: "shortcut", value: "F5" });
});

test("the recorder refuses a key the picker does not offer", () => {
  // Arrange: the JIS yen key has no global-hotkey name
  const yen = key({ key: "¥", code: "IntlYen", ctrlKey: true });

  // Act
  const result = recordShortcut(yen);

  // Assert
  assert.equal(result.kind, "error");
});

test("the recorder still takes keys global-hotkey parses but the list leaves out", () => {
  assert.deepEqual(recordShortcut(key({ key: "PrintScreen", code: "PrintScreen", ctrlKey: true })), {
    kind: "shortcut",
    value: "Control+PrintScreen",
  });
  assert.deepEqual(recordShortcut(key({ key: "F24", code: "F24" })), { kind: "shortcut", value: "F24" });
});

test("the list leaves out Numpad = and Numpad Enter, which global-hotkey registers as E and Enter on Windows", () => {
  const names = KEY_GROUPS.flatMap((group) => group.keys.map((k) => k.name));
  assert.ok(!names.includes("NumpadEqual"));
  assert.ok(!names.includes("NumpadEnter"));
  // macOS keyboards have it, so Record still takes it
  assert.equal(recordShortcut(key({ key: "=", code: "NumpadEqual", ctrlKey: true })).kind, "shortcut");
});

test("the picker offers F1-F20 but not F21-F24", () => {
  // Arrange
  const names = KEY_GROUPS.flatMap((group) => group.keys.map((k) => k.name));

  // Act / Assert
  assert.ok(names.includes("F1"));
  assert.ok(names.includes("F20"));
  assert.ok(!names.includes("F21"));
});

test("a config value splits into toggles and key", () => {
  // Arrange / Act
  const parts = parseShortcut("Command+Shift+Option+Control+A");

  // Assert: the order follows the toggles, not the file
  assert.deepEqual(parts, { modifiers: ["Control", "Option", "Shift", "Command"], key: "A" });
});

test("other spellings in the file are read as the same keys and modifiers", () => {
  assert.deepEqual(parseShortcut("ctrl+alt+super+KeyQ"), {
    modifiers: ["Control", "Option", "Command"],
    key: "Q",
  });
  assert.deepEqual(parseShortcut("Cmd+Digit1"), { modifiers: ["Command"], key: "1" });
  assert.deepEqual(parseShortcut("Shift+up"), { modifiers: ["Shift"], key: "ArrowUp" });
  assert.deepEqual(parseShortcut("Control+,"), { modifiers: ["Control"], key: "Comma" });
  assert.deepEqual(parseShortcut("f5"), { modifiers: [], key: "F5" });
  assert.deepEqual(parseShortcut("Alt+Num7"), { modifiers: ["Option"], key: "Numpad7" });
});

test("CmdOrCtrl is shown as written, since it means a different key on each platform", () => {
  assert.deepEqual(parseShortcut("CmdOrCtrl+K"), { modifiers: [], key: "", raw: "CmdOrCtrl+K" });
});

test("a value global-hotkey would refuse or read differently is shown as written", () => {
  // Arrange: each one used to be shown as a different, valid-looking hotkey
  const values = ["Control+A+B", "Control+A+", "Control++A", "Control+A+Shift", "Hyper+A", "Control", "+", "Control+IntlYen"];

  // Act
  const parsed = values.map((value) => parseShortcut(value));

  // Assert
  assert.deepEqual(
    parsed.map((parts) => parts.raw),
    values,
  );
  assert.ok(parsed.every((parts) => parts.modifiers.length === 0 && parts.key === ""));
});

test("only whitespace both JS and Rust trim is trimmed", () => {
  // Rust trims U+0085 and keeps U+FEFF; JS does the opposite. Either way the value is shown as written
  assert.equal(parseShortcut("Shift+Ctrl\u0085+A").raw, "Shift+Ctrl\u0085+A");
  assert.equal(parseShortcut("\uFEFFControl+A").raw, "\uFEFFControl+A");
  assert.deepEqual(parseShortcut("  ctrl +  alt + a  "), { modifiers: ["Control", "Option"], key: "A" });
});

test("an empty value has no toggles and no key", () => {
  assert.deepEqual(parseShortcut(""), { modifiers: [], key: "" });
  assert.deepEqual(parseShortcut("  "), { modifiers: [], key: "" });
});

test("older names global-hotkey accepts are read as the same keys", () => {
  assert.deepEqual(parseShortcut("Alt+VolumeDown"), { modifiers: ["Option"], key: "AudioVolumeDown" });
  assert.deepEqual(parseShortcut("Alt+PauseBreak"), { modifiers: ["Option"], key: "Pause" });
  assert.deepEqual(recordShortcut(key({ key: "Unidentified", code: "MediaTrackPrev", ctrlKey: true })), {
    kind: "shortcut",
    value: "Control+MediaTrackPrevious",
  });
});

test("a key the picker does not offer is kept as written", () => {
  assert.equal(canonicalKey("MediaPlayPause"), "MediaPlayPause");
});

test("toggles and key join back in the config file's order", () => {
  assert.deepEqual(buildShortcut(["Command", "Control"], "A"), { ok: true, value: "Control+Command+A" });
});

test("a function key alone is allowed, other keys need a modifier", () => {
  assert.deepEqual(buildShortcut([], "F13"), { ok: true, value: "F13" });
  assert.equal(buildShortcut([], "A").ok, false);
});

test("modifiers without a key are an error, nothing at all disables", () => {
  assert.deepEqual(buildShortcut(["Shift"], ""), { ok: false, message: "Choose a key." });
  assert.deepEqual(buildShortcut([], ""), { ok: true, value: "" });
});

test("every value the picker can make round-trips through parseShortcut", () => {
  for (const group of KEY_GROUPS) {
    for (const { name } of group.keys) {
      // Arrange
      const built = buildShortcut(["Control", "Option"], name);
      assert.ok(built.ok);

      // Act
      const parts = parseShortcut(built.value);

      // Assert
      assert.deepEqual(parts, { modifiers: ["Control", "Option"], key: name }, name);
    }
  }
});

test("key names follow the global-hotkey spelling", () => {
  assert.equal(keyName("KeyZ"), "Z");
  assert.equal(keyName("Digit0"), "0");
  assert.equal(keyName("ArrowUp"), "ArrowUp");
  assert.equal(keyName("Comma"), "Comma");
});

test("lines are trimmed and blank lines dropped", () => {
  assert.deepEqual(parseLines(" -l \n\n-i\n"), ["-l", "-i"]);
});

test("maps keep everything after the first separator", () => {
  assert.deepEqual(parseMap("LANG=ja_JP.UTF-8\nOPTS=a=b\n", "="), {
    ok: true,
    value: { LANG: "ja_JP.UTF-8", OPTS: "a=b" },
  });
  assert.deepEqual(parseMap("background: #000000", ":"), {
    ok: true,
    value: { background: "#000000" },
  });
});

test("environment values are kept exactly, empty included", () => {
  assert.deepEqual(parseMap("EMPTY=\nPAD= a b \n", "="), {
    ok: true,
    value: { EMPTY: "", PAD: " a b " },
  });
});

test("malformed or duplicate map lines are errors", () => {
  assert.equal(parseMap("LANG", "=").ok, false);
  assert.equal(parseMap("=x", "=").ok, false);
  assert.equal(parseMap("A=1\nA=2", "=").ok, false);
  assert.equal(parseMap("background:", ":").ok, false);
});

test("maps format back to the same text", () => {
  const text = "LANG=C\nTERM=xterm";
  const parsed = parseMap(text, "=");
  assert.ok(parsed.ok);
  assert.equal(formatMap(parsed.value, "="), text);
});

test("a field is locked when it, a parent or a child is overridden", () => {
  const overridden = ["ai.api_key", "theme.background", "shell"];
  assert.ok(isOverridden("ai.api_key", overridden));
  assert.ok(isOverridden("theme", overridden));
  assert.ok(isOverridden("shell.env", overridden));
  assert.ok(!isOverridden("ai.model", overridden));
  assert.ok(!isOverridden("ai.api_key_extra", overridden));
});

test("paths read and write nested objects", () => {
  const root: Record<string, unknown> = { font: { size: 13 } };
  setPath(root, "font.size", 15);
  setPath(root, "window.main.width", 800);
  assert.equal(getPath(root, "font.size"), 15);
  assert.equal(getPath(root, "window.main.width"), 800);
  assert.equal(getPath(root, "missing.key"), undefined);
});

test("Ask AI fields are in use only while Ask AI is on with a listed provider", () => {
  const cli = askAiUses(["claude-code", "codex", "fm"]);
  const on = (provider: string) => ({ root: { ai: { enabled: true, provider } }, overridden: [] });
  assert.ok(cli(on("codex")));
  assert.ok(!cli(on("anthropic")));
  assert.ok(!cli({ root: { ai: { enabled: false, provider: "codex" } }, overridden: [] }));
  assert.ok(isInUse(undefined, on("anthropic")));
});

test("a tool is available when it is on and not reported missing", () => {
  const context = (enabled: boolean) => ({ root: { ai_tools: { codex: { enabled } } }, overridden: [] });
  const status = (state: "found" | "interactive" | "missing" | "unknown") => ({ state, message: "" });
  assert.deepEqual(toolAvailability("codex", context(true), undefined), { ok: true });
  assert.deepEqual(toolAvailability("codex", context(true), status("found")), { ok: true });
  assert.deepEqual(toolAvailability("codex", context(true), status("unknown")), { ok: true });
  assert.deepEqual(toolAvailability("codex", context(true), status("missing"), true), {
    ok: false,
    reason: "not installed",
  });
  assert.deepEqual(toolAvailability("codex", context(false), status("found")), {
    ok: false,
    reason: "turned off in Available AI Tools",
  });
  assert.ok(toolOn("codex")({ root: { ai_tools: { codex: { enabled: false } } }, overridden: ["ai_tools"] }));
});

test("a tool only an interactive shell finds is for agent chat only", () => {
  const context = { root: { ai_tools: { claude_code: { enabled: true } } }, overridden: [] };
  const status = { state: "interactive" as const, message: "" };
  assert.deepEqual(toolAvailability("claude_code", context, status, true), { ok: true });
  assert.deepEqual(toolAvailability("claude_code", context, status), {
    ok: false,
    reason: "found only by an interactive shell",
  });
});

test("feature providers map to their tools", () => {
  assert.equal(providerTool("claude-code"), "claude_code");
  assert.equal(providerTool("claude"), "claude_code");
  assert.equal(providerTool("openai"), "openai");
  assert.equal(providerTool("tooltip"), undefined);
});

test("the 1Password snippet nests every part of the path", () => {
  assert.equal(
    overrideYamlSnippet("ai_tools.anthropic.api_key"),
    'ai_tools:\n  anthropic:\n    api_key: "<paste the API key here>"\n',
  );
  assert.equal(overrideYamlSnippet("ai.api_key"), 'ai:\n  api_key: "<paste the API key here>"\n');
});

test("a condition on an overridden key counts as met", () => {
  const context = { root: { ai: { enabled: false, provider: "codex" } }, overridden: ["ai.enabled"] };
  assert.ok(askAiUses(["codex"])(context));
  assert.ok(!askAiUses(["anthropic"])(context));
  assert.ok(askAiUses(["anthropic"])({ ...context, overridden: ["ai"] }));
});

test("parseBreakpoints reads comma or space separated pane breakpoints", () => {
  // Act
  const parsed = parseBreakpoints(" 1500, 2500 3500 ", 3);
  const empty = parseBreakpoints("  ", 3);

  // Assert
  assert.deepEqual(parsed, { ok: true, value: [1500, 2500, 3500] });
  assert.deepEqual(empty, { ok: true, value: [] });
});

test("parseBreakpoints rejects what the config would refuse", () => {
  // Act
  const notNumber = parseBreakpoints("1500, wide", 3);
  const fraction = parseBreakpoints("1500.5", 3);
  const zero = parseBreakpoints("0", 3);
  const tooMany = parseBreakpoints("1, 2, 3, 4", 3);
  const descending = parseBreakpoints("2000, 1000", 3);
  const duplicate = parseBreakpoints("1000, 1000", 3);

  // Assert
  for (const result of [notNumber, fraction, zero, tooMany, descending, duplicate]) {
    assert.equal(result.ok, false);
  }
  assert.match(tooMany.ok ? "" : tooMany.message, /Up to 3/);
  assert.match(descending.ok ? "" : descending.message, /ascending/);
});
