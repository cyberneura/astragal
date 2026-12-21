// Tests MouseGate (src/mouse-gate.ts) against a fake shaped like xterm 5.3's CoreMouseService (an
// activeProtocol accessor on the prototype, with onProtocolChange fired synchronously on every set).
// Like xterm's own listener, it reproduces clearing the selection when a notification with non-zero
// events arrives (Terminal.ts → SelectionService.disable()).
import assert from "node:assert/strict";
import { test } from "node:test";
import { attachWheelGuard, MouseGate } from "../src/mouse-gate.ts";

class FakeService {
  private protocol = "NONE";
  private listeners: Array<(events: number) => void> = [];
  /** Whether xterm currently sends mouse events to the pty */
  bound = false;
  /** How many times the selection was cleared (SelectionService.disable) */
  selectionCleared = 0;
  constructor() {
    this.onProtocolChange((events) => {
      this.bound = events !== 0;
      if (events !== 0) this.selectionCleared += 1;
    });
  }
  get activeProtocol(): string { return this.protocol; }
  set activeProtocol(name: string) {
    this.protocol = name;
    const events = name === "NONE" ? 0 : 1;
    [...this.listeners].forEach((l) => l(events));
  }
  onProtocolChange(listener: (events: number) => void) {
    this.listeners.push(listener);
    return { dispose: () => { this.listeners = this.listeners.filter((l) => l !== listener); } };
  }
  /** Writes through the instance, as InputHandler / reset() do */
  appSets(name: string): void { (this as { activeProtocol: string }).activeProtocol = name; }
}

function gate(s: FakeService, enabled: boolean): MouseGate {
  const g = MouseGate.attach(s, enabled);
  assert.ok(g);
  return g;
}

test("ON passes app requests through", () => {
  const s = new FakeService();
  gate(s, true);
  s.appSets("VT200");
  assert.equal(s.activeProtocol, "VT200");
  assert.equal(s.bound, true);
});

test("OFF keeps the protocol at NONE without ever binding or clearing the selection", () => {
  const s = new FakeService();
  gate(s, false);
  s.appSets("DRAG");
  s.appSets("DRAG"); // a re-send, as tmux does
  assert.equal(s.activeProtocol, "NONE");
  assert.equal(s.bound, false);
  assert.equal(s.selectionCleared, 0);
});

test("turning OFF then ON restores what the app requested", () => {
  const s = new FakeService();
  const g = gate(s, true);
  s.appSets("ANY");
  g.setEnabled(false);
  assert.equal(s.activeProtocol, "NONE");
  assert.equal(s.bound, false);
  g.setEnabled(true);
  assert.equal(s.activeProtocol, "ANY");
  assert.equal(s.bound, true);
});

test("requests made while OFF are remembered, including the app turning mouse off", () => {
  const s = new FakeService();
  const g = gate(s, false);
  s.appSets("VT200");
  s.appSets("DRAG");
  g.setEnabled(true);
  assert.equal(s.activeProtocol, "DRAG");
  g.setEnabled(false);
  s.appSets("NONE"); // the app sent DECRST and exited while it was OFF
  g.setEnabled(true);
  assert.equal(s.activeProtocol, "NONE");
  assert.equal(s.bound, false);
});

test("attaching to a terminal that already has mouse reporting active respects the state", () => {
  const s = new FakeService();
  s.appSets("VT200");
  const g = gate(s, false);
  assert.equal(s.activeProtocol, "NONE");
  g.setEnabled(true);
  assert.equal(s.activeProtocol, "VT200");
});

test("dispose stops intercepting", () => {
  const s = new FakeService();
  const g = gate(s, false);
  g.dispose();
  s.appSets("VT200");
  assert.equal(s.activeProtocol, "VT200");
});

test("attach refuses services of an unexpected shape", () => {
  assert.equal(MouseGate.attach(undefined, true), null);
  assert.equal(MouseGate.attach({ activeProtocol: "NONE" }, true), null);
});

// ── attachWheelGuard ─────────────────────────────────────────────────────────
// DOM propagation itself (the parent's capture runs before the child's bubbling) is not reproduced
// here. This checks "where and with which options the listeners are attached" and "which events
// are stopped".

type WheelListener = (ev: FakeWheel) => void;
type Registration = { type: string; listener: WheelListener; capture: boolean; passive: boolean | undefined };

class FakeElement {
  parentElement: FakeElement | null = null;
  registrations: Registration[] = [];
  private children: FakeElement[] = [];
  append(child: FakeElement): FakeElement {
    child.parentElement = this;
    this.children.push(child);
    return child;
  }
  contains(node: FakeElement | null): boolean {
    return node === this || this.children.some((c) => c.contains(node));
  }
  addEventListener(type: string, listener: WheelListener, options: { capture?: boolean; passive?: boolean }): void {
    this.registrations.push({ type, listener, capture: options.capture === true, passive: options.passive });
  }
  removeEventListener(type: string, listener: WheelListener, options: { capture?: boolean }): void {
    const capture = options.capture === true;
    this.registrations = this.registrations.filter(
      (r) => !(r.type === type && r.listener === listener && r.capture === capture),
    );
  }
}

class FakeWheel {
  prevented = false;
  stopped = false;
  readonly target: FakeElement;
  constructor(target: FakeElement) { this.target = target; }
  preventDefault(): void { this.prevented = true; }
  stopPropagation(): void { this.stopped = true; }
}

/** .terminal-container > .xterm > .xterm-screen, plus another element directly under the container */
function wheelSetup(options: { type?: string; scrollback?: number; enabled?: boolean } = {}) {
  const container = new FakeElement();
  const xterm = container.append(new FakeElement());
  const screen = xterm.append(new FakeElement());
  const sibling = container.append(new FakeElement());
  const state = { enabled: options.enabled ?? false, type: options.type ?? "alternate" };
  const terminal = {
    element: xterm,
    buffer: { active: { get type() { return state.type; } } },
    options: { scrollback: options.scrollback ?? 1000 },
  };
  const release = attachWheelGuard(terminal as never, () => state.enabled);
  const wheel = (target: FakeElement): FakeWheel => {
    const ev = new FakeWheel(target);
    container.registrations.forEach((r) => r.listener(ev));
    return ev;
  };
  return { container, xterm, screen, sibling, state, release, wheel };
}

test("wheel guard listens on the terminal's parent, capturing and non-passive", () => {
  const { container, xterm } = wheelSetup();
  assert.deepEqual(
    container.registrations.map(({ type, capture, passive }) => ({ type, capture, passive })),
    [{ type: "wheel", capture: true, passive: false }],
  );
  assert.equal(xterm.registrations.length, 0);
});

test("OFF swallows the wheel in the alternate buffer, on the screen and on the terminal's padding", () => {
  const { screen, xterm, wheel } = wheelSetup({ enabled: false, type: "alternate" });
  for (const target of [screen, xterm]) {
    const ev = wheel(target);
    assert.equal(ev.stopped, true);
    assert.equal(ev.prevented, true);
  }
});

test("ON leaves the wheel to xterm in the alternate buffer", () => {
  const { screen, wheel } = wheelSetup({ enabled: true, type: "alternate" });
  const ev = wheel(screen);
  assert.equal(ev.stopped, false);
  assert.equal(ev.prevented, false);
});

test("OFF leaves the wheel to xterm in the normal buffer, so the scrollback still scrolls", () => {
  const { screen, wheel } = wheelSetup({ enabled: false, type: "normal" });
  const ev = wheel(screen);
  assert.equal(ev.stopped, false);
  assert.equal(ev.prevented, false);
});

test("OFF swallows the wheel in a normal buffer without scrollback (xterm sends keys there too)", () => {
  const { screen, wheel } = wheelSetup({ enabled: false, type: "normal", scrollback: 0 });
  assert.equal(wheel(screen).stopped, true);
});

test("wheel guard follows the state and the buffer at the time of each event", () => {
  const { screen, state, wheel } = wheelSetup({ enabled: true, type: "normal" });
  assert.equal(wheel(screen).stopped, false);
  state.enabled = false;
  state.type = "alternate"; // opened vim
  assert.equal(wheel(screen).stopped, true);
  state.enabled = true;
  assert.equal(wheel(screen).stopped, false);
});

test("wheel guard ignores events outside the terminal element", () => {
  const { sibling, wheel } = wheelSetup({ enabled: false, type: "alternate" });
  const ev = wheel(sibling);
  assert.equal(ev.stopped, false);
  assert.equal(ev.prevented, false);
});

test("releasing the wheel guard removes the listener", () => {
  const { container, release } = wheelSetup();
  release();
  assert.equal(container.registrations.length, 0);
});

test("wheel guard does nothing for a terminal that is not opened", () => {
  const terminal = { element: undefined, buffer: { active: { type: "alternate" } }, options: {} };
  assert.doesNotThrow(() => attachWheelGuard(terminal, () => false)());
});
