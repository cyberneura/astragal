// src/chat/resizer.ts: the width of the agent chat pane when its border is dragged or it opens.
import assert from "node:assert/strict";
import { test } from "node:test";
import { chatWidthAt, initialChatWidth, MIN_CHAT_WIDTH, MIN_TERMINAL_WIDTH } from "../src/chat/resizer.ts";

test("the chat takes the space right of the pointer", () => {
  // Arrange: workspace from x=100, 1200 wide (right edge at 1300)
  // Act
  const width = chatWidthAt(800, 100, 1200);

  // Assert
  assert.equal(width, 500);
});

test("dragging stops at the minimum width of each side", () => {
  // Act
  const tooNarrowChat = chatWidthAt(1290, 100, 1200);
  const tooNarrowTerminal = chatWidthAt(150, 100, 1200);

  // Assert
  assert.equal(tooNarrowChat, MIN_CHAT_WIDTH);
  assert.equal(tooNarrowTerminal, 1200 - MIN_TERMINAL_WIDTH);
});

test("in a window narrower than both minimums the chat keeps its minimum", () => {
  // Act
  const width = chatWidthAt(0, 0, MIN_CHAT_WIDTH + MIN_TERMINAL_WIDTH - 100);

  // Assert
  assert.equal(width, MIN_CHAT_WIDTH);
});

test("opening uses the saved width, or half the terminal the first time", () => {
  // Act & Assert
  assert.equal(initialChatWidth("520", 900), 520);
  assert.equal(initialChatWidth(null, 900), 450);
  assert.equal(initialChatWidth(null, 400), MIN_CHAT_WIDTH);
});

test("an unusable saved width falls back to half the terminal", () => {
  // Act & Assert
  assert.equal(initialChatWidth("wide", 900), 450);
  assert.equal(initialChatWidth("10", 900), 450);
  assert.equal(initialChatWidth("", 900), 450);
});
