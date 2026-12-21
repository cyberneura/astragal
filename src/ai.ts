import { invoke } from "@tauri-apps/api/core";
import type { Session } from "./terminal";

// ── Ask AI (Cmd+I) ───────────────────────────────────────────────────────────
//
// Type what you want to do and press Enter: it generates a one-line shell command and shows it in the bar.
// Press Enter again to paste it at the prompt of the tab the bar was opened on.
// **Neither step sends Enter to the pty** — the user looks at it and decides whether to run it.
// Replies containing newlines or control characters are rejected on the Rust side (parse_reply in ai.rs).
//
// It is shown once before pasting because the paste target is not necessarily a shell prompt.
// All we can check is that it is not the alternate buffer (= not a full-screen app such as vim); an
// interactive program, or vim configured not to use the alternate screen, receives it as raw key input.
//
// The target tab and the selected text are fixed when the bar is opened. The bar is closed when the tab
// switches (`syncAiWithActiveTab`), so we never send another tab's selection or paste into a tab that
// is not visible.
//
// When ai.enabled in the config is false, the bar is not created and Cmd+I does nothing.
// Like the search bar there is one per window, and its state is kept in module variables.

type Suggestion = { kind: "command"; text: string } | { kind: "message"; text: string };

let bar: HTMLElement | undefined;
let input: HTMLInputElement;
let note: HTMLElement;
let getActiveSession: () => Session | undefined;
/** The tab the bar was opened on. Both the request's context and the paste target are this tab */
let target: Session | null = null;
/** The selection when the bar was opened. Sent with the request (the bar shows that it will be sent) */
let selection = "";
/** The suggestion being shown and the request text that produced it. Editing the request discards it */
let proposal: { request: string; command: string } | null = null;
/** Number of the request in flight. Late replies arriving after closing or resending are discarded */
let requestSeq = 0;
let busy = false;

export function initAi(
  container: HTMLElement,
  enabled: boolean,
  activeSession: () => Session | undefined,
): void {
  if (!enabled) {
    return;
  }
  getActiveSession = activeSession;

  bar = document.createElement("div");
  bar.id = "ai-bar";
  bar.hidden = true;

  input = document.createElement("input");
  input.type = "text";
  input.className = "ai-input";
  input.placeholder = "Describe a command (Enter to ask, Esc to close)";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.setAttribute("aria-label", "Ask AI for a shell command");

  note = document.createElement("div");
  note.className = "ai-note";
  note.setAttribute("aria-live", "polite");

  bar.append(input, note);
  container.appendChild(bar);

  input.addEventListener("keydown", handleKeydown);
  input.addEventListener("input", () => {
    if (proposal && input.value.trim() !== proposal.request) {
      proposal = null;
      showIntro();
    }
  });
}

export function isAiOpen(): boolean {
  return bar !== undefined && !bar.hidden;
}

/** Open the bar. The tab and the selection (if any) at this moment become the target of the request */
export function openAi(): void {
  if (!bar) {
    return;
  }
  if (bar.hidden) {
    const session = getActiveSession();
    if (!session) {
      return;
    }
    target = session;
    selection = session.terminal.getSelection();
    proposal = null;
    bar.hidden = false;
    showIntro();
  }
  input.focus();
  input.select();
}

export function closeAi(): void {
  if (!bar || bar.hidden) {
    return;
  }
  bar.hidden = true;
  requestSeq++;
  setBusy(false);
  target = null;
  selection = "";
  proposal = null;
  showNote("", false);
  getActiveSession()?.terminal.focus();
}

/** Call when the active tab changes. Closes the bar if it is no longer on the tab it was opened on */
export function syncAiWithActiveTab(): void {
  if (isAiOpen() && getActiveSession() !== target) {
    closeAi();
  }
}

function handleKeydown(e: KeyboardEvent): void {
  // Enter / Esc that commit an IME conversion are not request actions
  if (e.isComposing) {
    return;
  }
  if (e.key === "Escape") {
    e.preventDefault();
    closeAi();
  } else if (e.key === "Enter") {
    e.preventDefault();
    if (proposal && input.value.trim() === proposal.request) {
      insertProposal();
    } else {
      void ask();
    }
  }
}

async function ask(): Promise<void> {
  const request = input.value.trim();
  if (!request || busy || !target) {
    return;
  }
  const seq = ++requestSeq;
  proposal = null;
  setBusy(true);
  showNote("Asking…", false);
  try {
    const suggestion = await invoke<Suggestion>("ai_suggest_command", {
      request,
      selection: selection || null,
    });
    if (seq !== requestSeq) {
      return;
    }
    if (suggestion.kind === "message") {
      showNote(suggestion.text, true);
      return;
    }
    proposal = { request, command: suggestion.text };
    showNote(`${suggestion.text}\nEnter to type this into the prompt (it will not run)`, false);
  } catch (error) {
    if (seq === requestSeq) {
      showNote(String(error), true);
    }
  } finally {
    if (seq === requestSeq) {
      setBusy(false);
    }
  }
}

function insertProposal(): void {
  const session = target;
  if (!proposal || !session) {
    return;
  }
  if (session !== getActiveSession()) {
    // syncAiWithActiveTab should have closed it already, but never type into a tab that is not visible
    closeAi();
    return;
  }
  if (session.exited) {
    showNote("The shell in this tab has exited.", true);
    return;
  }
  // Typing while vim / less etc. is showing would become key presses for that app
  if (session.terminal.buffer.active.type === "alternate") {
    showNote("A full-screen program is running in this tab, so nothing was typed in.", true);
    return;
  }
  // Send it as a paste. If the shell has bracketed paste enabled, it receives a string rather than
  // character-by-character key input, so it does not turn into key bindings.
  // It is only inserted at the cursor and does not clear the line being typed (clearing with Ctrl+U etc.
  // could do something else depending on the shell's key bindings)
  session.userInteracted = true;
  session.terminal.paste(proposal.command);
  input.value = "";
  closeAi();
}

function showIntro(): void {
  showNote(selection ? "The selected text will be sent with your request." : "", false);
}

function setBusy(value: boolean): void {
  busy = value;
  bar?.classList.toggle("busy", value);
}

function showNote(text: string, isError: boolean): void {
  note.textContent = text;
  note.hidden = text === "";
  note.classList.toggle("error", isError);
}
