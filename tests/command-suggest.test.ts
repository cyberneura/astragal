// Tests for the next-command suggestion decisions (src/command-suggest-state.ts) (CYBERNEURA-DEV-1393).
import assert from "node:assert/strict";
import { test } from "node:test";
import { canPaste, canSuggest } from "../src/command-suggest-state.ts";

const atEmptyPrompt = { exited: false, alternateBuffer: false, atPrompt: true, dirty: false };

test("Down is taken only at an empty shell prompt", () => {
  assert.equal(canSuggest(atEmptyPrompt), true);
  // After typing something or going back in history with ↑, pass ↓ to the shell's history navigation
  assert.equal(canSuggest({ ...atEmptyPrompt, dirty: true }), false);
  // While a command is running, or a shell whose boundaries are unknown
  assert.equal(canSuggest({ ...atEmptyPrompt, atPrompt: false }), false);
  // vim / less, etc.
  assert.equal(canSuggest({ ...atEmptyPrompt, alternateBuffer: true }), false);
  assert.equal(canSuggest({ ...atEmptyPrompt, exited: true }), false);
});

test("a suggestion is pasted only into the same untouched prompt", () => {
  const state = { ...atEmptyPrompt, active: true, revision: 7 };
  assert.equal(canPaste(state, 7), true);
  // Typed while waiting / the prompt changed
  assert.equal(canPaste({ ...state, revision: 8 }, 7), false);
  assert.equal(canPaste({ ...state, dirty: true }, 7), false);
  // Switched tabs
  assert.equal(canPaste({ ...state, active: false }, 7), false);
  assert.equal(canPaste({ ...state, atPrompt: false }, 7), false);
});
