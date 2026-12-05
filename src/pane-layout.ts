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

export function inGrid(slot: Slot, grid: Grid): boolean {
  return rowOf(slot) < grid.rows && colOf(slot) < grid.cols;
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

/**
 * グリッドが変わった時の配置を作る。
 *
 * - グリッドに残るスロットのセッションはその場に残す
 * - フォーカス中のセッションのスロットが消える時は、端へ寄せた位置へ移す
 *   (そこにいたセッションの方を背面へ回す)。作業中の端末が見えなくならないように
 * - 空いたスロットは、ペインに出ていないセッションで埋める。以前そのスロットにいた
 *   ものを優先し (縮めて戻した時に元の位置へ戻るように)、残りは `order` の順で選ぶ。
 *   足りなければ空のまま残す
 *
 * @param order 全セッションの id を、埋める時に優先する順に並べたもの (最近使った順)
 * @param lastSlot セッションが最後にいたスロット
 */
export function fitLayout(
  layout: Layout,
  grid: Grid,
  order: readonly number[],
  lastSlot: ReadonlyMap<number, Slot>,
): Layout {
  const focusedSession = layout.slots.get(layout.focused);
  const focused = clampToGrid(layout.focused, grid);
  const slots = new Map<Slot, number>();
  for (const [slot, id] of layout.slots) {
    if (inGrid(slot, grid)) {
      slots.set(slot, id);
    }
  }
  if (focusedSession !== undefined && !inGrid(layout.focused, grid)) {
    slots.set(focused, focusedSession);
  }

  const placed = new Set(slots.values());
  const empty = slotsOf(grid).filter((slot) => !slots.has(slot));
  const place = (slot: Slot, id: number) => {
    slots.set(slot, id);
    placed.add(id);
  };
  for (const slot of empty) {
    const returning = order.find((id) => !placed.has(id) && lastSlot.get(id) === slot);
    if (returning !== undefined) {
      place(slot, returning);
    }
  }
  for (const slot of empty) {
    if (slots.has(slot)) {
      continue;
    }
    const next = order.find((id) => !placed.has(id));
    if (next === undefined) {
      break;
    }
    place(slot, next);
  }
  return { slots, focused };
}

/**
 * タブを閉じた後に、そのスロットへ出すセッション。表示順で閉じたタブの位置にあったもの
 * (無ければその左) から外側へ探す。1 ペインでは従来の「閉じたら隣のタブ」と同じになる。
 *
 * @param rest 閉じたタブを除いた、表示順のセッション id
 * @param index 閉じたタブがあった位置
 * @param available ペインに出ていない (選んでよい) セッションか
 */
export function adjacentCandidate(
  rest: readonly number[],
  index: number,
  available: (id: number) => boolean,
): number | undefined {
  const start = Math.min(index, rest.length - 1);
  for (let i = start; i < rest.length; i++) {
    if (available(rest[i])) return rest[i];
  }
  for (let i = start - 1; i >= 0; i--) {
    if (available(rest[i])) return rest[i];
  }
  return undefined;
}

/**
 * 新しいタブ (Cmd+T、`astragal -e`) を出すスロット。フォーカス中のスロットが空ならそこ、
 * 他に空いたペインがあれば読み順で最初のもの、無ければフォーカス中のスロット
 * (そこにいたセッションは背面へ回る)。
 */
export function slotForNewTab(layout: Layout, grid: Grid): Slot {
  if (!layout.slots.has(layout.focused)) {
    return layout.focused;
  }
  return slotsOf(grid).find((slot) => !layout.slots.has(slot)) ?? layout.focused;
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
