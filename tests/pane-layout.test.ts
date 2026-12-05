// src/pane-layout.ts: how the terminal area is split into panes and which session goes where
// (CYBERNEURA-DEV-1477).
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  adjacentCandidate,
  clampToGrid,
  fitLayout,
  gridFor,
  neighbor,
  slotAt,
  slotForNewTab,
  slotRect,
  slotsOf,
} from "../src/pane-layout.ts";
import type { Grid, Layout, Slot } from "../src/pane-layout.ts";

const ONE: Grid = { cols: 1, rows: 1 };
const TWO_COLS: Grid = { cols: 2, rows: 1 };
const TWO_ROWS: Grid = { cols: 1, rows: 2 };
const TWO_BY_TWO: Grid = { cols: 2, rows: 2 };

function layout(entries: [Slot, number][], focused: Slot = slotAt(0, 0)): Layout {
  return { slots: new Map(entries), focused };
}

function entries(result: Layout): [Slot, number][] {
  return [...result.slots].sort((a, b) => a[0] - b[0]);
}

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

test("a new pane is filled from the background tabs, most recently used first", () => {
  // Arrange: tab 1 is shown, tabs 2 and 3 are in the background (3 used more recently)
  const before = layout([[slotAt(0, 0), 1]]);

  // Act
  const after = fitLayout(before, TWO_COLS, [1, 3, 2], new Map());

  // Assert
  assert.deepEqual(entries(after), [
    [slotAt(0, 0), 1],
    [slotAt(0, 1), 3],
  ]);
});

test("new panes stay empty when there are no background tabs", () => {
  // Arrange
  const before = layout([[slotAt(0, 0), 1]]);

  // Act
  const after = fitLayout(before, TWO_BY_TWO, [1], new Map());

  // Assert
  assert.deepEqual(entries(after), [[slotAt(0, 0), 1]]);
  assert.equal(after.focused, slotAt(0, 0));
});

test("panes that no longer fit drop out of the layout (they become background tabs)", () => {
  // Arrange
  const before = layout([
    [slotAt(0, 0), 1],
    [slotAt(0, 1), 2],
    [slotAt(1, 0), 3],
    [slotAt(1, 1), 4],
  ]);

  // Act
  const after = fitLayout(before, ONE, [1, 2, 3, 4], new Map());

  // Assert
  assert.deepEqual(entries(after), [[slotAt(0, 0), 1]]);
});

test("the focused session stays visible when its pane no longer fits", () => {
  // Arrange: the user is typing in the right pane
  const before = layout(
    [
      [slotAt(0, 0), 1],
      [slotAt(0, 1), 2],
    ],
    slotAt(0, 1),
  );

  // Act
  const after = fitLayout(before, ONE, [2, 1], new Map());

  // Assert
  assert.deepEqual(entries(after), [[slotAt(0, 0), 2]]);
  assert.equal(after.focused, slotAt(0, 0));
});

test("a session goes back to the pane it was pushed out of", () => {
  // Arrange: tab 2 used to be on the right, tab 3 was used more recently
  const before = layout([[slotAt(0, 0), 1]]);
  const lastSlot = new Map<number, Slot>([[2, slotAt(0, 1)]]);

  // Act
  const after = fitLayout(before, TWO_COLS, [1, 3, 2], lastSlot);

  // Assert
  assert.deepEqual(entries(after), [
    [slotAt(0, 0), 1],
    [slotAt(0, 1), 2],
  ]);
});

test("a pushed-out session fills a pane that opens elsewhere in the same change", () => {
  // Arrange: the window turns from tall to wide, so the bottom pane goes and a right one comes
  const before = layout([
    [slotAt(0, 0), 1],
    [slotAt(1, 0), 2],
  ]);

  // Act
  const after = fitLayout(before, TWO_COLS, [1, 2], new Map([[2, slotAt(1, 0)]]));

  // Assert
  assert.deepEqual(entries(after), [
    [slotAt(0, 0), 1],
    [slotAt(0, 1), 2],
  ]);
});

test("an empty focused pane outside the grid moves focus to the nearest pane", () => {
  // Arrange
  const before = layout([[slotAt(0, 0), 1]], slotAt(1, 1));

  // Act
  const after = fitLayout(before, TWO_COLS, [1], new Map());

  // Assert
  assert.equal(after.focused, slotAt(0, 1));
  assert.equal(clampToGrid(slotAt(3, 3), TWO_BY_TWO), slotAt(1, 1));
});

test("closing a tab shows the background tab next to it in tab order", () => {
  // Arrange: tabs 1..4 in order, 3 was closed (it was at index 2), 1 is in another pane
  const rest = [1, 2, 4];
  const background = new Set([2, 4]);

  // Act
  const next = adjacentCandidate(rest, 2, (id) => background.has(id));
  const last = adjacentCandidate([1, 2], 2, (id) => id !== 1);
  const none = adjacentCandidate([1], 1, () => false);

  // Assert
  assert.equal(next, 4);
  assert.equal(last, 2);
  assert.equal(none, undefined);
  assert.equal(adjacentCandidate([], 0, () => true), undefined);
});

test("a new tab goes to the focused pane if empty, then the first empty pane, then replaces", () => {
  // Arrange
  const focusedEmpty = layout([[slotAt(0, 0), 1]], slotAt(1, 1));
  const otherEmpty = layout([[slotAt(0, 0), 1]], slotAt(0, 0));
  const full = layout(
    [
      [slotAt(0, 0), 1],
      [slotAt(0, 1), 2],
    ],
    slotAt(0, 1),
  );

  // Act & Assert
  assert.equal(slotForNewTab(focusedEmpty, TWO_BY_TWO), slotAt(1, 1));
  assert.equal(slotForNewTab(otherEmpty, TWO_BY_TWO), slotAt(0, 1));
  assert.equal(slotForNewTab(full, TWO_COLS), slotAt(0, 1));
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
