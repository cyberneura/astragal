import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import { speedUpLongLines } from "../src/search-long-lines.ts";

// The addon is a browser bundle: it looks for `self` when loaded and uses window's timers
Object.assign(globalThis, { self: globalThis, window: globalThis });
const { SearchAddon } = createRequire(import.meta.url)("xterm-addon-search");

const COLS = 10;
let cellReads = 0;

/** One buffer row per screen row. A wide character takes a width 2 cell and a width 0 cell */
function rowsOf(text: string): { cells: [string, number][]; isWrapped: boolean }[] {
  const rows: { cells: [string, number][]; isWrapped: boolean }[] = [{ cells: [], isWrapped: false }];
  for (const char of text) {
    const width = char > "\u1100" ? 2 : 1;
    if (rows.at(-1)!.cells.length + width > COLS) {
      rows.push({ cells: [], isWrapped: true });
    }
    rows.at(-1)!.cells.push([char, width]);
    if (width === 2) {
      rows.at(-1)!.cells.push(["", 0]);
    }
  }
  for (const { cells } of rows) {
    while (cells.length < COLS) {
      cells.push(["", 1]);
    }
  }
  return rows;
}

function terminalOf(lines: string[]) {
  const rows = lines.flatMap(rowsOf).map(({ cells, isWrapped }) => ({
    isWrapped,
    length: COLS,
    getCell(x: number) {
      cellReads++;
      const cell = cells[x];
      return cell && {
        getChars: () => cell[0],
        getCode: () => cell[0].codePointAt(0) ?? 0,
        getWidth: () => cell[1],
      };
    },
    translateToString(trimRight: boolean) {
      const text = cells.map(([char, width]) => (width ? char || " " : "")).join("");
      return trimRight ? text.trimEnd() : text;
    },
  }));
  const none = () => ({ dispose() {} });
  return {
    cols: COLS,
    rows: 1,
    buffer: { active: { type: "normal", baseY: rows.length - 1, length: rows.length, getLine: (y: number) => rows[y] } },
    onWriteParsed: none,
    onResize: none,
    onCursorMove: none,
    clearSelection() {},
  };
}

/** Every match in order, the way the addon collects the highlights */
function allMatches(lines: string[], term: string, fast: boolean, options = {}): string[] {
  const addon = new SearchAddon();
  if (fast) {
    speedUpLongLines(addon);
  }
  addon.activate(terminalOf(lines));
  const found: string[] = [];
  let row = 0;
  let col = 0;
  for (let i = 0; i < 500; i++) {
    const match = addon._find(term, row, col, options);
    if (!match) {
      break;
    }
    found.push(`${match.row}:${match.col}+${match.size}`);
    const atEnd = match.col + match.term.length >= COLS;
    row = atEnd ? match.row + 1 : match.row;
    col = atEnd ? 0 : match.col + 1;
  }
  addon._destroyLinesCache();
  return found;
}

/** For every row, the match the addon finds when it searches upwards from the end of that row */
function matchesAbove(lines: string[], term: string, fast: boolean): string[] {
  const addon = new SearchAddon();
  if (fast) {
    speedUpLongLines(addon);
  }
  const terminal = terminalOf(lines);
  addon.activate(terminal);
  addon._initLinesCache();
  const found: string[] = [];
  for (let from = 0; from < terminal.buffer.active.length; from++) {
    const position = { startRow: from, startCol: COLS };
    let match;
    for (let y = from; y >= 0 && !match; y--) {
      position.startRow = y;
      match = addon._findInLine(term, position, {}, true);
    }
    found.push(match ? `${match.row}:${match.col}+${match.size}` : "none");
  }
  addon._destroyLinesCache();
  return found;
}

function randomLines(seed: number, alphabet: string): string[] {
  let state = seed;
  const next = (max: number) => {
    state = (state * 1103515245 + 12345) % 2147483648;
    return Math.floor((state / 2147483648) * max);
  };
  return Array.from({ length: 6 }, () =>
    Array.from({ length: next(60) }, () => alphabet[next(alphabet.length)]).join(""),
  );
}

test("finds the same matches as the original addon", () => {
  let matches = 0;
  for (let seed = 1; seed <= 30; seed++) {
    const lines = randomLines(seed, "abAB ");
    for (const term of ["a", "ab", "bab", "zz"]) {
      for (const options of [{}, { caseSensitive: true }, { wholeWord: true }, { regex: true }]) {
        const expected = allMatches(lines, term, false, options);
        assert.deepEqual(allMatches(lines, term, true, options), expected, `seed ${seed} term ${term}`);
        matches += expected.length;
      }
      assert.deepEqual(matchesAbove(lines, term, true), matchesAbove(lines, term, false), `seed ${seed} up`);
    }
  }
  assert.ok(matches > 1000);
});

test("finds every match after wide characters that do not fit at the end of a row", () => {
  // 3 cells + 3 wide characters leave one empty cell at the end of the first row
  const lines = ["abc" + "漢".repeat(8) + "abab"];
  assert.deepEqual(allMatches(lines, "ab", true), ["0:0+2", "2:0+2", "2:2+2"]);
});

test("a miss in one line does not hide matches in other lines or for other terms", () => {
  const addon = new SearchAddon();
  speedUpLongLines(addon);
  addon.activate(terminalOf(["x".repeat(35) + "end", "needle"]));
  assert.equal(addon._find("zz", 0, 0, {}), undefined);
  assert.equal(addon._find("needle", 0, 0, {}).row, 4);
  assert.equal(addon._find("end", 0, 0, {}).row, 3);
  addon._destroyLinesCache();
});

test("a miss is only reused for the same term and later columns of the same line", () => {
  const addon = new SearchAddon();
  speedUpLongLines(addon);
  addon.activate(terminalOf(["Needle" + "x".repeat(30)]));
  const find = (term: string, startRow: number, options = {}) =>
    addon._findInLine(term, { startRow, startCol: 0 }, options)?.row;
  addon._initLinesCache();
  assert.equal(find("needle", 2), undefined);
  assert.equal(find("needle", 0), 0);
  assert.equal(find("zz", 0), undefined);
  assert.equal(find("needle", 0), 0);
  assert.equal(find("needle", 0, { caseSensitive: true }), undefined);
  assert.equal(find("needle", 0), 0);
  addon._destroyLinesCache();
});

test("finds matches in a line whose first rows were trimmed from the scrollback", () => {
  const addon = new SearchAddon();
  speedUpLongLines(addon);
  const terminal = terminalOf(["x".repeat(25) + "needle", "next"]);
  terminal.buffer.active.getLine(0).isWrapped = true;
  addon.activate(terminal);
  assert.equal(addon._find("needle", 0, 0, {}).row, 2);
  const position = { startRow: 0, startCol: COLS * 4 };
  assert.equal(addon._findInLine("needle", position, {}, true).row, 2);
  addon._destroyLinesCache();
});

test("does not read past the last row when the scrollback is full", () => {
  const addon = new SearchAddon();
  speedUpLongLines(addon);
  const terminal = terminalOf(["x".repeat(25) + "needle", "$"]);
  const { active } = terminal.buffer;
  const { getLine } = active;
  getLine(0).isWrapped = true;
  active.getLine = (y: number) => getLine(y % active.length);
  addon.activate(terminal);
  assert.equal(addon._find("needle", 0, 0, {}).row, 2);
  assert.equal(addon._find("needle", 3, 0, {}), undefined);
  assert.equal(addon._find("needle", active.length, 0, {}), undefined);
  addon._destroyLinesCache();
});

test("stops when one line without a line break fills the whole scrollback", () => {
  const addon = new SearchAddon();
  speedUpLongLines(addon);
  const terminal = terminalOf(["x".repeat(25) + "needle"]);
  const { active } = terminal.buffer;
  const { getLine } = active;
  let calls = 0;
  getLine(0).isWrapped = true;
  active.getLine = (y: number) => {
    assert.ok(++calls < 1000, "keeps going around the buffer");
    return getLine(y % active.length);
  };
  addon.activate(terminal);
  assert.equal(addon._find("needle", 0, 0, {}).row, 2);
  assert.equal(addon._find("zz", 0, 0, {}), undefined);
  addon._destroyLinesCache();
});

test("the work grows linearly with the length of a wrapped line", (t) => {
  const lowerCase = t.mock.method(String.prototype, "toLowerCase");
  const work = (rows: number, text: string) => {
    cellReads = 0;
    lowerCase.mock.resetCalls();
    allMatches([text.repeat(rows)], "zz", true);
    const lowered = lowerCase.mock.calls.reduce((sum, call) => sum + (call.this as unknown as string).length, 0);
    return cellReads + lowered;
  };
  const missing = "x".repeat(COLS);
  assert.ok(work(2000, missing) < work(200, missing) * 15);
  // One match every 10 rows, so the longer line also has 10 times the matches
  const matching = "x".repeat(COLS * 10 - 2) + "zz";
  assert.ok(work(200, matching) < work(20, matching) * 15);
});
