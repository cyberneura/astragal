import { openUrl } from "@tauri-apps/plugin-opener";
import type { IDisposable, ILink, ILinkProvider, Terminal } from "xterm";
import { WebLinksAddon } from "xterm-addon-web-links";
import { primaryModifierHeld } from "./platform";

// ── Cmd key state ─────────────────────────────────────────────────────────────
//
// Like macOS Terminal.app / iTerm2, URLs are treated as links only while Cmd is held. While it is not
// held there is no underline or pointer cursor, so the appearance matches whether a click will open
// it. Plain clicks and drags stay as selection.
//
// One pressed state per webview is enough, so it lives in the module. The windows (main /
// small) are separate webviews, so each has its own.
//
// On Windows, Ctrl is checked instead of Cmd (platform.ts). Read "Cmd" below accordingly.

type MetaHeldListener = (held: boolean) => void;

let metaHeld = false;
let watchingMetaKey = false;
const metaHeldListeners = new Set<MetaHeldListener>();

function setMetaHeld(held: boolean): void {
  if (metaHeld === held) {
    return;
  }
  metaHeld = held;
  metaHeldListeners.forEach((listener) => listener(held));
}

function watchMetaKey(): void {
  if (watchingMetaKey) {
    return;
  }
  watchingMetaKey = true;

  // xterm stops key events at its input textarea, so the bubble phase misses them.
  // mousemove is watched too because, when the pointer enters from outside the window with Cmd held,
  // no keydown arrives.
  const sync = (event: KeyboardEvent | MouseEvent): void =>
    setMetaHeld(primaryModifierHeld(event));
  window.addEventListener("keydown", sync, true);
  window.addEventListener("keyup", sync, true);
  window.addEventListener("mousemove", sync, true);

  // Leaving the app with Cmd+Tab or Cmd+H means keyup never arrives. If it is still treated as held
  // when we come back, clicking would open a link even though Cmd has been released.
  window.addEventListener("blur", () => setMetaHeld(false));
}

// ── Providing links ──────────────────────────────────────────────────────────

/**
 * Use the link provider that WebLinksAddon creates as is, and only toggle its decorations with Cmd.
 *
 * Detecting URLs, and joining URLs that soft-wrap across lines, is done by the addon's
 * LinkComputer (it joins the lines around the wrap before applying the regex, and returns ranges
 * spanning several lines). This structure avoids rewriting that logic here.
 */
class MetaKeyLinkProvider implements ILinkProvider {
  private _links: ILink[] = [];

  constructor(private readonly _inner: ILinkProvider) {}

  public provideLinks(y: number, callback: (links: ILink[] | undefined) => void): void {
    this._inner.provideLinks(y, (links) => {
      this._links = links ?? [];
      this._links.forEach((link) => {
        link.decorations = { underline: metaHeld, pointerCursor: metaHeld };
      });
      callback(links);
    });
  }

  /**
   * Match the hovered link's decorations to the current Cmd state. xterm replaces the hovered link's
   * decorations with accessors and watches them (Linkifier2), so writing them later is reflected
   * in the underline and cursor immediately. Assigning to a link that is not hovered does nothing.
   */
  public syncDecorations(held: boolean): void {
    this._links.forEach((link) => {
      if (link.decorations) {
        link.decorations.underline = held;
        link.decorations.pointerCursor = held;
      }
    });
  }
}

/**
 * Get the link provider that WebLinksAddon registers.
 *
 * The addon does not expose the provider (its typings only export WebLinksAddon), so we
 * replace the terminal's registerLinkProvider while activating and receive it there.
 * activate is synchronous, so the replacement is confined to the duration of the call.
 */
function createWebLinkProvider(
  terminal: Terminal,
  handler: (event: MouseEvent, uri: string) => void,
): ILinkProvider {
  let provider: ILinkProvider | undefined;
  const capture = terminal as Terminal & {
    registerLinkProvider: (registered: ILinkProvider) => IDisposable;
  };

  capture.registerLinkProvider = (registered: ILinkProvider): IDisposable => {
    provider = registered;
    return { dispose: () => {} };
  };
  try {
    new WebLinksAddon(handler).activate(terminal);
  } finally {
    // Deleting the own property we added makes the class implementation visible again
    delete (capture as Partial<Terminal>).registerLinkProvider;
  }

  if (!provider) {
    throw new Error("WebLinksAddon registered no link provider");
  }
  return provider;
}

/**
 * Cmd+left-click hands the link to the default browser.
 *
 * xterm's default handler uses window.open, but WKWebView returns null for new-window requests
 * unless a delegate handles them. Tauri does not set that delegate by default, so
 * window.open opens nothing in this webview. Go through the opener plugin.
 */
function openLink(event: MouseEvent, uri: string): void {
  if (!primaryModifierHeld(event) || event.button !== 0) {
    return;
  }
  openUrl(uri).catch((error: unknown) => {
    console.error(`astragal: could not open ${uri}`, error);
  });
}

/**
 * Add URL links to the terminal. Disposing the return value removes them.
 */
export function enableLinks(terminal: Terminal): IDisposable {
  watchMetaKey();

  // Treat OSC 8 hyperlinks (as emitted by ls --hyperlink or gh) the same way. xterm's
  // default handler shows confirm() and then calls window.open, so in this webview only the
  // confirmation appears and nothing opens. xterm always decorates these, so Cmd cannot turn that off.
  terminal.options.linkHandler = { activate: openLink };

  const provider = new MetaKeyLinkProvider(createWebLinkProvider(terminal, openLink));
  const registration = terminal.registerLinkProvider(provider);
  const listener: MetaHeldListener = (held) => provider.syncDecorations(held);
  metaHeldListeners.add(listener);

  return {
    dispose: () => {
      metaHeldListeners.delete(listener);
      registration.dispose();
      terminal.options.linkHandler = null;
    },
  };
}
