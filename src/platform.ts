// ── Platform ─────────────────────────────────────────────────────────────────
//
// The only distribution targets are macOS and Windows, so we only check whether it is Windows (WebView2).
// WebView2's UA contains "Windows NT". Anything else is treated as macOS.

export const IS_WINDOWS = navigator.userAgent.includes("Windows");

/**
 * The modifier key for app shortcuts and URL clicks: Cmd on macOS, Ctrl on Windows.
 * On Windows, the shortcuts that operate tabs and fonts use Ctrl+Shift so they do not collide
 * with the shell's keys (Ctrl+W etc.) (tabs.ts).
 */
export function primaryModifierHeld(e: KeyboardEvent | MouseEvent): boolean {
  return IS_WINDOWS ? e.ctrlKey : e.metaKey;
}

/** How shortcuts are written in tooltips and the like */
export function shortcutLabel(mac: string, windows: string): string {
  return IS_WINDOWS ? windows : mac;
}

/** Mark the html element so CSS can switch the look per OS */
export function applyPlatformClass(): void {
  document.documentElement.classList.toggle("platform-windows", IS_WINDOWS);
}
