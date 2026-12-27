import test from "node:test";
import assert from "node:assert/strict";
import { strongerMark } from "../src/tab-marks.ts";

test("the first mark is taken as it is", () => {
  assert.equal(strongerMark(undefined, "finished"), "finished");
  assert.equal(strongerMark(undefined, "failed"), "failed");
});

test("a mark is only replaced by one that needs a look more", () => {
  assert.equal(strongerMark("finished", "bell"), "bell");
  assert.equal(strongerMark("bell", "failed"), "failed");
  assert.equal(strongerMark("failed", "finished"), "failed");
  assert.equal(strongerMark("failed", "bell"), "failed");
  assert.equal(strongerMark("bell", "finished"), "bell");
});
