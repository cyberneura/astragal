// src/pane-layout.ts: how the terminal area is split into panes and which session goes where
// (CYBERNEURA-DEV-1477).
import assert from "node:assert/strict";
import { test } from "node:test";
import { gridFor, groupTabs, layoutForGroup, moveTab, neighbor, slotAt, slotRect, slotsOf } from "../src/pane-layout.ts";

const ONE = { cols: 1, rows: 1 };
const TWO_COLS = { cols: 2, rows: 1 };
const TWO_ROWS = { cols: 1, rows: 2 };
const TWO_BY_TWO = { cols: 2, rows: 2 };

test("adds a column or a row only past each breakpoint", () => {
  // Arrange
  const columns = [1500];
  const rows = [1000];

  // Act & Assert
  assert.deepEqual(gridFor(1500, 1000, columns, rows), { cols: 1, rows: 1 });
  assert.deepEqual(gridFor(1501, 1000, columns, rows), { cols: 2, rows: 1 });
  assert.deepEqual(gridFor(1501, 1001, columns, rows), { cols: 2, rows: 2 });
});

test("three breakpoints give up to four panes each way, and none never splits", () => {
  // Arrange
  const breakpoints = [1000, 2000, 3000];

  // Act
  const huge = gridFor(9000, 9000, breakpoints, breakpoints);
  const middle = gridFor(2500, 1200, breakpoints, breakpoints);
  const unsplit = gridFor(9000, 9000, [], []);

  // Assert
  assert.deepEqual(huge, { cols: 4, rows: 4 });
  assert.deepEqual(middle, { cols: 3, rows: 2 });
  assert.deepEqual(unsplit, { cols: 1, rows: 1 });
});

test("slots are numbered by position, so a slot keeps its number when the grid changes", () => {
  // Act
  const twoCols = slotsOf(TWO_COLS);
  const twoByTwo = slotsOf(TWO_BY_TWO);

  // Assert
  assert.deepEqual(twoCols, [slotAt(0, 0), slotAt(0, 1)]);
  assert.deepEqual(twoByTwo, [slotAt(0, 0), slotAt(0, 1), slotAt(1, 0), slotAt(1, 1)]);
});

test("resizing groups consecutive tabs in display order without changing the order", () => {
  const order = [4, 1, 7, 2, 3, 5];
  const wide = groupTabs(order, 4);
  assert.deepEqual(wide, [[4, 1, 7, 2], [3, 5]]);
  assert.deepEqual(groupTabs(wide.flat(), 1), [[4], [1], [7], [2], [3], [5]]);
  assert.deepEqual(groupTabs([], 4), []);
});

test("the selected group fills panes in row order and keeps the selected tab focused", () => {
  const result = layoutForGroup([4, 1, 7, 2], TWO_BY_TWO, 7);
  assert.deepEqual([...result.slots], [
    [slotAt(0, 0), 4],
    [slotAt(0, 1), 1],
    [slotAt(1, 0), 7],
    [slotAt(1, 1), 2],
  ]);
  assert.equal(result.focused, slotAt(1, 0));
});

test("a partial group leaves its remaining panes empty", () => {
  const result = layoutForGroup([6, 5], TWO_BY_TWO, null, slotAt(1, 1));
  assert.deepEqual([...result.slots], [[slotAt(0, 0), 6], [slotAt(0, 1), 5]]);
  assert.equal(result.focused, slotAt(1, 1));
  assert.equal(layoutForGroup([5], ONE, 5, slotAt(1, 1)).focused, slotAt(0, 0));
});

test("moving a tab changes its pane position without changing the focused tab", () => {
  const groups = [[1, 2, 3, 4], [5, 6]];
  moveTab(groups, 4, 1, true, 4);
  assert.deepEqual(groups, [[4, 1, 2, 3], [5, 6]]);
  assert.equal(layoutForGroup(groups[0], TWO_BY_TWO, 4).focused, slotAt(0, 0));
  moveTab(groups, 4, 2, false, 4);
  assert.deepEqual(groups, [[1, 2, 4, 3], [5, 6]]);
});

test("moving between groups leaves space in the source group and handles a full destination", () => {
  const groups = [[1, 2, 3, 4], [5, 6]];
  moveTab(groups, 6, 1, true, 4);
  assert.deepEqual(groups, [[6, 1, 2, 3], [4], [5]]);
  moveTab(groups, 5, 4, false, 4);
  assert.deepEqual(groups, [[6, 1, 2, 3], [4, 5]]);
  moveTab(groups, 3, 4, true, 4);
  assert.deepEqual(groups, [[6, 1, 2], [3, 4, 5]]);
});

test("dragging tabs in a one-pane window reorders its single-tab groups", () => {
  const groups = [[1], [2], [3]];
  moveTab(groups, 1, 3, false, 1);
  assert.deepEqual(groups, [[2], [3], [1]]);
  moveTab(groups, 1, 2, true, 1);
  assert.deepEqual(groups, [[1], [2], [3]]);
});

test("moving between panes stops at the edges", () => {
  // Act & Assert
  assert.equal(neighbor(slotAt(0, 0), TWO_BY_TWO, "right"), slotAt(0, 1));
  assert.equal(neighbor(slotAt(0, 0), TWO_BY_TWO, "down"), slotAt(1, 0));
  assert.equal(neighbor(slotAt(0, 1), TWO_BY_TWO, "right"), null);
  assert.equal(neighbor(slotAt(0, 0), TWO_BY_TWO, "up"), null);
  assert.equal(neighbor(slotAt(1, 0), TWO_ROWS, "up"), slotAt(0, 0));
});

test("a slot covers its share of the terminal area", () => {
  // Act
  const rect = slotRect(slotAt(1, 2), { cols: 4, rows: 2 });

  // Assert
  assert.deepEqual(rect, { left: 50, top: 50, width: 25, height: 50 });
});
