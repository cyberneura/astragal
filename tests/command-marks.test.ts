import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import type { Terminal as XTerminal } from "xterm";
import { CommandMarks } from "../src/command-marks.ts";

// The real xterm, never opened: the buffer, the parser and the markers work without a page. Its bundle
// only needs these to load
const canvas = { getContext: () => ({ createLinearGradient: () => ({}) }) };
Object.assign(globalThis, { self: globalThis, window: globalThis, document: { createElement: () => canvas } });
const { Terminal } = createRequire(import.meta.url)("xterm");

const A = "\x1b]133;A\x07";
const C = "\x1b]133;C\x07";
const D = "\x1b]133;D;0\x07";

interface Shell {
  terminal: XTerminal;
  marks: CommandMarks;
  write: (data: string) => Promise<void>;
  /** What zsh prints for a command, from Enter to the next prompt */
  run: (command: string, output: string) => Promise<void>;
  top: () => string;
}

function shell(cols = 20, rows = 5, scrollback = 1000): Shell {
  const terminal: XTerminal = new Terminal({ cols, rows, scrollback, allowProposedApi: true });
  // Scrolling goes through the viewport, which only an opened terminal has. 1 is ScrollSource.VIEWPORT
  const core = (terminal as any)._core;
  core.viewport = { scrollLines: (count: number) => core.scrollLines(count, false, 1), reset() {}, syncScrollArea() {} };
  const marks = new CommandMarks(terminal);
  const write = (data: string) => new Promise<void>((done) => terminal.write(data, done));
  const prompt = (): string => {
    // PROMPT_SP: an inverse % and a row of spaces, then back to the start of the row it ended up in
    const spaces = " ".repeat(terminal.cols - 1);
    return `\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m${spaces}\r \r`;
  };
  const drawn = `${A}\r\x1b[0m\x1b[J$ `;
  return {
    terminal,
    marks,
    write,
    run: async (command, output) => {
      await write(`${command}\r\r\n${C}${output}`);
      await write(`${prompt()}${D}${drawn}`);
    },
    top: () => terminal.buffer.active.getLine(terminal.buffer.active.viewportY)!.translateToString(true),
  };
}

const started = async (...size: number[]): Promise<Shell> => {
  const s = shell(...size);
  await s.write(`${A}\r\x1b[0m\x1b[J$ `);
  return s;
};
const numbers = (count: number): string => Array.from({ length: count }, (_, i) => `${i}\r\n`).join("");

test("moves prompt by prompt and stays at the ends", async () => {
  const s = await started();
  await s.run("one", numbers(8));
  await s.run("two", numbers(8));
  await s.run("three", numbers(8));
  const seen: string[] = [];
  for (let i = 0; i < 4; i++) {
    s.marks.move(-1);
    seen.push(s.top());
  }
  assert.deepEqual(seen, ["$ three", "$ two", "$ one", "$ one"]);
  s.marks.move(1);
  assert.equal(s.top(), "$ two");
  s.marks.move(1);
  s.marks.move(1);
  const { buffer } = s.terminal;
  assert.equal(buffer.active.viewportY, buffer.active.baseY, "the prompt being shown is at the bottom");
  s.marks.move(1);
  assert.equal(buffer.active.viewportY, buffer.active.baseY);
});

test("the key belongs to the program without prompts and in a full-screen program", async () => {
  const s = shell();
  await s.write(`bash$ ls\r\n${numbers(9)}bash$ `);
  assert.equal(s.marks.canMove, false);
  await s.write(A);
  assert.equal(s.marks.canMove, true);
  await s.write("\x1b[?1049h");
  assert.equal(s.marks.canMove, false);
  // A shell inside it (tmux without its own handling) leaves no marks
  await s.write(`${C}x${D}${A}\x1b[?1049l`);
  assert.equal(s.marks.canMove, true);
  assert.equal(s.marks.lastOutput(), "");
});

test("copies only the output of the last finished command", async () => {
  const s = await started();
  assert.equal(s.marks.lastOutput(), "");
  await s.run("echo a", "first\r\n");
  await s.run("echo b", "  second\r\n\r\nthird\r\n");
  assert.equal(s.marks.lastOutput(), "  second\n\nthird");
  await s.write(`sleep\r\r\n${C}not yet`);
  assert.equal(s.marks.lastOutput(), "  second\n\nthird", "a running command has not replaced it");
  await s.write(`\r\n${D}${A}$ `);
  assert.equal(s.marks.lastOutput(), "not yet");
  // Enter on an empty line: no command, so no C and no D
  await s.write(`\r\r\n${A}$ `);
  assert.equal(s.marks.lastOutput(), "not yet");
  await s.run("true", "");
  assert.equal(s.marks.lastOutput(), "");
});

test("a wrapped line is one line, also with wide characters that do not fit in the last column", async () => {
  const s = await started(11, 5);
  const long = "0123456789 abcdefghij   klmnopqrstuvwxyz";
  const japanese = "日本語の長い出力が途中で改行されないこと";
  await s.run("cat", `${long}\r\n${japanese}\r\nend\r\n`);
  const expected = `${long}\n${japanese}\nend`;
  assert.equal(s.marks.lastOutput(), expected);
  for (const cols of [7, 30, 4, 80, 11]) {
    s.terminal.resize(cols, 5);
    assert.equal(s.marks.lastOutput(), expected, `${cols} columns`);
  }
});

test("zsh's mark for a missing newline is not copied", async () => {
  for (const text of ["no newline", "0123456789012345678", "01234567890123456789", "100%", "x".repeat(45)]) {
    const s = await started();
    await s.run("printf", `first\r\n${text}`);
    assert.equal(s.marks.lastOutput(), `first\n${text}`);
    for (const cols of [9, 50]) {
      s.terminal.resize(cols, 5);
      assert.equal(s.marks.lastOutput(), `first\n${text}`, `${text} in ${cols} columns`);
    }
  }
});

test("output that ends where the shell says so mid-row (bash)", async () => {
  const s = shell();
  await s.write(`${A}$ printf x\r\n${C}abc${D}${A}$ `);
  assert.equal(s.marks.lastOutput(), "abc");
  const long = "0123456789".repeat(5);
  await s.write(`printf ${long}\r\n${C}first\r\n${long}${D}${A}$ \r\n`);
  // xterm does not reflow the line the cursor is on, hence the newline above
  for (const cols of [20, 8, 70, 13]) {
    s.terminal.resize(cols, 5);
    assert.equal(s.marks.lastOutput(), `first\n${long}`, `${cols} columns`);
  }
});

test("erasing the screen leaves the scrollback out of the output and keeps the prompt", async () => {
  const s = await started();
  await s.run("old", numbers(20));
  // Ctrl+L: zsh draws the prompt again, without A
  await s.write("\x1b[H\x1b[2Jhost\r\n$ ");
  await s.run("seq", numbers(8));
  assert.equal(s.marks.lastOutput(), "0\n1\n2\n3\n4\n5\n6\n7");
  s.marks.move(-1);
  assert.equal(s.top(), "host", "the first line of a prompt of two lines");
  s.marks.move(-1);
  assert.equal(s.top(), "$ old");
  // Commands that clear the screen, with and without the scrollback
  for (const clear of ["\x1b[H\x1b[2J", "\x1b[H\x1b[J", "\x1b[H\x1b[2J\x1b[3J"]) {
    await s.run("draw", `gone\r\n${clear}left\r\n`);
    assert.equal(s.marks.lastOutput(), "left", JSON.stringify(clear));
  }
  await s.run("clear", "\x1b[H\x1b[2J\x1b[3J");
  assert.equal(s.marks.lastOutput(), "");
  // The same with nothing above the screen
  await s.run("draw", "gone\r\n\x1b[H\x1b[2Jleft\r\n");
  assert.equal(s.marks.lastOutput(), "left");
});

test("prompts stay on their rows when the width changes", async () => {
  const s = await started(30, 5);
  for (const name of ["one", "two", "three"]) {
    await s.run(name, `${"long ".repeat(20)}\r\n${numbers(6)}`);
  }
  for (const cols of [13, 50, 8, 30]) {
    s.terminal.resize(cols, 5);
    s.terminal.scrollToBottom();
    const seen: string[] = [];
    for (let i = 0; i < 3; i++) {
      s.marks.move(-1);
      seen.push(s.top());
    }
    assert.deepEqual(seen, ["$ three", "$ two", "$ one"], `${cols} columns`);
  }
});

test("clearing with Cmd+K drops what is gone and keeps the prompt being shown", async () => {
  const s = await started();
  await s.run("one", numbers(8));
  s.marks.clear();
  assert.equal(s.marks.lastOutput(), "");
  assert.equal(s.marks.canMove, true);
  await s.run("two", numbers(8));
  s.marks.move(-1);
  assert.equal(s.top(), "$ two");
  // While a command runs: what it printed after the clear is left
  await s.write(`three\r\r\n${C}before\r\n`);
  s.marks.clear();
  await s.write(`after\r\n${D}${A}$ `);
  assert.equal(s.marks.lastOutput(), "after");
});

test("`reset` and the scrollback limit leave no stale rows", async () => {
  const s = await started(20, 5, 20);
  await s.run("one", numbers(3));
  await s.run("long", numbers(60));
  const kept = s.marks.lastOutput().split("\n");
  assert.equal(kept.at(-1), "59");
  assert.ok(kept.length < 60);
  s.marks.move(-1);
  assert.equal(s.terminal.buffer.active.viewportY, s.terminal.buffer.active.baseY, "its prompt has scrolled out");
  await s.write(`reset\r\r\n${C}\x1bc`);
  assert.equal(s.marks.canMove, false);
  await s.write(`${D}${A}$ `);
  assert.equal(s.marks.canMove, true);
  assert.equal(s.marks.lastOutput(), "");
});

test("a continued line's prompt is not a prompt to stop at", async () => {
  const s = shell();
  await s.write(`x\r\n\x1b]133;A;k=s\x07> `);
  assert.equal(s.marks.canMove, false);
  await s.write("\x1b]133;A;cl=m;aid=1\x07");
  assert.equal(s.marks.canMove, true);
});
