// Gatekeeper for mouse reporting (CYBERNEURA-DEV-1262). The Tauri-independent part, read directly from tests/.
//
// xterm 5 has no public API to stop mouse reporting. When an app (vim / tmux etc.) sends DECSET 1000 etc.,
// xterm's CoreMouseService.activeProtocol becomes something other than NONE, clicks and drags are sent
// to the pty, and range selection stops working (it only selects with Shift / Option held).
//
// While OFF, we intercept the activeProtocol setter and only remember the protocol the app requested,
// without passing it to xterm. When turned back ON, the remembered protocol is restored (vim etc. still
// believe they have requested the mouse).
//
// We did not take the approach of "pass it to xterm, then reset it to NONE in onProtocolChange". xterm's
// own listener runs first and SelectionService.disable() clears the selection. With apps like tmux that
// resend modes, the selection would vanish while selecting with it OFF.
//
// Nor did we intercept DECSET / DECRST with a CSI handler. For a sequence that mixes mouse and other modes
// like `\x1b[?1049;1000h`, there is no way to drop only the mouse part and have the rest processed in
// the same place, so switching to the alternate buffer would get out of order with the output.

const NONE = "NONE";
const PROPERTY = "activeProtocol";

/** The part of xterm's public API looked at to decide how to handle the wheel */
type WheelTerminal = {
  readonly element?: HTMLElement;
  readonly buffer: { readonly active: { readonly type: string } };
  readonly options: { readonly scrollback?: number };
};

/**
 * Whether xterm converts the wheel into up/down keys sent to the pty. That happens when mouse reporting is
 * off and the visible buffer has no scrollback (`!this.buffer.hasScrollback` in Terminal.ts).
 * Buffer.hasScrollback is the same as "normal buffer and scrollback > 0"
 */
function wheelBecomesKeys(terminal: WheelTerminal): boolean {
  return terminal.buffer.active.type !== "normal" || !((terminal.options.scrollback ?? 0) > 0);
}

/**
 * While OFF, stop the wheel (two-finger trackpad swipe) from being sent to the pty as up/down keys.
 * Call after open(). Undo with the return value.
 *
 * While OFF, activeProtocol stays NONE, so even if tmux or vim requests the wheel, xterm sees that
 * "nobody requested it" and converts it into up/down keys in the alternate buffer. xterm 5.3 has no
 * attachCustomWheelEventHandler, so the DOM event is stopped before xterm gets it.
 *
 * Attached in the capture phase on the parent, not the terminal element. xterm's listener is attached to
 * the terminal element in the bubble phase, and over the padding that element is itself the target.
 * Calling capture listeners first at the target is the current DOM spec; older engines call them in
 * registration order (xterm, registered first, goes first). On the parent it runs first either way
 */
export function attachWheelGuard(terminal: WheelTerminal, isEnabled: () => boolean): () => void {
  const element = terminal.element;
  const host = element?.parentElement;
  if (!element || !host) {
    return () => {};
  }
  const onWheel = (ev: WheelEvent): void => {
    if (isEnabled() || !wheelBecomesKeys(terminal) || !element.contains(ev.target as Node | null)) {
      return;
    }
    // Also prevent the default action. The alternate buffer has nowhere to scroll, so it would chain to
    // the ancestors (the page)
    ev.preventDefault();
    ev.stopPropagation();
  };
  host.addEventListener("wheel", onWheel, { capture: true, passive: false });
  return () => host.removeEventListener("wheel", onWheel, { capture: true });
}

type Accessor = { get: () => string; set: (name: string) => void };

/** Find the activeProtocol getter / setter on the service's prototype. null if absent */
function findAccessor(service: object): Accessor | null {
  for (let proto = Object.getPrototypeOf(service); proto; proto = Object.getPrototypeOf(proto)) {
    const desc = Object.getOwnPropertyDescriptor(proto, PROPERTY);
    if (desc) {
      return desc.get && desc.set ? { get: desc.get, set: desc.set } : null;
    }
  }
  return null;
}

export class MouseGate {
  /** The protocol the app last requested. Kept up to date while OFF too */
  private requested: string;
  private enabled: boolean;
  private readonly service: object;
  private readonly accessor: Accessor;

  /**
   * Wraps xterm's CoreMouseService (`terminal._core.coreMouseService`).
   * Returns null unless it has the expected shape (an activeProtocol accessor on the prototype)
   */
  static attach(service: unknown, enabled: boolean): MouseGate | null {
    if (typeof service !== "object" || service === null || Object.prototype.hasOwnProperty.call(service, PROPERTY)) {
      return null;
    }
    const accessor = findAccessor(service);
    return accessor ? new MouseGate(service, accessor, enabled) : null;
  }

  // Parameter properties cannot be read by node's --experimental-strip-types (tests/), so they are not used
  private constructor(service: object, accessor: Accessor, enabled: boolean) {
    this.service = service;
    this.accessor = accessor;
    this.enabled = enabled;
    this.requested = this.current();
    // Put an accessor with the same name on the instance to shadow the prototype's. InputHandler's DECSET /
    // DECRST and CoreMouseService.reset() all write `this.activeProtocol = ...`, so everything goes through here
    Object.defineProperty(service, PROPERTY, {
      configurable: true,
      enumerable: false,
      get: () => this.current(),
      set: (name: string) => {
        this.requested = name;
        if (this.enabled) {
          this.write(name);
        }
        // While OFF, do not pass it to xterm (stay NONE, and leave the selection alone)
      },
    });
    this.apply();
  }

  setEnabled(enabled: boolean): void {
    this.enabled = enabled;
    this.apply();
  }

  /** Stop intercepting (when closing the tab; the terminal is disposed too, so the protocol is not restored) */
  dispose(): void {
    delete (this.service as Record<string, unknown>)[PROPERTY];
  }

  private current(): string {
    return this.accessor.get.call(this.service);
  }

  private write(name: string): void {
    this.accessor.set.call(this.service, name);
  }

  private apply(): void {
    const target = this.enabled ? this.requested : NONE;
    if (this.current() !== target) {
      this.write(target);
    }
  }
}
