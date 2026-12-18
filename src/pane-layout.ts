// ペイン分割の配置計算 (tabs.ts から使う)。DOM にも Tauri にも触らないので、
// `pnpm test:panes` で node から直接動かせる。

/** 縦横それぞれの最大分割数 (ブレークポイント 3 つ) */
export const MAX_SPLITS = 4;

export interface Grid {
  cols: number;
  rows: number;
}

/**
 * グリッドのセル。`row * MAX_SPLITS + col` で表す。グリッドの大きさに依らない番号なので、
 * 列や行が増減しても同じ位置のセルは同じ番号のまま残る。
 */
export type Slot = number;

/** スロットごとのセッション id と、フォーカス中のスロット */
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
 * 表示領域の大きさから分割数を決める。値を「超えた」ブレークポイントの数だけ増える
 * (ちょうど同じ幅では増えない)。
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

/** グリッドのスロットを読み順 (左上から右へ、次の行へ) で返す */
export function slotsOf(grid: Grid): Slot[] {
  const slots: Slot[] = [];
  for (let row = 0; row < grid.rows; row++) {
    for (let col = 0; col < grid.cols; col++) {
      slots.push(slotAt(row, col));
    }
  }
  return slots;
}

/** グリッドの外のスロットを、行と列をそれぞれ端に寄せた位置へ移す */
export function clampToGrid(slot: Slot, grid: Grid): Slot {
  return slotAt(Math.min(rowOf(slot), grid.rows - 1), Math.min(colOf(slot), grid.cols - 1));
}

/** 隣のスロット。端なら null (回り込まない) */
export function neighbor(slot: Slot, grid: Grid, direction: Direction): Slot | null {
  const row = rowOf(slot) + (direction === "down" ? 1 : direction === "up" ? -1 : 0);
  const col = colOf(slot) + (direction === "right" ? 1 : direction === "left" ? -1 : 0);
  if (row < 0 || col < 0 || row >= grid.rows || col >= grid.cols) {
    return null;
  }
  return slotAt(row, col);
}

/** ペイン数が変わった時、タブの表示順でグループを作り直す */
export function groupTabs<T>(tabs: readonly T[], capacity: number): T[][] {
  const groups: T[][] = [];
  for (let index = 0; index < tabs.length; index += capacity) {
    groups.push(tabs.slice(index, index + capacity));
  }
  return groups;
}

/** ドロップ位置へ挿入し、収まりきらないタブは直後のグループへ移す */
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

/** 選んだグループだけを、左上から順にグリッドに置く */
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

/** スロットの位置と大きさ (表示領域に対する %) */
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
