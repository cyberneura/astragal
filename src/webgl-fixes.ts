// Fixes for drawing bugs of xterm-addon-webgl 0.16. Independent of Tauri and xterm, read directly from tests/.
// Recheck each one when moving to @xterm/addon-webgl (0.18 still has the one in resize).

interface Model {
  cursor?: { y: number };
  lineLengths: Uint32Array;
  resize(cols: number, rows: number): void;
  clear(): void;
}

/** The private renderer of the addon */
interface Renderer {
  _model: Model;
  _rectangleRenderer: { value?: { updateCursor(model: Model): void; updateBackgrounds(model: Model): void } };
  _onRequestRedraw: { fire(range: { start: number; end: number }): void };
  _cursorBlinkStateManager?: { clear?(): void };
  _updateModel(start: number, end: number): void;
  _requestRedrawCursor(): void;
}

interface TerminalState {
  readonly rows: number;
  readonly buffer: { readonly active: { baseY: number; viewportY: number; cursorY: number } };
}

/** Returns what to call before the addon is disposed */
export function fixWebglRenderer(addon: unknown, terminal: TerminalState): () => void {
  const renderer = (addon as { _renderer?: Renderer })._renderer;
  if (
    typeof renderer?._updateModel !== "function" ||
    typeof renderer._requestRedrawCursor !== "function" ||
    typeof renderer._model?.resize !== "function" ||
    typeof renderer._model.clear !== "function"
  ) {
    console.warn("Unexpected shape of xterm-addon-webgl; its drawing bugs are not fixed");
    return () => {};
  }
  const scrolled = (): number => terminal.buffer.active.baseY - terminal.buffer.active.viewportY;
  const cursorRow = (): number => terminal.buffer.active.cursorY + scrolled();

  // The per-row array is only remade when the number of cells changes. From 100x24 to 80x30 it stays at 24
  // entries, and the last 6 rows are never drawn
  const model = renderer._model;
  const resize = model.resize;
  model.resize = function (cols, rows) {
    resize.call(this, cols, rows);
    if (this.lineLengths.length !== rows) {
      this.lineLengths = new Uint32Array(rows);
    }
  };

  // Backgrounds are only rebuilt when a cell changed. Clearing the model (switching to an empty alternate buffer)
  // does not count as a change, so the old backgrounds and block cursor would stay on screen
  let cleared = false;
  const clear = model.clear;
  model.clear = function () {
    clear.call(this);
    cleared = true;
  };

  let drawnCursorRow: number | undefined;
  const updateModel = renderer._updateModel;
  renderer._updateModel = function (start, end) {
    // The cursor is forgotten when its row is not among the redrawn ones, so always include it. The row it was
    // drawn on before must be redrawn too, or a block cursor stays there: xterm reports the wrong rows while
    // scrolled back
    const row = cursorRow();
    const include = [row, drawnCursorRow].filter((r) => r !== undefined && r < terminal.rows) as number[];
    updateModel.call(this, Math.min(start, ...include), Math.max(end, ...include));
    drawnCursorRow = this._model.cursor ? row : undefined;
    const rectangles = this._rectangleRenderer.value;
    if (cleared) {
      cleared = false;
      rectangles?.updateBackgrounds(this._model);
    }
    // Bar, underline and unfocused cursors are placed without the scroll offset
    if (this._model.cursor && scrolled() > 0) {
      this._model.cursor.y = row;
      rectangles?.updateCursor(this._model);
    }
  };

  // Blinking redraws the cursor's row, also without the scroll offset
  renderer._requestRedrawCursor = function () {
    const row = cursorRow();
    if (row < terminal.rows) {
      this._onRequestRedraw.fire({ start: row, end: row });
    }
  };

  // The blink timer is not disposed with the renderer and would keep it alive
  return () => renderer._cursorBlinkStateManager?.clear?.();
}
