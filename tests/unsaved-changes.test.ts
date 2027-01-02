import assert from "node:assert/strict";
import { test } from "node:test";
import { leavePage, type UnsavedAnswer } from "../src/unsaved-changes.ts";

function page(answer: UnsavedAnswer, options: { dirty?: boolean; saves?: boolean; cleanWhileAsking?: boolean } = {}) {
  const calls: string[] = [];
  let dirty = options.dirty ?? true;
  return {
    calls,
    isDirty: () => dirty,
    ask: async () => {
      calls.push("ask");
      if (options.cleanWhileAsking) dirty = false;
      return answer;
    },
    save: async () => {
      calls.push("save");
      return options.saves ?? true;
    },
  };
}

test("leaves without a question when nothing is unsaved", async () => {
  const p = page("cancel", { dirty: false });
  assert.equal(await leavePage(p), "clean");
  assert.deepEqual(p.calls, []);
});

test("cancel stays and saves nothing", async () => {
  const p = page("cancel");
  assert.equal(await leavePage(p), "stay");
  assert.deepEqual(p.calls, ["ask"]);
});

test("discard leaves without saving", async () => {
  const p = page("discard");
  assert.equal(await leavePage(p), "discarded");
  assert.deepEqual(p.calls, ["ask"]);
});

test("save leaves only when it worked", async () => {
  assert.equal(await leavePage(page("save")), "saved");
  assert.equal(await leavePage(page("save", { saves: false })), "stay");
});

test("a save that finished while the question was up is not repeated", async () => {
  const p = page("save", { cleanWhileAsking: true });
  assert.equal(await leavePage(p), "clean");
  assert.deepEqual(p.calls, ["ask"]);
});
