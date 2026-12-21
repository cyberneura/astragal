// Mouse integration ON / OFF (CYBERNEURA-DEV-1262).
//
// There is one state for the whole app, held by Rust (`mouse_integration.rs`). Whether it is toggled from the
// tab bar button, the tray menu or the app menu (View on macOS), Rust sends
// `mouse-integration-changed` to all windows, and it is applied to every tab here.
// How mouse reports and the wheel are stopped is in `mouse-gate.ts`.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { IDisposable, Terminal } from "xterm";
import { attachWheelGuard, MouseGate } from "./mouse-gate";

const CHANGED_EVENT = "mouse-integration-changed";

let enabled = true;
const gates = new Set<MouseGate>();
const terminals = new Set<Terminal>();
let button: HTMLButtonElement | null = null;

/**
 * While OFF, stop xterm from sending cursor-moving arrow keys to the pty on Option+click.
 * xterm reads this option on every mouseup, so toggling takes effect immediately.
 * true when ON is xterm's default. If startSession ever sets this option, change this to match
 */
function applyAltClick(terminal: Terminal): void {
  terminal.options.altClickMovesCursor = enabled;
}

/** Make a tab's terminal subject to ON / OFF. Call after open() */
export function attachMouseIntegration(terminal: Terminal): IDisposable {
  // These two work with the public API alone, so even if the MouseGate below cannot be attached, the wheel
  // in a buffer without scrollback and Option+click are stopped (mouse reports the app requested are not)
  const releaseWheel = attachWheelGuard(terminal, () => enabled);
  applyAltClick(terminal);
  terminals.add(terminal);
  const release = (): void => {
    releaseWheel();
    terminals.delete(terminal);
  };
  // xterm's private CoreMouseService. If its shape is not as expected, MouseGate.attach returns null
  const service = (terminal as unknown as { _core?: { coreMouseService?: unknown } })._core?.coreMouseService;
  const gate = MouseGate.attach(service, enabled);
  if (!gate) {
    console.warn("astragal: mouse reports cannot be turned off (xterm internals changed)");
    return { dispose: release };
  }
  gates.add(gate);
  return {
    dispose() {
      release();
      gates.delete(gate);
      gate.dispose();
    },
  };
}

function apply(next: boolean): void {
  enabled = next;
  gates.forEach((gate) => gate.setEnabled(next));
  terminals.forEach(applyAltClick);
  renderButton();
}

function renderButton(): void {
  if (!button) {
    return;
  }
  button.setAttribute("aria-pressed", String(enabled));
  button.classList.toggle("off", !enabled);
  button.title = enabled
    ? "Mouse integration: on (apps receive clicks). Click to turn off and select text with the mouse"
    : "Mouse integration: off (drag selects text). Click to turn on";
}

const MOUSE_ICON =
  '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.3">' +
  '<rect x="4" y="1.5" width="8" height="13" rx="4"/><path d="M8 1.5v4.5M4 6h8"/>' +
  '<path class="mouse-off-slash" d="M2 14L14 2"/></svg>';

/**
 * Read the state from Rust and subscribe to changes. The buttons (in main's and small's tab bars) toggle it
 */
export async function initMouseIntegration(toggle: HTMLButtonElement | null): Promise<void> {
  button = toggle;
  if (button) {
    button.innerHTML = MOUSE_ICON;
    // Do not take focus away from the terminal's input on press. If it did, keys would not reach the
    // shell until the terminal was clicked again
    button.addEventListener("mousedown", (e) => e.preventDefault());
    button.addEventListener("click", () => {
      invoke("set_mouse_integration", { enabled: !enabled }).catch(console.error);
    });
  }
  // The window's listen is used instead of the bare listen() to match the other subscriptions.
  // Rust sends with emit (all targets), so it arrives either way
  await getCurrentWebviewWindow().listen<boolean>(CHANGED_EVENT, ({ payload }) => apply(payload));
  try {
    apply(await invoke<boolean>("mouse_integration"));
  } catch (e) {
    console.error("Failed to read the mouse integration state:", e);
    renderButton();
  }
}
