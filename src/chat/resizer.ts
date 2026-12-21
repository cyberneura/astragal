// Dragging the divider between the chat pane and the terminal (main window only).
//
// The chat width is kept in logical points and stored in localStorage (same width next time). Opening widens
// the window by that width and closing shrinks it back by the same amount (chat_window.rs), so opening and
// closing does not change the terminal width. Dragging only changes the split within the window.

const STORAGE_KEY = "astragal.chat.width";
/** Narrower than this and the header controls do not fit */
export const MIN_CHAT_WIDTH = 280;
/** Minimum width left for the terminal */
export const MIN_TERMINAL_WIDTH = 200;

/**
 * Chat width when the divider is moved to the pointer position, clamped to both minimum widths
 * (when the window is narrower than the two minimums combined, the terminal side is cut first).
 */
export function chatWidthAt(pointerX: number, workspaceLeft: number, workspaceWidth: number): number {
  const width = workspaceLeft + workspaceWidth - pointerX;
  const max = Math.max(MIN_CHAT_WIDTH, workspaceWidth - MIN_TERMINAL_WIDTH);
  return Math.round(Math.min(max, Math.max(MIN_CHAT_WIDTH, width)));
}

/**
 * Chat width when opening. Without a saved width (first time), half the terminal (the ratio after opening
 * becomes terminal 2 : chat 1, the same as the old fixed ratio).
 */
export function initialChatWidth(stored: string | null, terminalWidth: number): number {
  const saved = Number(stored);
  if (stored !== null && Number.isFinite(saved) && saved >= MIN_CHAT_WIDTH) {
    return Math.round(saved);
  }
  return Math.max(MIN_CHAT_WIDTH, Math.round(terminalWidth / 2));
}

export function storedChatWidth(): string | null {
  try {
    return localStorage.getItem(STORAGE_KEY);
  } catch {
    return null;
  }
}

/** Write the width to a CSS variable on #workspace. Styled by --chat-width in pane.css */
export function applyChatWidth(workspace: HTMLElement, width: number): void {
  workspace.style.setProperty("--chat-width", `${width}px`);
}

/** Create the divider element and place it right before the chat pane */
export function attachChatResizer(workspace: HTMLElement, pane: HTMLElement): HTMLElement {
  const handle = document.createElement("div");
  handle.className = "chat-resizer";
  handle.setAttribute("role", "separator");
  handle.setAttribute("aria-orientation", "vertical");
  handle.setAttribute("aria-label", "Resize the agent chat");
  handle.hidden = true;
  pane.before(handle);

  handle.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    handle.setPointerCapture(e.pointerId);
    document.body.classList.add("chat-resizing");
    const move = (event: PointerEvent) => {
      const rect = workspace.getBoundingClientRect();
      applyChatWidth(workspace, chatWidthAt(event.clientX, rect.left, rect.width));
    };
    const end = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
      handle.removeEventListener("lostpointercapture", end);
      document.body.classList.remove("chat-resizing");
      try {
        localStorage.setItem(STORAGE_KEY, String(Math.round(pane.getBoundingClientRect().width)));
      } catch {
        // Even if saving fails, the dragged width is kept for the life of this window
      }
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
    // Capture can be released without pointerup / pointercancel. Without this the
    // chat-resizing class would stay, and its pointer-events: none would never be undone
    handle.addEventListener("lostpointercapture", end);
  });
  return handle;
}
