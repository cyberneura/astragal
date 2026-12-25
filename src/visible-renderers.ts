// Which terminals get the GPU renderer. The Tauri- and xterm-independent part, read directly from tests/.

/**
 * Turns the GPU renderer on for a terminal. Returns how to undo it, or null when it is unavailable.
 * `onLost` is called when the GPU takes the drawing context away.
 */
export type AttachRenderer<T> = (terminal: T, onLost: () => void) => (() => void) | null;

/**
 * A webview may hold 16 WebGL contexts; past that the browser silently takes away the oldest one,
 * which can be the one on screen. The grid shows at most 4 x 4 terminals, so visible ones always fit.
 */
const MAX_CONTEXTS = 16;
/**
 * Terminals that keep the renderer after being hidden. Attaching takes about 30 ms, which is felt when
 * switching tabs; each one kept holds canvases of the window's size, so not all are kept.
 */
const MAX_HIDDEN = 4;

/** Keeps the GPU renderer on the visible terminals and the ones hidden most recently */
export class VisibleRenderers<T> {
  /** Ordered by when each was last visible, oldest first */
  private readonly attached = new Map<T, () => void>();
  /** Lost its context while visible. Not retried until shown again, so a broken GPU cannot cause a loop */
  private readonly lost = new Set<T>();
  private visible: readonly T[] = [];
  private unavailable = false;
  private readonly attach: AttachRenderer<T>;
  private readonly onFallback: (terminal: T) => void;

  // Parameter properties cannot be read by node's --experimental-strip-types (tests/), so they are not used
  constructor(attach: AttachRenderer<T>, onFallback: (terminal: T) => void) {
    this.attach = attach;
    this.onFallback = onFallback;
  }

  /** Call before fitting: the two renderers round the cell size differently, so the column count can change */
  sync(visible: readonly T[]): void {
    this.visible = [...visible];
    for (const terminal of [...this.lost]) {
      if (!visible.includes(terminal)) {
        this.lost.delete(terminal);
      }
    }
    // Detach before attaching, so that the limit is never exceeded in between
    const hidden = [...this.attached.keys()].filter((terminal) => !visible.includes(terminal));
    const keep = Math.max(0, Math.min(MAX_HIDDEN, MAX_CONTEXTS - visible.length));
    hidden.slice(0, Math.max(0, hidden.length - keep)).forEach((terminal) => this.release(terminal));

    for (const terminal of visible) {
      const current = this.attached.get(terminal);
      if (current) {
        // Move to the end of the order
        this.attached.delete(terminal);
        this.attached.set(terminal, current);
        continue;
      }
      if (this.unavailable || this.lost.has(terminal)) {
        continue;
      }
      const detach = this.attach(terminal, () => this.handleLost(terminal));
      if (detach) {
        this.attached.set(terminal, detach);
      } else {
        this.unavailable = true;
      }
    }
  }

  has(terminal: T): boolean {
    return this.attached.has(terminal);
  }

  /** Let terminals that lost their context try again on the next sync */
  forgetLost(): void {
    this.lost.clear();
  }

  /** Must run before the terminal is disposed: the addon puts the DOM renderer back while detaching */
  release(terminal: T): void {
    const detach = this.attached.get(terminal);
    this.attached.delete(terminal);
    this.lost.delete(terminal);
    detach?.();
  }

  private handleLost(terminal: T): void {
    if (!this.attached.has(terminal)) {
      return;
    }
    this.release(terminal);
    if (this.visible.includes(terminal)) {
      this.lost.add(terminal);
      this.onFallback(terminal);
    }
  }
}
