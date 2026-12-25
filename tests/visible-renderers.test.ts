import { test } from "node:test";
import assert from "node:assert/strict";
import { VisibleRenderers } from "../src/visible-renderers.ts";

/** Stands in for WebGL: records what is attached, the peak, and how to lose each context */
function setup(available = true) {
  const live = new Set<string>();
  const lose = new Map<string, () => void>();
  const attempts: string[] = [];
  const fallbacks: string[] = [];
  let peak = 0;
  const renderers = new VisibleRenderers<string>(
    (terminal, onLost) => {
      attempts.push(terminal);
      if (!available) return null;
      live.add(terminal);
      peak = Math.max(peak, live.size);
      lose.set(terminal, onLost);
      return () => live.delete(terminal);
    },
    (terminal) => fallbacks.push(terminal),
  );
  return { renderers, live, lose, attempts, fallbacks, peak: () => peak };
}

test("the four most recently hidden terminals stay attached, so switching back is free", () => {
  const s = setup();
  for (const terminal of ["a", "b", "c", "d", "e", "a", "f"]) s.renderers.sync([terminal]);
  assert.deepEqual([...s.live].sort(), ["a", "c", "d", "e", "f"]);
  assert.deepEqual(s.attempts, ["a", "b", "c", "d", "e", "f"]);
});

test("contexts never exceed 16, even while switching between full grids", () => {
  const s = setup();
  const group = (name: string, size: number) => Array.from({ length: size }, (_, i) => `${name}${i}`);
  s.renderers.sync(group("a", 16));
  s.renderers.sync(group("b", 16));
  assert.deepEqual([...s.live], group("b", 16));
  s.renderers.sync(group("c", 14));
  assert.equal(s.live.size, 16);
  assert.equal(s.peak(), 16);
});

test("a context lost while hidden is recreated when shown, without a fallback", () => {
  const s = setup();
  s.renderers.sync(["a"]);
  s.renderers.sync(["b"]);
  s.lose.get("a")!();
  assert.deepEqual([...s.live], ["b"]);
  s.renderers.sync(["a"]);
  assert.ok(s.live.has("a"));
  assert.deepEqual(s.fallbacks, []);
});

test("a lost context falls back once and is retried only after being hidden", () => {
  const s = setup();
  s.renderers.sync(["a", "b"]);
  s.lose.get("a")!();
  s.lose.get("a")!();
  s.renderers.sync(["a", "b"]);
  assert.deepEqual([...s.live], ["b"]);
  assert.deepEqual(s.fallbacks, ["a"]);
  s.renderers.sync(["b"]);
  s.renderers.sync(["a", "b"]);
  assert.deepEqual([...s.live], ["b", "a"]);
});

test("forgetLost retries a terminal that stayed visible", () => {
  const s = setup();
  s.renderers.sync(["a"]);
  s.lose.get("a")!();
  s.renderers.forgetLost();
  s.renderers.sync(["a"]);
  assert.deepEqual([...s.live], ["a"]);
});

test("an unavailable renderer is tried once", () => {
  const s = setup(false);
  s.renderers.sync(["a", "b"]);
  s.renderers.sync(["c"]);
  assert.deepEqual(s.attempts, ["a"]);
});

test("a released terminal is detached, and a late loss event does not fall back", () => {
  const s = setup();
  s.renderers.sync(["a"]);
  s.renderers.release("a");
  s.lose.get("a")!();
  assert.equal(s.live.size, 0);
  assert.deepEqual(s.fallbacks, []);
});
