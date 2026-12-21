import { invoke } from "@tauri-apps/api/core";
import type { Session } from "./terminal";
import { canPaste, canSuggest } from "./command-suggest-state";

// ── Suggesting the next command to type (↓ key, CYBERNEURA-DEV-1393) ─────────
//
// Pressing ↓ at an empty shell prompt sends the recent completed commands and their output (up to `context_turns`) to the
// provider, and pastes the one-line command it returns at the prompt. **Enter is not sent** — the user
// looks at it and decides whether to run it. Replies containing newlines or control characters are
// rejected on the Rust side (parse_reply in command_suggest.rs).
//
// ↓ is intercepted only when OSC 133 tells us we are at a prompt (only the main zsh that
// shell_integration.rs sets up) and nothing has been typed at that prompt yet. ↓ after going back through
// history with ↑ or typing characters is passed to the shell as is (moving forward through history).
// It is also passed through while the alternate buffer (vim etc.) is showing.
//
// The reply is discarded if, while waiting, the user types, leaves the prompt, switches tabs (even back),
// starts an IME conversion, or moves focus away from the terminal
// (told apart by the TerminalContext revision and by cancelCommandSuggest on tab switch).
//
// Used only in the main window (initialized from main.ts). Only the main zsh emits OSC 133 boundaries.
// When command_suggest.enabled in the config is false, the key is not intercepted.
//
// Unknown: when zsh puts a line into the edit buffer with `print -z` or zle-line-init, there is no input
// to xterm, so that line looks like an "empty prompt" (the suggestion is inserted at its cursor).
// Conversely, automatic replies to terminal queries while the prompt is drawn count as input, so ↓ is
// not intercepted at that prompt (the safe side).

export interface CommandSuggestConfig {
  enabled: boolean;
  context_turns: number;
}

let config: CommandSuggestConfig;
let blacklist: string[] = [];
let getActiveSession: () => Session | undefined;
let status: HTMLElement;
let statusTimer: number | undefined;
/** The request in flight. Pressing ↓ repeatedly in the same tab still makes only one */
let pending: { session: Session; seq: number } | null = null;
let requestSeq = 0;
/** Whether an IME conversion is in progress, tracked by the textarea's compositionstart / end */
let composing = false;

export function initCommandSuggest(
  container: HTMLElement,
  suggestConfig: CommandSuggestConfig,
  agentChatBlacklist: string[],
  activeSession: () => Session | undefined,
): void {
  if (!suggestConfig.enabled) {
    return;
  }
  config = suggestConfig;
  blacklist = agentChatBlacklist;
  getActiveSession = activeSession;

  status = document.createElement("div");
  status.id = "command-suggest-status";
  status.hidden = true;
  status.setAttribute("aria-live", "polite");
  container.appendChild(status);

  // xterm's listeners are on the textarea, so receive it first in the capture phase and stop it
  document.addEventListener("keydown", handleKeydown, true);
  document.addEventListener("compositionstart", () => { composing = true; }, true);
  document.addEventListener("compositionend", () => { composing = false; }, true);
}

/** Discard the pending suggestion. Called on tab switch (so a stale one is not pasted after coming back) */
export function cancelCommandSuggest(): void {
  if (pending === null) {
    return;
  }
  pending = null;
  requestSeq++;
  hideStatus();
}

function handleKeydown(e: KeyboardEvent): void {
  if (e.key !== "ArrowDown" || e.shiftKey || e.altKey || e.ctrlKey || e.metaKey) {
    return;
  }
  // WebKit sends keys during a conversion with keyCode 229
  if (composing || e.isComposing || e.keyCode === 229) {
    return;
  }
  const session = getActiveSession();
  if (!session || e.target !== session.terminal.textarea) {
    return;
  }
  const context = session.context;
  if (!canSuggest({
    exited: session.exited,
    alternateBuffer: session.terminal.buffer.active.type === "alternate",
    atPrompt: context.atPrompt,
    dirty: context.dirty,
  })) {
    return;
  }
  e.preventDefault();
  e.stopPropagation();
  if (pending?.session === session) {
    return;
  }
  void requestSuggestion(session);
}

async function requestSuggestion(session: Session): Promise<void> {
  const context = session.context;
  const revision = context.revision;
  const seq = ++requestSeq;
  pending = { session, seq };
  const shared = context.snapshot(config.context_turns, blacklist);
  showStatus("Suggesting the next command…", false);
  try {
    const command = await invoke<string | null>("command_suggest_generate", {
      cwd: context.workingDirectory,
      turns: shared.turns,
    });
    if (seq !== requestSeq) {
      return;
    }
    const pasteable = !composing && document.activeElement === session.terminal.textarea && canPaste({
      active: session === getActiveSession(),
      exited: session.exited,
      alternateBuffer: session.terminal.buffer.active.type === "alternate",
      atPrompt: context.atPrompt,
      dirty: context.dirty,
      revision: context.revision,
    }, revision);
    if (!pasteable) {
      // Typed, left the prompt, or switched tabs while waiting. Discard silently
      hideStatus();
      return;
    }
    if (!command) {
      showStatus("No suggestion.", false, 2000);
      return;
    }
    hideStatus();
    session.userInteracted = true;
    // Send it as a paste (with bracketed paste it does not turn into key bindings). Enter is not sent
    session.terminal.paste(command);
  } catch (error) {
    if (seq === requestSeq) {
      showStatus(`Command suggestion failed: ${String(error)}`, true, 6000);
    }
  } finally {
    if (pending?.seq === seq) {
      pending = null;
    }
  }
}

function showStatus(text: string, isError: boolean, hideAfterMs?: number): void {
  window.clearTimeout(statusTimer);
  status.textContent = text;
  status.classList.toggle("error", isError);
  status.hidden = false;
  if (hideAfterMs !== undefined) {
    statusTimer = window.setTimeout(hideStatus, hideAfterMs);
  }
}

function hideStatus(): void {
  window.clearTimeout(statusTimer);
  status.hidden = true;
}
