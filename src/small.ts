import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { applyTerminalBackground, loadConfig, showStartupError } from "./terminal";
import { initTabs } from "./tabs";
import { applyPlatformClass } from "./platform";
import { initMouseIntegration } from "./mouse-integration";

applyPlatformClass();

const terminalsContainer = document.getElementById("terminals")!;
const arrow = document.getElementById("arrow")!;

/**
 * Align the popover's arrow with the tray icon (Rust measures the position).
 *
 * On macOS it appears below the menu bar, so the arrow is on the top edge. On Windows with the taskbar at
 * the bottom it appears above the icon, so the arrow goes on the bottom edge pointing down (`side: "above"`).
 *
 * The event is sent before show(), but delivery to the webview is asynchronous, so it can
 * arrive after the window is shown. To avoid appearing at the previous position and then jumping,
 * the arrow is not drawn until the value arrives, and is removed when the window is hidden.
 */
async function trackAnchor(): Promise<void> {
  // The bare listen() registers the target as Any, so emit_to's filtering would not apply
  await getCurrentWebviewWindow().listen<{ arrow_x: number; side: "below" | "above" }>(
    "small-window-anchor",
    ({ payload }) => {
      document.documentElement.style.setProperty("--arrow-x", `${payload.arrow_x}px`);
      document.documentElement.classList.toggle("popover-above", payload.side === "above");
      arrow.classList.add("anchored");
    },
  );

  // Events for a show that happened right after startup, before subscribing, have been missed.
  // If it is visible, ask for them to be sent again.
  await invoke("request_small_anchor");

  // Where hiding cannot be detected, the previous arrow only remains until the position arrives on the
  // next show, so failing to get this does no real harm.
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      arrow.classList.remove("anchored");
    }
  });
}

window.addEventListener("load", async () => {
  // The arrow is not required to start the terminal, so initialization continues even if this fails.
  // The position would never arrive again, so only in this case show the arrow at its default position.
  try {
    await trackAnchor();
  } catch (e) {
    console.error("Failed to subscribe to the anchor event:", e);
    arrow.classList.add("anchored");
  }

  try {
    const config = await loadConfig();
    applyTerminalBackground(config);
    await initTabs(
      {
        tabContainer: document.getElementById("tabs")!,
        terminalsContainer,
        newTabButton: document.getElementById("new-tab")!,
      },
      config,
    );
    initMouseIntegration(document.getElementById("mouse-toggle") as HTMLButtonElement).catch(console.error);
  } catch (e) {
    showStartupError(terminalsContainer, e);
  }
});
