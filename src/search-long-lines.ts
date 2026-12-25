import type { SearchAddon } from "xterm-addon-search";

/** Joined text of a line and its wrapped rows, and where each row starts in that text */
type LineCacheEntry = [text: string, rowOffsets: number[]];

interface Position {
  startRow: number;
  startCol: number;
}

interface FindOptions {
  regex?: boolean;
  wholeWord?: boolean;
  caseSensitive?: boolean;
}

interface Match {
  term: string;
  row: number;
  col: number;
  size: number;
}

/** The private parts of xterm-addon-search 0.13 used here */
interface Internals {
  _terminal?: {
    cols: number;
    buffer: { active: { type: string; length: number; getLine(y: number): { isWrapped: boolean } | undefined } };
  };
  _linesCache?: LineCacheEntry[];
  _findInLine(term: string, position: Position, options?: FindOptions, reverse?: boolean): Match | undefined;
  _bufferColsToStringOffset(row: number, cols: number): number;
  _stringLengthToBufferSize(row: number, length: number): number;
  _translateBufferLineToStringWithWrap(row: number, trimRight: boolean): LineCacheEntry;
}

/** A line with all its wrapped rows (head to end) */
interface Line {
  head: number;
  end: number;
  text: string;
  rowOffsets: number[];
  lowerCaseText?: string;
  miss?: { term: string; caseSensitive: boolean; col: number };
}

/**
 * Keep searches fast when one line wraps over thousands of rows (minified JSON and the like).
 *
 * xterm-addon-search 0.13 searches such a line again from every one of its rows. Each time, and for
 * every match, it walks back to the first row, counts the cells up to the position and lowercases the
 * whole line. That is quadratic: a few thousand rows freeze the window.
 *
 * No match is lost, and two kinds the addon misses are found: after a wide character that did not fit
 * at the end of a row, and in a line whose first rows were trimmed from the scrollback.
 * These are private methods, so leave the addon as it is if they are absent.
 */
export function speedUpLongLines(search: SearchAddon): void {
  const addon = search as unknown as Internals;
  const findInLine = addon._findInLine;
  if (
    !findInLine ||
    !addon._bufferColsToStringOffset ||
    !addon._stringLengthToBufferSize ||
    !addon._translateBufferLineToStringWithWrap
  ) {
    return;
  }

  // The line searched last. The addon drops its cache array whenever the text may have changed
  const lastLine = new WeakMap<LineCacheEntry[], Line>();

  // Once the scrollback is full, xterm's getLine goes around: the row after the last one is row 0. If that
  // is the rest of a trimmed line, the addon takes it for a continuation of the last line
  function translate(head: number, rows: number): LineCacheEntry {
    const [text, rowOffsets] = addon._translateBufferLineToStringWithWrap(head, true);
    const count = rows - head;
    return rowOffsets.length > count ? [text.slice(0, rowOffsets[count]), rowOffsets.slice(0, count)] : [text, rowOffsets];
  }

  function lineAt(row: number, cache: LineCacheEntry[], rows: number, isWrapped: (row: number) => boolean): Line {
    const last = lastLine.get(cache);
    if (last && row >= last.head && row <= last.end) {
      return last;
    }
    let head = row;
    while (head > 0 && isWrapped(head)) {
      head--;
    }
    const [text, rowOffsets] = (cache[head] ??= translate(head, rows));
    const line = { head, end: head + rowOffsets.length - 1, text, rowOffsets };
    lastLine.set(cache, line);
    return line;
  }

  addon._findInLine = (term, position, options = {}, reverse = false) => {
    const terminal = addon._terminal;
    const cache = addon._linesCache;
    const buffer = terminal?.buffer.active;
    // With regex and wholeWord, a miss from one column does not rule out a match from a later one.
    // The alternate buffer is one screen at most, and its rows can be wider than the terminal after a resize
    if (options.regex || options.wholeWord || !terminal || !cache || buffer?.type !== "normal") {
      return findInLine.call(addon, term, position, options, reverse);
    }

    const { cols } = terminal;
    const row = position.startRow;
    if (row >= buffer.length) {
      return undefined;
    }
    const isWrapped = (y: number) => buffer.getLine(y)?.isWrapped ?? false;
    if (reverse && row > 0 && isWrapped(row)) {
      // The caller goes up row by row and searches the line when it gets to its first row
      position.startCol += cols;
      return undefined;
    }

    const line = lineAt(row, cache, buffer.length, isWrapped);
    const { head, rowOffsets, miss } = line;
    const col = position.startCol + (row - head) * cols;
    const caseSensitive = options.caseSensitive ?? false;
    if (!reverse && miss && miss.term === term && miss.caseSensitive === caseSensitive && col >= miss.col) {
      return undefined;
    }

    const text = caseSensitive ? line.text : (line.lowerCaseText ??= line.text.toLowerCase());
    const needle = caseSensitive ? term : term.toLowerCase();
    const skipped = Math.min(Math.floor(col / cols), rowOffsets.length - 1);
    const offset = rowOffsets[skipped] + addon._bufferColsToStringOffset(head + skipped, col - skipped * cols);
    let index: number;
    if (reverse) {
      index = offset >= needle.length ? text.lastIndexOf(needle, offset - needle.length) : -1;
    } else {
      index = text.indexOf(needle, offset);
    }
    if (index < 0) {
      if (!reverse) {
        line.miss = { term, caseSensitive, col };
      }
      return undefined;
    }

    const cellAt = (at: number, from: number) => {
      let i = from;
      while (i < rowOffsets.length - 1 && at >= rowOffsets[i + 1]) {
        i++;
      }
      return { i, col: addon._stringLengthToBufferSize(head + i, at - rowOffsets[i]) };
    };
    const start = cellAt(index, 0);
    const end = cellAt(index + term.length, start.i);
    return {
      term,
      row: head + start.i,
      col: start.col,
      size: end.col - start.col + cols * (end.i - start.i),
    };
  };
}
