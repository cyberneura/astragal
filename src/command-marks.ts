// Where the prompts and the last command's output are in the terminal (CYBERNEURA-DEV-1769).
//
// The shell tells with OSC 133: A when it is about to draw a prompt, C when a command starts, D when it has
// finished (shell_integration.rs adds them to zsh; fish and others print them on their own). Handling
// them in xterm's parser, not where the output arrives (chat/context.ts), gives the cursor's row at that very
// point. The rows are xterm markers, so they follow scrolling and reflow, and are disposed when
// their row leaves the scrollback or is cleared.

import type { IBuffer, IDisposable, IMarker, Terminal } from "xterm";

/**
 * A row of the normal buffer.
 *
 * Erasing the screen disposes the markers on it, and there is no way to mark a row of it until that is done.
 * So the top of an erased screen is "the row below this marker", or row 0 (no marker) when nothing is above it.
 */
interface Row {
  marker: IMarker | null;
  below: boolean;
}

/**
 * A place in the text: so many characters into the line that starts at the row. Counted in a whole line, not in a
 * row, because reflow moves a marker with its row but cannot tell where a column has gone.
 */
interface Position {
  row: Row;
  chars: number;
}

interface Output {
  start: Position;
  end: Position;
}

/** What a CSI J erases */
const ERASE_BELOW = 0;
const ERASE_ABOVE = 1;
const ERASE_SCREEN = 2;
const ERASE_SCROLLBACK = 3;

export class CommandMarks implements IDisposable {
  private readonly terminal: Terminal;
  private readonly handlers: IDisposable[];
  private readonly prompts = new Set<IMarker>();
  /** The prompt being shown. Null while a command runs, and before the first prompt */
  private current: Row | null = null;
  /** Where the output of the command being run starts */
  private running: Position | null = null;
  private last: Output | null = null;

  constructor(terminal: Terminal) {
    this.terminal = terminal;
    const { parser } = terminal;
    // Returning false passes the sequence on to xterm's own handling
    this.handlers = [
      parser.registerOscHandler(133, (data) => {
        // `A;k=s` is the prompt of a continued line (PS2), which is part of the command
        if (/^[ACD](;|$)/.test(data) && !/^A;(.*;)?k=s(;|$)/.test(data)) {
          this.boundary(data[0]);
        }
        return false;
      }),
      parser.registerCsiHandler({ final: "J" }, ([kind]) => {
        this.beforeErase(Number(kind ?? ERASE_BELOW));
        return false;
      }),
      // `reset` (RIS) gives the terminal a new buffer without disposing the markers of the old one
      parser.registerEscHandler({ final: "c" }, () => {
        this.forget();
        return false;
      }),
    ];
  }

  dispose(): void {
    this.handlers.forEach((handler) => handler.dispose());
  }

  private forget(): void {
    this.prompts.forEach((prompt) => prompt.dispose());
    this.setCurrent(null);
    this.setRunning(null);
    this.setLast(null);
  }

  private get isNormal(): boolean {
    return this.terminal.buffer.active.type === "normal";
  }

  private boundary(kind: string): void {
    // xterm has no markers in the alternate buffer (full-screen programs)
    if (!this.isNormal) {
      return;
    }
    if (kind === "C") {
      // A prompt that was erased and drawn again (Ctrl+L) has no marker of its own yet
      const line = this.current && this.lineOf(this.current);
      if (line !== null) {
        this.addPrompt(line);
      }
      this.setCurrent(null);
      this.setRunning(this.here());
      return;
    }
    if (this.running) {
      // A without D: the shell does not report the end, but a new prompt means there was one
      this.setLast({ start: this.running, end: this.here(true) });
      this.running = null;
    }
    if (kind === "A") {
      this.setCurrent({ marker: this.addPrompt(this.cursorLine()), below: false });
    }
  }

  // Every marker is called for each line that leaves the scrollback, so the ones no longer needed are disposed

  private setCurrent(row: Row | null): void {
    const marker = this.current?.marker;
    if (marker && !this.prompts.has(marker)) {
      marker.dispose();
    }
    this.current = row;
  }

  private setRunning(position: Position | null): void {
    this.running?.row.marker?.dispose();
    this.running = position;
  }

  private setLast(output: Output | null): void {
    this.last?.start.row.marker?.dispose();
    this.last?.end.row.marker?.dispose();
    this.last = output;
  }

  private addPrompt(line: number): IMarker {
    // A shell that redraws its prompt says A again on the same row
    for (const prompt of this.prompts) {
      if (prompt.line === line) {
        return prompt;
      }
    }
    const marker = this.markerAt(line);
    this.prompts.add(marker);
    marker.onDispose(() => this.prompts.delete(marker));
    return marker;
  }

  private markerAt(line: number): IMarker {
    return this.terminal.registerMarker(line - this.cursorLine());
  }

  private cursorLine(): number {
    const { baseY, cursorY } = this.terminal.buffer.normal;
    return baseY + cursorY;
  }

  /** Null if the row is gone */
  private lineOf({ marker, below }: Row): number | null {
    if (!marker) {
      return 0;
    }
    return marker.isDisposed ? null : marker.line + (below ? 1 : 0);
  }

  /** The cursor's place. @param isEnd The output ends here, so leave out zsh's mark for a missing newline */
  private here(isEnd = false): Position {
    const buffer = this.terminal.buffer.normal;
    const cursor = this.cursorLine();
    let line = cursor;
    while (line > 0 && buffer.getLine(line)?.isWrapped) {
      line--;
    }
    let end: Point = { line: cursor, column: buffer.cursorX };
    if (isEnd && end.column === 0 && line < cursor) {
      end = beforeEolMark(buffer, end);
    }
    let chars = 0;
    for (let y = line; y <= end.line; y++) {
      chars += buffer.getLine(y)?.translateToString(true, 0, y === end.line ? end.column : undefined).length ?? 0;
    }
    return { row: { marker: this.markerAt(line), below: false }, chars };
  }

  /** Erasing disposes the markers in the rows it erases. Move the prompt being shown and the start of the output */
  private beforeErase(kind: number): void {
    if (!this.isNormal) {
      return;
    }
    const current = this.current && this.afterErase(this.current, kind);
    if (current) {
      // zsh draws the prompt again from the top
      this.setCurrent(current);
    }
    const start = this.running && this.afterErase(this.running.row, kind);
    if (start) {
      this.setRunning({ row: start, chars: 0 });
    }
  }

  /** Where what was at `row` starts once `kind` is erased, or null if it is not erased */
  private afterErase(row: Row, kind: number): Row | null {
    const line = this.lineOf(row);
    if (line === null) {
      return null;
    }
    const cursor = this.cursorLine();
    const top = this.terminal.buffer.normal.baseY;
    if (kind === ERASE_SCREEN || kind === ERASE_ABOVE) {
      if (line < top || (kind === ERASE_ABOVE && line > cursor)) {
        return null;
      }
      return top === 0 ? { marker: null, below: false } : { marker: this.markerAt(top - 1), below: true };
    }
    if (kind === ERASE_BELOW && line > cursor) {
      return { marker: this.markerAt(cursor), below: false };
    }
    // The marker counts here, not the row: it may be the one above the screen
    if (kind === ERASE_SCROLLBACK && top > 0 && (row.marker?.line ?? 0) < top) {
      return { marker: this.markerAt(top), below: false };
    }
    return null;
  }

  /** Clear the scrollback and the screen except the cursor's row (Cmd+K), which becomes row 0 */
  clear(): void {
    this.terminal.clear();
    const top: Row = { marker: null, below: false };
    if (this.current) {
      this.setCurrent(top);
    }
    if (this.running) {
      this.setRunning({ row: top, chars: 0 });
    }
  }

  /** Whether there are prompts to move between. If not, the key belongs to the program in the terminal */
  get canMove(): boolean {
    return this.isNormal && (this.prompts.size > 0 || this.current !== null);
  }

  /**
   * Scroll so that the previous (-1) or next (1) prompt is at the top, counted from the row now at
   * the top. Does nothing when there is none.
   */
  move(step: -1 | 1): void {
    const top = this.terminal.buffer.active.viewportY;
    const lines = [...this.prompts].map((prompt) => prompt.line);
    const current = this.current && this.lineOf(this.current);
    if (current !== null) {
      lines.push(current);
    }
    const onSide = lines.filter((line) => (step === 1 ? line > top : line < top));
    if (onSide.length > 0) {
      this.terminal.scrollToLine(onSide.reduce((a, b) => (step === 1 ? Math.min(a, b) : Math.max(a, b))));
    }
  }

  /**
   * The output of the last finished command, without blank lines at its end. "" if there is none (left).
   *
   * It is read from the screen: a progress bar is as it was at the end, and rows that have left the scrollback
   * are missing. A line that wraps on the screen is one line.
   */
  lastOutput(): string {
    const end = this.last && this.lineOf(this.last.end.row);
    if (!this.last || end === null) {
      return "";
    }
    let start = { line: this.lineOf(this.last.start.row), chars: this.last.start.chars };
    const buffer = this.terminal.buffer.normal;
    if (start.line === null) {
      // In a full buffer the start has scrolled out, and the rows that are left start at the top. Otherwise
      // something has taken its row away, and there is no telling what is above
      if (buffer.length < this.terminal.rows + (this.terminal.options.scrollback ?? 0)) {
        return "";
      }
      start = { line: 0, chars: 0 };
    }
    const lines: string[] = [];
    for (let y = start.line ?? 0; y <= end || buffer.getLine(y)?.isWrapped; y++) {
      const row = buffer.getLine(y);
      if (!row) {
        break;
      }
      // Trimmed in wrapped rows too: it keeps spaces that were written, and drops the empty cell at the end of a
      // row that a wide character did not fit in
      const text = row.translateToString(true);
      if (row.isWrapped && lines.length > 0) {
        lines[lines.length - 1] += text;
      } else {
        lines.push(text);
      }
    }
    lines.push((lines.pop() ?? "").slice(0, this.last.end.chars));
    lines[0] = lines[0].slice(start.chars);
    // Mostly not the command's: many prompts print a blank line above themselves
    while (lines.length > 0 && lines[lines.length - 1].trim() === "") {
      lines.pop();
    }
    return lines.join("\n");
  }
}

interface Point {
  line: number;
  column: number;
}

/**
 * The end of output that has no newline at its end. zsh gets to the next row by printing a bold, inverse `%`
 * (`#` for root) and a row of spaces (PROMPT_SP) before it says D. These are not the command's.
 * A PROMPT_EOL_MARK of the user's own cannot be told from the output and stays.
 */
function beforeEolMark(buffer: IBuffer, end: Point): Point {
  const line = end.line - 1;
  const row = buffer.getLine(line);
  for (let x = (row?.length ?? 0) - 1; x >= 0; x--) {
    const cell = row?.getCell(x);
    const chars = cell?.getChars().trim();
    if (chars) {
      const isMark = (chars === "%" || chars === "#") && cell?.isBold() && cell.isInverse();
      return isMark ? { line, column: x } : end;
    }
  }
  return end;
}
