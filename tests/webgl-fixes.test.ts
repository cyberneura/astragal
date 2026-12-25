import { test } from "node:test";
import assert from "node:assert/strict";
import { fixWebglRenderer } from "../src/webgl-fixes.ts";

/** Behaves like the buggy parts of xterm-addon-webgl 0.16 */
function setup(active: { baseY: number; viewportY: number; cursorY: number }) {
  const log: string[] = [];
  const renderer = {
    _model: {
      cursor: undefined as { y: number } | undefined,
      lineLengths: new Uint32Array(24),
      cells: 2400,
      resize(cols: number, rows: number) {
        if (this.cells !== cols * rows) {
          this.cells = cols * rows;
          this.lineLengths = new Uint32Array(rows);
        }
      },
      clear() {},
    },
    _rectangleRenderer: {
      value: {
        updateCursor: (model: any) => log.push(`cursor ${model.cursor?.y}`),
        updateBackgrounds: () => log.push("backgrounds"),
      },
    },
    _onRequestRedraw: { fire: (range: any) => log.push(`redraw ${range.start}-${range.end}`) },
    _cursorBlinkStateManager: { clear: () => log.push("blink stopped") },
    _updateModel(start: number, end: number) {
      log.push(`update ${start}-${end}`);
      const row = active.baseY + active.cursorY - active.viewportY;
      this._model.cursor = row >= start && row <= end ? { y: active.cursorY } : undefined;
    },
    _requestRedrawCursor() {},
  };
  const stop = fixWebglRenderer({ _renderer: renderer }, { rows: 24, buffer: { active } });
  return { renderer, log, stop };
}

test("rows are not lost when a resize keeps the number of cells", () => {
  const { renderer } = setup({ baseY: 0, viewportY: 0, cursorY: 0 });
  renderer._model.resize(80, 30);
  assert.equal(renderer._model.lineLengths.length, 30);
});

test("a partial redraw while scrolled back keeps the cursor, on its own row", () => {
  const { renderer, log } = setup({ baseY: 50, viewportY: 47, cursorY: 4 });
  renderer._updateModel(4, 4);
  assert.deepEqual(log, ["update 4-7", "cursor 7"]);
  assert.equal(renderer._model.cursor?.y, 7);
});

test("blinking redraws the row the cursor is on, and nothing once it is scrolled out", () => {
  const active = { baseY: 50, viewportY: 47, cursorY: 4 };
  const { renderer, log } = setup(active);
  renderer._requestRedrawCursor();
  active.viewportY = 0;
  renderer._requestRedrawCursor();
  assert.deepEqual(log, ["redraw 7-7"]);
});

test("a cursor scrolled out of view does not widen the redraw", () => {
  const { renderer, log } = setup({ baseY: 50, viewportY: 0, cursorY: 4 });
  renderer._updateModel(2, 3);
  assert.deepEqual(log, ["update 2-3"]);
});

test("the row a cursor leaves is redrawn, also when it moves out of view", () => {
  const active = { baseY: 50, viewportY: 28, cursorY: 1 };
  const { renderer, log } = setup(active);
  renderer._updateModel(1, 1);
  active.cursorY = 2;
  renderer._updateModel(1, 2);
  renderer._updateModel(1, 2);
  assert.deepEqual(log.filter((l) => l.startsWith("update ")), ["update 1-23", "update 1-23", "update 1-2"]);
});

test("backgrounds are rebuilt once after the model is cleared", () => {
  const { renderer, log } = setup({ baseY: 0, viewportY: 0, cursorY: 0 });
  renderer._model.clear();
  renderer._updateModel(0, 0);
  renderer._updateModel(0, 0);
  assert.deepEqual(log, ["update 0-0", "backgrounds", "update 0-0"]);
});

test("the blink timer is stopped, and an unknown shape is left alone", () => {
  const { log, stop } = setup({ baseY: 0, viewportY: 0, cursorY: 0 });
  stop();
  assert.deepEqual(log, ["blink stopped"]);
  assert.doesNotThrow(fixWebglRenderer({}, { rows: 1, buffer: { active: { baseY: 0, viewportY: 0, cursorY: 0 } } }));
});
