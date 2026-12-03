// placeTooltip (src/tab-tooltip-position.ts): where the tab tooltip's bubble goes (CYBERNEURA-DEV-1467).
import assert from "node:assert/strict";
import { test } from "node:test";
import { ARROW_INSET, EDGE_MARGIN, placeTooltip } from "../src/tab-tooltip-position.ts";

test("centers the bubble and the arrow under the tab", () => {
  // tab 100..180 (center 140), bubble 120 wide
  assert.deepEqual(placeTooltip(100, 80, 120, 1000), { left: 80, arrowX: 60 });
});

test("keeps the bubble inside the left edge and moves the arrow to the tab", () => {
  // tab 0..40 (center 20)
  const { left, arrowX } = placeTooltip(0, 40, 200, 1000);
  assert.equal(left, EDGE_MARGIN);
  assert.equal(arrowX, 20 - EDGE_MARGIN);
});

test("keeps the bubble inside the right edge", () => {
  // tab 940..1000 (center 970)
  const { left, arrowX } = placeTooltip(940, 60, 200, 1000);
  assert.equal(left, 1000 - EDGE_MARGIN - 200);
  assert.equal(left + arrowX, 970);
});

test("keeps the arrow off the rounded corners", () => {
  // the tab's center is outside the bubble's reach on the right (a tab partly scrolled out)
  const { arrowX } = placeTooltip(1100, 60, 200, 1000);
  assert.equal(arrowX, 200 - ARROW_INSET);
  assert.equal(placeTooltip(-100, 20, 200, 1000).arrowX, ARROW_INSET);
});

test("a bubble wider than the window sticks to the left margin", () => {
  assert.equal(placeTooltip(10, 40, 600, 400).left, EDGE_MARGIN);
});
