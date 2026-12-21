import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { Session } from "./terminal";
import { IS_WINDOWS } from "./platform";

// ── Drop to Remote (scp) ─────────────────────────────────────────────────────
//
// When the active tab is connected over ssh, files dropped onto the window are sent to that host with
// scp (CYBERNEURA-DEV-1177). Whether it is ssh, the destination and the scp arguments are decided by Rust
// (remote_drop.rs) from the pty's foreground process. This module only handles the look and the confirmation.
//
// - When a drag enters, ask for the destination and show the drop zone only for ssh
// - Dropping does not send; a confirmation dialog shows the destination, the files and the target directory
// - When sending, pass the key of the confirmed connection to Rust. If ssh exited or reconnected during
//   the confirmation, Rust refuses (the display label lacks differences such as -o HostName, so it is not compared)
//
// Dropping onto a tab that is not ssh does nothing (as before).
// Like the search bar there is one per window, and its state is kept in module variables.

interface DropTarget {
  label: string;
  /** Value used to compare connection identity (Rust's SshTarget::identity). Returned as is when sending */
  key: string;
}

/** Number of file names listed in the dialog. Beyond that, only the count is shown */
const LISTED_FILES_MAX = 5;
/** Time from finishing the send until the dialog closes */
const DONE_CLOSE_MS = 1200;

let getActiveSession: () => Session | undefined;
let activatePaneAt: (x: number, y: number) => void;
/** The tab asked about showing the drop zone. Ask again if the drag moves to another pane */
let zoneTabId: number | null = null;
let zone: HTMLElement;
let zoneLabel: HTMLElement;
let dialog: HTMLElement;
let dialogTitle: HTMLElement;
let fileList: HTMLElement;
let dirInput: HTMLInputElement;
let note: HTMLElement;
let copyButton: HTMLButtonElement;
let cancelButton: HTMLButtonElement;

/** Number of each drag. A reply to the query that arrives after the next drag is discarded */
let dragSeq = 0;
/** The destination being confirmed. null once the dialog is closed */
let pending: { tabId: number; key: string; paths: string[] } | null = null;
let busy = false;

/**
 * @param activateAt Activates the pane under the given point (CSS px). When split, this makes
 *   the pane under the cursor the drop target
 */
export async function initRemoteDrop(
  container: HTMLElement,
  activeSession: () => Session | undefined,
  activateAt: (x: number, y: number) => void,
): Promise<void> {
  getActiveSession = activeSession;
  activatePaneAt = activateAt;
  buildZone(container);
  buildDialog(container);
  try {
    await getCurrentWebview().onDragDropEvent(({ payload }) => {
      switch (payload.type) {
        case "enter":
          pointAt(payload.position);
          void showZoneIfRemote(++dragSeq);
          break;
        case "over":
          pointAt(payload.position);
          if (!pending && (getActiveSession()?.id ?? null) !== zoneTabId) {
            zone.hidden = true;
            void showZoneIfRemote(++dragSeq);
          }
          break;
        case "leave":
          dragSeq++;
          zone.hidden = true;
          break;
        case "drop":
          pointAt(payload.position);
          dragSeq++;
          zone.hidden = true;
          void confirmDrop(payload.paths);
          break;
      }
    });
  } catch (e) {
    // The terminal works even if drops cannot be received, so initialization is not stopped
    console.error("Failed to subscribe to drag-and-drop events:", e);
  }
}

/**
 * Tauri passes the position as a PhysicalPosition, but the unit differs per OS. macOS's wry
 * passes draggingLocation's points as is (tauri-runtime-wry just wraps it without converting), so
 * dividing by the scale would put it at half the position on Retina and point at another pane. Windows'
 * WebView2 gives client-coordinate pixels, so only those are converted to CSS px.
 * Panes are not changed while the confirmation dialog is shown.
 */
function pointAt(position: { x: number; y: number }): void {
  if (pending) {
    return;
  }
  const scale = IS_WINDOWS ? window.devicePixelRatio : 1;
  activatePaneAt(position.x / scale, position.y / scale);
}

function buildZone(container: HTMLElement): void {
  zone = document.createElement("div");
  zone.id = "drop-zone";
  zone.hidden = true;
  zoneLabel = document.createElement("div");
  zoneLabel.className = "drop-zone-label";
  zone.appendChild(zoneLabel);
  container.appendChild(zone);
}

function buildDialog(container: HTMLElement): void {
  dialog = document.createElement("div");
  dialog.id = "drop-dialog";
  dialog.hidden = true;
  dialog.setAttribute("role", "dialog");
  dialog.setAttribute("aria-modal", "true");

  const panel = document.createElement("div");
  panel.className = "drop-panel";

  dialogTitle = document.createElement("div");
  dialogTitle.className = "drop-title";

  fileList = document.createElement("ul");
  fileList.className = "drop-files";

  const dirLabel = document.createElement("label");
  dirLabel.className = "drop-dir";
  dirLabel.textContent = "Remote directory";
  dirInput = document.createElement("input");
  dirInput.type = "text";
  dirInput.className = "drop-dir-input";
  dirInput.spellcheck = false;
  dirInput.autocomplete = "off";
  dirLabel.appendChild(dirInput);

  note = document.createElement("div");
  note.className = "drop-note";
  note.setAttribute("aria-live", "polite");

  const buttons = document.createElement("div");
  buttons.className = "drop-buttons";
  cancelButton = document.createElement("button");
  cancelButton.type = "button";
  cancelButton.className = "drop-button";
  cancelButton.textContent = "Cancel";
  copyButton = document.createElement("button");
  copyButton.type = "button";
  copyButton.className = "drop-button primary";
  copyButton.textContent = "Copy";
  buttons.append(cancelButton, copyButton);

  panel.append(dialogTitle, fileList, dirLabel, note, buttons);
  dialog.appendChild(panel);
  container.appendChild(dialog);

  cancelButton.addEventListener("click", closeDialog);
  copyButton.addEventListener("click", () => void upload());
  dialog.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      closeDialog();
    } else if (e.key === "Enter" && !e.isComposing && e.target === dirInput) {
      e.preventDefault();
      void upload();
    }
  });
}

async function remoteTarget(tabId: number): Promise<DropTarget | null> {
  try {
    return await invoke<DropTarget | null>("remote_drop_target", { tabId });
  } catch (e) {
    console.error("Failed to inspect the tab for drag-and-drop:", e);
    return null;
  }
}

async function showZoneIfRemote(seq: number): Promise<void> {
  const session = getActiveSession();
  zoneTabId = session?.id ?? null;
  if (!session || pending) {
    return;
  }
  const target = await remoteTarget(session.id);
  if (!target || seq !== dragSeq) {
    return;
  }
  zoneLabel.textContent = `Drop to copy to ${target.label}`;
  zone.hidden = false;
}

async function confirmDrop(paths: string[]): Promise<void> {
  const session = getActiveSession();
  if (!session || pending || paths.length === 0) {
    return;
  }
  // Recheck with the destination at drop time (ssh may have exited during the drag)
  const target = await remoteTarget(session.id);
  if (!target) {
    return;
  }
  pending = { tabId: session.id, key: target.key, paths };
  const count = paths.length === 1 ? "1 item" : `${paths.length} items`;
  dialogTitle.textContent = `Copy ${count} to ${target.label}?`;
  fileList.replaceChildren(
    ...paths.slice(0, LISTED_FILES_MAX).map((path) => {
      const item = document.createElement("li");
      item.textContent = path.split(/[\\/]/).filter(Boolean).pop() ?? path;
      item.title = path;
      return item;
    }),
  );
  if (paths.length > LISTED_FILES_MAX) {
    const more = document.createElement("li");
    more.className = "more";
    more.textContent = `and ${paths.length - LISTED_FILES_MAX} more`;
    fileList.appendChild(more);
  }
  dirInput.value = "~";
  setNote("Copied with scp. Needs key or agent authentication (passwords cannot be entered).");
  setBusy(false);
  dialog.hidden = false;
  dirInput.focus();
  dirInput.select();
}

async function upload(): Promise<void> {
  if (!pending || busy) {
    return;
  }
  const request = pending;
  setBusy(true);
  setNote("Copying…");
  try {
    await invoke("remote_drop_upload", {
      tabId: request.tabId,
      expected: request.key,
      paths: request.paths,
      remoteDir: dirInput.value,
    });
    if (pending !== request) {
      return;
    }
    setNote("Copied.");
    setTimeout(() => {
      if (pending === request) {
        closeDialog();
      }
    }, DONE_CLOSE_MS);
  } catch (e) {
    if (pending !== request) {
      return;
    }
    setBusy(false);
    setNote(String(e), true);
  }
}

function setBusy(value: boolean): void {
  busy = value;
  copyButton.disabled = value;
  dirInput.disabled = value;
}

function setNote(text: string, error = false): void {
  note.textContent = text;
  note.classList.toggle("error", error);
}

/** Close. Can be closed even while sending (scp is not stopped; its result is discarded) */
function closeDialog(): void {
  pending = null;
  busy = false;
  dialog.hidden = true;
  getActiveSession()?.terminal.focus();
}
