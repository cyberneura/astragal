import type { CloseQuestion } from "./close-question";

// ── Asking before a busy tab is closed (CYBERNEURA-DEV-1663) ─────────────────
//
// One modal <dialog> per window. It remembers the tab it asks about by id, so whatever happens to the
// tabs meanwhile, only that tab is closed. If that tab goes away on its own (the shell exits), tabs.ts
// dismisses the question.
//
// Focus goes to the dialog itself, not to a button: the user may still be typing for the shell when a
// slipped Cmd+W opens it, and a focused Close button would take the next space as a click.

interface Pending {
  tabId: number;
  close: () => void;
}

let dialog: HTMLDialogElement | undefined;
let title: HTMLElement;
let tabName: HTMLElement;
let details: HTMLElement;
let pending: Pending | null = null;
let restoreFocus: () => void = () => {};

/** @param focusTerminal Called after the question is gone, if the focus went nowhere */
export function initCloseConfirm(focusTerminal: () => void): void {
  restoreFocus = focusTerminal;
}

/** While it is open, tabs.ts leaves its key bindings alone (a modal dialog does not stop keydown on document) */
export function isCloseConfirmOpen(): boolean {
  return pending !== null;
}

/** @returns false if this WebView has no modal dialogs (WebKit before Safari 15.4) and nothing was asked */
export function askToClose(tabId: number, label: string, question: CloseQuestion, close: () => void): boolean {
  const box = dialog ?? buildDialog();
  if (typeof box.showModal !== "function") {
    return false;
  }
  title.textContent = question.title;
  tabName.textContent = `Tab: ${label}`;
  details.replaceChildren(
    ...question.details.map((text) => {
      const line = document.createElement("p");
      line.textContent = text;
      return line;
    }),
  );
  if (!box.open) {
    box.showModal();
  }
  pending = { tabId, close };
  box.focus();
  return true;
}

/** Drop the question when its tab is gone */
export function dismissCloseConfirm(tabId: number): void {
  if (pending?.tabId === tabId) {
    finish(false);
  }
}

function finish(close: boolean): void {
  const answered = pending;
  if (!answered) {
    return;
  }
  pending = null;
  dialog?.close();
  if (close) {
    answered.close();
  }
  // The browser gives the focus back to where it was. A tab closed meanwhile cannot take it
  if (!document.activeElement || document.activeElement === document.body) {
    restoreFocus();
  }
}

function buildDialog(): HTMLDialogElement {
  const box = document.createElement("dialog");
  box.id = "close-confirm";
  box.tabIndex = -1;
  box.setAttribute("aria-labelledby", "close-confirm-title");

  title = document.createElement("div");
  title.id = "close-confirm-title";
  title.className = "drop-title";
  tabName = document.createElement("div");
  tabName.className = "drop-note";
  details = document.createElement("div");
  details.className = "close-confirm-details";

  const buttons = document.createElement("div");
  buttons.className = "drop-buttons";
  const button = (text: string, close: boolean): HTMLButtonElement => {
    const node = document.createElement("button");
    node.type = "button";
    node.className = close ? "drop-button primary" : "drop-button";
    node.textContent = text;
    node.addEventListener("click", () => finish(close));
    return node;
  };
  buttons.append(button("Cancel", false), button("Close", true));

  box.append(title, details, tabName, buttons);
  // Esc
  box.addEventListener("cancel", (e) => {
    e.preventDefault();
    finish(false);
  });
  // Closed some other way: never leave the key bindings switched off. The event comes later than
  // close(), when the next question may already be open
  box.addEventListener("close", () => {
    if (!box.open) {
      finish(false);
    }
  });
  box.addEventListener("keydown", (e) => {
    // On a focused button, Enter is that button's click
    if (e.key === "Enter" && !e.repeat && !e.isComposing && e.keyCode !== 229 && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      finish(true);
    }
  });
  document.body.appendChild(box);
  dialog = box;
  return box;
}
