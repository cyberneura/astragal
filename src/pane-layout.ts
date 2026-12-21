// Layout calculations for split panes (used from tabs.ts). It touches neither the DOM nor Tauri, so
// `pnpm test:panes` can run it directly from node.

/** Maximum number of splits in each direction (3 breakpoints) */
export const MAX_SPLITS = 4;

export interface Grid {
  cols: number;
  rows: number;
}

/**
 * A cell of the grid, numbered `row * MAX_SPLITS + col`. The number does not depend on the grid size, so
 * the cell at the same position keeps the same number when columns or rows are added or removed.
 */
export type Slot = number;

/** The session id for each slot, and the focused slot */
export interface Layout {
  slots: Map<Slot, number>;
  focused: Slot;
}

export type Direction = "left" | "right" | "up" | "down";

export function slotAt(row: number, col: number): Slot {
  return row * MAX_SPLITS + col;
}

export function rowOf(slot: Slot): number {
  return Math.floor(slot / MAX_SPLITS);
}

export function colOf(slot: Slot): number {
  return slot % MAX_SPLITS;
}

/**
 * Decide the number of splits from the size of the display area. It grows by the number of breakpoints
 * the value "exceeds" (being exactly equal does not add one).
 */
export function gridFor(
  width: number,
  height: number,
  columnBreakpoints: readonly number[],
  rowBreakpoints: readonly number[],
): Grid {
  const splits = (size: number, breakpoints: readonly number[]) =>
    Math.min(MAX_SPLITS, 1 + breakpoints.filter((point) => size > point).length);
  return { cols: splits(width, columnBreakpoints), rows: splits(height, rowBreakpoints) };
}

/** Return the grid's slots in reading order (from top left to the right, then the next row) */
export function slotsOf(grid: Grid): Slot[] {
  const slots: Slot[] = [];
  for (let row = 0; row < grid.rows; row++) {
    for (let col = 0; col < grid.cols; col++) {
      slots.push(slotAt(row, col));
    }
  }
  return slots;
}

/** Move slots outside the grid to the position with the row and column each clamped to the edge */
export function clampToGrid(slot: Slot, grid: Grid): Slot {
  return slotAt(Math.min(rowOf(slot), grid.rows - 1), Math.min(colOf(slot), grid.cols - 1));
}

/** The adjacent slot. null at the edge (no wrapping) */
export function neighbor(slot: Slot, grid: Grid, direction: Direction): Slot | null {
  const row = rowOf(slot) + (direction === "down" ? 1 : direction === "up" ? -1 : 0);
  const col = colOf(slot) + (direction === "right" ? 1 : direction === "left" ? -1 : 0);
  if (row < 0 || col < 0 || row >= grid.rows || col >= grid.cols) {
    return null;
  }
  return slotAt(row, col);
}

/** When the pane count changes, rebuild the groups in the tabs' display order */
export function groupTabs<T>(tabs: readonly T[], capacity: number): T[][] {
  const groups: T[][] = [];
  for (let index = 0; index < tabs.length; index += capacity) {
    groups.push(tabs.slice(index, index + capacity));
  }
  return groups;
}

/** Insert at the drop position, and move tabs that no longer fit into the next group */
export function moveTab<T>(groups: T[][], tab: T, target: T, before: boolean, capacity: number): void {
  const source = groups.find((group) => group.includes(tab));
  const destination = groups.find((group) => group.includes(target));
  if (!source || !destination || tab === target) {
    return;
  }

  source.splice(source.indexOf(tab), 1);
  destination.splice(destination.indexOf(target) + (before ? 0 : 1), 0, tab);
  if (source.length === 0) {
    groups.splice(groups.indexOf(source), 1);
  }
  if (destination.length > capacity) {
    groups.splice(groups.indexOf(destination) + 1, 0, destination.splice(capacity));
  }
}

/** Place only the selected group on the grid, in order from the top left */
export function layoutForGroup(
  order: readonly number[],
  grid: Grid,
  focusedTab: number | null,
  fallback: Slot = slotAt(0, 0),
): Layout {
  const cells = slotsOf(grid);
  const slots = new Map<Slot, number>();
  let focused = clampToGrid(fallback, grid);
  order.forEach((id, index) => {
    slots.set(cells[index], id);
    if (id === focusedTab) {
      focused = cells[index];
    }
  });
  return { slots, focused };
}

/** Position and size of a slot (in % of the display area) */
export function slotRect(
  slot: Slot,
  grid: Grid,
): { left: number; top: number; width: number; height: number } {
  return {
    left: (colOf(slot) * 100) / grid.cols,
    top: (rowOf(slot) * 100) / grid.rows,
    width: 100 / grid.cols,
    height: 100 / grid.rows,
  };
}
