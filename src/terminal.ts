import { TerminalContext } from "./chat/context";
import { CommandMarks } from "./command-marks";
import type { AgentChatConfig } from "./chat/pane";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { Terminal } from "xterm";
import type { IDisposable, ITheme } from "xterm";
import { FitAddon } from "xterm-addon-fit";
import { ImageAddon } from "xterm-addon-image";
import type { SearchAddon } from "xterm-addon-search";
import { Unicode11Addon } from "xterm-addon-unicode11";
import { keepImageTiles, scaleImage } from "./image-tiles";
import { enableLinks } from "./links";
import { attachMouseIntegration } from "./mouse-integration";
import { IS_WINDOWS } from "./platform";
import { createSearchAddon } from "./search";
import type { TabSummaryConfig } from "./tab-summary";
import type { CommandSuggestConfig } from "./command-suggest";

// ── Types ────────────────────────────────────────────────────────────────────

export interface AppConfig {
  font: { family: string; size: number };
  terminal: { close_on_exit: boolean; confirm_close: boolean };
  theme: Record<string, string>;
  shell_name: string;
  config_path: string;
  warning: string | null;
  /** Whether to offer Ask AI (Cmd+I) (ai.ts) */
  ai_enabled: boolean;
  /** Automatic tab names and summaries (tab-summary.ts) */
  tab_summary: TabSummaryConfig;
  command_suggest: CommandSuggestConfig;
  agent_chat: AgentChatConfig;
  /** Boundaries for splitting the terminal area into panes (gridFor in pane-layout.ts) */
  panes: { column_breakpoints: number[]; row_breakpoints: number[] };
  home_directory: string;
}

export interface Session {
  id: number;
  context: TerminalContext;
  terminal: Terminal;
  fitAddon: FitAddon;
  /** Cmd+F search. Used from the search bar (search.ts) */
  search: SearchAddon;
  /** Registration for Cmd+clicking URLs. Removed when the tab is closed */
  links: IDisposable;
  /** Registration as a Mouse integration ON / OFF target (mouse-integration.ts). Removed when the tab is closed */
  mouse: IDisposable;
  /** Where the prompts and the last command's output are (command-marks.ts) */
  marks: CommandMarks;
  closeOnExit: boolean;
  /** Whether this tab has ever received user input. Used to decide whether to close it on exit */
  userInteracted: boolean;
  /** Whether the shell's exit has been handled. Handled only once even if the exit notice arrives twice */
  exited: boolean;
  /** Closes the tab when the shell exits, or says why it stays. Registered with setSessionExitHandler */
  onExit?: () => string | null;
}

const DEFAULT_THEME: ITheme = {
  // Same color as the tab bar. The whole window is painted this color so there is no seam
  background: "#111111",
  foreground: "#e6e6e6",
  cursor: "#ffffff",
  selectionBackground: "#3a4a6b",
  // black is used for box-drawing lines and comments. Lifted just enough not to vanish on #111
  black: "#4d4d4d",
  red: "#ff5f5a",
  green: "#38e07b",
  yellow: "#ffd23f",
  blue: "#4fa8ff",
  magenta: "#ff6ac1",
  cyan: "#34e2e2",
  white: "#d8d8d8",
  brightBlack: "#6f6f6f",
  brightRed: "#ff8a85",
  brightGreen: "#6bff9e",
  brightYellow: "#ffe066",
  brightBlue: "#7cc4ff",
  brightMagenta: "#ff96d8",
  brightCyan: "#66f4f4",
  brightWhite: "#ffffff",
};

// ── State ────────────────────────────────────────────────────────────────────

const sessions = new Map<number, Session>();
/** Where output that arrives before create_terminal returns the id is kept */
const pendingOutput = new Map<number, Uint8Array[]>();
/** Same as above. With a command that exits immediately, the exit arrives before registration */
const pendingExit = new Set<number>();
/**
 * Tabs that were closed explicitly. Output and exit events still arrive from the pty cleanup after closing,
 * so they are kept to tell them apart from "not registered yet" and discard them.
 * Never removed (ids are not reused, so each closed tab costs just one number).
 */
const closedSessions = new Set<number>();
let ptyEvents: Promise<void> | null = null;

// ── Encoding ─────────────────────────────────────────────────────────────────
//
// Data to and from the pty is base64, and its contents are UTF-8 bytes. Passing the result of atob
// straight to write / btoa treats a "1 byte = 1 character" binary string as a
// UTF-16 string and breaks non-ASCII (on the input side, btoa throws for anything
// above U+00FF). Always go through a byte array.

function decodeBase64(encoded: string): Uint8Array {
  const binary = atob(encoded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary);
}

/** Turn the "1 byte = 1 character" string that xterm's onBinary passes back into bytes */
function binaryStringToBytes(data: string): Uint8Array {
  const bytes = new Uint8Array(data.length);
  for (let i = 0; i < data.length; i++) {
    bytes[i] = data.charCodeAt(i) & 0xff;
  }
  return bytes;
}

// ── Session ──────────────────────────────────────────────────────────────────

export function loadConfig(): Promise<AppConfig> {
  return invoke<AppConfig>("get_config");
}

/** When the terminal could not be created, show the reason instead of a blank white window */
export function showStartupError(container: HTMLElement, error: unknown): void {
  const box = document.createElement("pre");
  box.className = "startup-error";
  box.textContent = `Failed to start the terminal:\n${String(error)}`;
  container.appendChild(box);
}

/** The terminal background color that is actually drawn */
function terminalBackground(config: AppConfig): string {
  return config.theme.background ?? DEFAULT_THEME.background ?? "#111111";
}

/**
 * Paint the whole window the same color as the terminal, so fit's remainder and the scrollbar track
 * do not stand out in a different color.
 */
export function applyTerminalBackground(config: AppConfig): void {
  document.documentElement.style.setProperty(
    "--terminal-background",
    terminalBackground(config),
  );
}

export function setupPtyEvents(): Promise<void> {
  if (!ptyEvents) {
    ptyEvents = registerPtyEvents();
  }
  return ptyEvents;
}

async function registerPtyEvents(): Promise<void> {
  // Limit delivery to this webview. The bare listen() registers the target as Any, and
  // tauri delivers to Any listeners ignoring emit_to's filtering, so output for
  // the other window would also arrive and keep piling up in pendingOutput.
  const self = getCurrentWebviewWindow();

  await self.listen<{ tab_id: number; data: string }>("terminal-output", ({ payload }) => {
    const session = sessions.get(payload.tab_id);
    if (session) {
      // Multibyte characters are split at the pty's read boundaries, so pass bytes rather than
      // strings (xterm's built-in UTF-8 decoder handles characters that span chunks).
      const bytes = decodeBase64(payload.data);
      session.context.feed(bytes);
      session.terminal.write(bytes);
      return;
    }
    if (closedSessions.has(payload.tab_id)) {
      return;
    }
    const bytes = decodeBase64(payload.data);
    const queued = pendingOutput.get(payload.tab_id);
    if (queued) {
      queued.push(bytes);
    } else {
      pendingOutput.set(payload.tab_id, [bytes]);
    }
  });

  await self.listen<{ tab_id: number }>("terminal-exit", ({ payload }) => {
    const session = sessions.get(payload.tab_id);
    if (session) {
      handleExit(session);
      return;
    }
    if (closedSessions.has(payload.tab_id)) {
      return;
    }
    pendingExit.add(payload.tab_id);
  });
}

/**
 * @param launch The id of a request from the command line (`astragal -e`). The shell is started with the
 *   command and starting location that the Rust side holds
 * @param source The tab this one is opened from. Whether its directory is used is up to Rust
 *   (terminal.new_tab_directory, SourceTab in lib.rs)
 */
export async function startSession(
  element: HTMLElement,
  config: AppConfig,
  launch?: number,
  source?: Session,
): Promise<Session> {
  await setupPtyEvents();

  const terminal = new Terminal({
    cursorBlink: true,
    cursorStyle: "block",
    fontFamily: config.font.family,
    fontSize: config.font.size,
    theme: { ...DEFAULT_THEME, ...config.theme } as ITheme,
    allowTransparency: true,
    // The cells take 12 bytes each, allocated as output arrives (24 MB for 10,000 rows of 200 columns)
    scrollback: 10_000,
    smoothScrollDuration: 0,
    // terminal.unicode is treated as a proposed API; without this its getter throws
    allowProposedApi: true,
    // The Windows pty is ConPTY. Telling xterm lets it apply ConPTY-specific adjustments
    // (restoring from scrollback when rows are added, disabling reflow, etc.). buildNumber is
    // not passed, so reflow stays disabled even on Windows 11's newer ConPTY (the safe side).
    ...(IS_WINDOWS ? { windowsPty: { backend: "conpty" as const } } : {}),
  });

  const fitAddon = new FitAddon();
  terminal.loadAddon(fitAddon);
  const images = createImageAddon();
  terminal.loadAddon(images);
  keepImageTiles(images, scaleImage);
  const search = createSearchAddon(terminal);
  const links = enableLinks(terminal);

  // xterm's built-in width table is Unicode 6, where emoji are one cell wide. The glyph the font
  // draws is two cells wide, so it gets clipped down the middle and everything after it on the
  // line sits one column off from where the shell thinks it is. Unicode 11 widths fix both.
  // activeVersion only accepts a version that has been registered, so this must follow loadAddon.
  terminal.loadAddon(new Unicode11Addon());
  terminal.unicode.activeVersion = "11";
  const marks = new CommandMarks(terminal);

  terminal.open(element);
  // xterm has not registered its mouse event listeners until after open()
  const mouse = attachMouseIntegration(terminal);

  // On failure, remove what was registered so far. Otherwise a terminal that is never shown stays
  // subscribed to links and registered for mouse integration
  const id = await invoke<number>("create_terminal", {
    launch: launch ?? null,
    // The directory is read together with Rust's look at what runs in the tab: an older one could be
    // the server's of an ssh that has just exited
    source: source ? { tab_id: source.id, directory: source.context.workingDirectory } : null,
  }).catch((e: unknown) => {
    links.dispose();
    mouse.dispose();
    terminal.dispose();
    throw e;
  });
  const session: Session = {
    id,
    context: new TerminalContext(),
    terminal,
    fitAddon,
    search,
    links,
    mouse,
    marks,
    closeOnExit: config.terminal.close_on_exit,
    userInteracted: false,
    exited: false,
  };
  sessions.set(id, session);

  const queued = pendingOutput.get(id);
  if (queued) {
    pendingOutput.delete(id);
    queued.forEach((bytes) => { session.context.feed(bytes); terminal.write(bytes); });
  }
  // Flush the output before reporting the exit (so the order is not swapped)
  if (pendingExit.delete(id)) {
    handleExit(session);
  }

  terminal.onData((data) => { session.context.input(); writeStdin(id, new TextEncoder().encode(data)); });
  terminal.onBinary((data) => writeStdin(id, binaryStringToBytes(data)));

  // Remember "whether the user used this tab". onData cannot stand in for this, because it also fires for
  // automatic replies to terminal queries (\x1b[6n etc.) sent by rc files.
  terminal.onKey(() => {
    session.userInteracted = true;
  });
  terminal.textarea?.addEventListener("paste", () => {
    session.userInteracted = true;
  });
  terminal.onResize(({ cols, rows }) => {
    invoke("resize_terminal", { tabId: id, rows, cols }).catch(console.error);
  });

  return session;
}

/**
 * What to do when the shell exits.
 *
 * A tab that has never received input is not closed even if close_on_exit is enabled. If shell.command /
 * shell.args is misconfigured, the shell starts and exits at once; removing the whole tab would leave
 * neither the shell's error nor [Process exited], just an empty window, and the misconfiguration could not be
 * diagnosed from the GUI. The check is on input rather than elapsed time so it also catches shells that
 * take a long time to initialize and then fail. Closing with exit or Ctrl+D involves input, so
 * it is not affected by this condition.
 */
function handleExit(session: Session): void {
  // On Windows it can arrive both from waiting for the child and from the pty's EOF (spawn_exit_waiter in lib.rs)
  if (session.exited) {
    return;
  }
  session.exited = true;
  if (!session.closeOnExit || !session.userInteracted) {
    // Do not say "kept because it received no input". What is detected is onKey and paste;
    // IME conversions and mouse reports only flow through onData and are not caught.
    writeExitNotice(session, session.closeOnExit ? "so the output stays readable" : null);
    return;
  }
  const kept = session.onExit?.();
  if (kept) {
    writeExitNotice(session, `because ${kept}`);
  }
}

/** @param kept Why the tab stays although close_on_exit is on */
function writeExitNotice(session: Session, kept: string | null): void {
  const notice = kept ? `[Process exited; keeping this tab open ${kept}]` : "[Process exited]";
  session.terminal.write(`\r\n\x1b[33m${notice}\x1b[0m\r\n`);
}

/**
 * Register the cleanup for when the shell exits.
 *
 * The exit can arrive before registration (a command that ends immediately), but at that point nobody
 * could have typed yet, so handleExit takes the branch that keeps the tab, and nothing needs to be picked up here.
 * If the close condition is changed to something other than input, recovering missed exits is needed here.
 *
 * @param onExit Closes the tab and returns null, or returns why it stays (shown in the exit notice)
 */
export function setSessionExitHandler(session: Session, onExit: () => string | null): void {
  session.onExit = onExit;
}

export async function closeSession(session: Session): Promise<void> {
  sessions.delete(session.id);
  pendingOutput.delete(session.id);
  pendingExit.delete(session.id);
  closedSessions.add(session.id);
  session.links.dispose();
  session.mouse.dispose();
  session.marks.dispose();
  session.terminal.dispose();
  await invoke("close_terminal", { tabId: session.id }).catch(console.error);
}

/** Settings applied without a restart (Rust's DisplayConfig). Arrives when Settings is saved */
export type DisplayConfig = Pick<AppConfig, "font" | "theme" | "panes">;

/**
 * Reapply the font and theme to open terminals. The per-tab font zoom (Cmd+= / Cmd+-) also returns
 * to the configured value. The size changes, so the caller must fit.
 */
export function applyAppearance(session: Session, config: AppConfig): void {
  const { options } = session.terminal;
  options.fontFamily = config.font.family;
  options.fontSize = config.font.size;
  options.theme = { ...DEFAULT_THEME, ...config.theme } as ITheme;
}

/** Fit to the displayed size. If rows or columns change, the pty follows via onResize */
export function fitSession(session: Session): void {
  session.fitAddon.fit();
}

export function writeConfigWarning(session: Session, config: AppConfig): void {
  if (!config.warning) {
    return;
  }
  session.terminal.write(
    `\x1b[33mastragal: ${config.warning.replace(/\n/g, "\r\n")}\x1b[0m\r\n` +
      `\x1b[90m(${config.config_path})\x1b[0m\r\n`,
  );
}

/**
 * Inline images (iTerm2 Inline Image Protocol from imgcat, and SIXEL).
 *
 * Images are drawn on a canvas overlaid separately from xterm's rendering, so they work with both the WebGL and
 * the DOM renderer. The addon keeps images as RGBA, so the limit per tab is
 * storageLimit (MB); beyond it the oldest are discarded and placeholders are shown instead.
 * The default 128 MB starts to matter as tabs increase, so it is lowered.
 *
 * enableSizeReports (on by default) answers CSI 14 / 16 / 18 t, returning the window and cell pixel
 * sizes to whatever outputs images. imgcat does not use it, but it is left at the default for tools
 * that shrink images to fit the terminal before outputting them.
 */
function createImageAddon(): ImageAddon {
  return new ImageAddon({
    storageLimit: 64,
  });
}

function writeStdin(id: number, bytes: Uint8Array): void {
  invoke("write_stdin", { tabId: id, data: encodeBase64(bytes) }).catch(console.error);
}
