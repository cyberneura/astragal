import type { Terminal } from "xterm";
import { WebglAddon } from "xterm-addon-webgl";
import { fixWebglRenderer } from "./webgl-fixes";

type RenderCore = { _core?: { _renderService?: { handleFocus?(): void } } };

let supported: boolean | undefined;

/**
 * Whether WebGL2 runs on a real GPU here. Software rendering (some VMs and remote desktops) is slower
 * than xterm's DOM renderer, so it does not count.
 */
function isSupported(): boolean {
  if (supported === undefined) {
    const gl = document.createElement("canvas").getContext("webgl2", { failIfMajorPerformanceCaveat: true });
    // WebKit before Safari 16 draws the addon's output wrongly. The addon refuses it by looking for
    // "Safari" in the user agent, which WKWebView does not have, so check a feature added in 16
    supported = gl !== null && CSS.supports("container-type", "inline-size");
    freeContext(gl);
  }
  return supported;
}

/** Contexts otherwise stay alive until garbage collection and count towards the browser's limit of 16 */
function freeContext(gl: WebGL2RenderingContext | null): void {
  gl?.getExtension("WEBGL_lose_context")?.loseContext();
}

/**
 * Draw the terminal with WebGL instead of the DOM. Call after open().
 * Returns how to go back to the DOM renderer, or null when WebGL cannot be used.
 */
export function attachWebgl(terminal: Terminal, onLost: () => void): (() => void) | null {
  if (!isSupported()) {
    return null;
  }
  const canvases = (): HTMLCanvasElement[] => [...(terminal.element?.querySelectorAll("canvas") ?? [])];
  const before = new Set(canvases());
  const addon = new WebglAddon();
  try {
    terminal.loadAddon(addon);
  } catch (e) {
    console.warn("WebGL is unavailable; drawing with the DOM:", e);
    canvases().filter((canvas) => !before.has(canvas)).forEach((canvas) => canvas.remove());
    return null;
  }
  const stopBlinking = fixWebglRenderer(addon, terminal);
  // The addon also adds a 2D canvas for link underlines, for which getContext("webgl2") is null
  const canvas = canvases().find((c) => !before.has(c) && c.getContext("webgl2") !== null);
  // The addon's own onContextLoss waits 3 seconds for a restore, with the terminal blank meanwhile
  canvas?.addEventListener("webglcontextlost", onLost);
  return () => {
    canvas?.removeEventListener("webglcontextlost", onLost);
    stopBlinking();
    addon.dispose();
    freeContext(canvas?.getContext("webgl2") ?? null);
    if (document.activeElement === terminal.textarea) {
      // The new DOM renderer does not know that the terminal has focus, and its cursor would not blink
      (terminal as unknown as RenderCore)._core?._renderService?.handleFocus?.();
    }
  };
}

/**
 * Keep the character width close to the font's own. The renderer cuts it down to whole device pixels, which on
 * a 1x display squeezes 13px Menlo from 7.8 to 7 pixels; one extra device pixel rounds it to the nearest instead.
 * Call before every fit: the width depends on the font, the display and the renderer in use.
 */
export function roundCellWidth(terminal: Terminal, webgl: boolean): void {
  const core = (terminal as unknown as { _core?: { _charSizeService?: { width?: number } } })._core;
  const width = (core?._charSizeService?.width ?? 0) * window.devicePixelRatio;
  // Despite the name, xterm adds letterSpacing in device pixels
  const extra = webgl && width - Math.floor(width) >= 0.5 ? 1 : 0;
  if (terminal.options.letterSpacing !== extra) {
    terminal.options.letterSpacing = extra;
  }
}
