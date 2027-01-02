import test from "node:test";
import assert from "node:assert/strict";
import { chatKeepsTab, closeQuestion } from "../src/close-question.ts";

test("an idle tab closes without a question", () => {
  assert.equal(closeQuestion(null, null), null);
  assert.equal(closeQuestion(null, { busy: false, queued: 0, draft: false }), null);
});

test("a running command is named when it is known", () => {
  assert.deepEqual(closeQuestion({ name: "vim" }, null), {
    title: '"vim" is still running. Close this tab?',
    details: [],
  });
  assert.equal(closeQuestion({ name: null }, null)?.title, "A command is still running. Close this tab?");
});

test("a chat that is answering or has a queue is asked about on its own", () => {
  assert.equal(
    closeQuestion(null, { busy: true, queued: 0, draft: false })?.title,
    "The agent chat is still working. Close this tab?",
  );
  assert.equal(
    closeQuestion(null, { busy: false, queued: 1, draft: false })?.title,
    "1 queued chat message has not been sent. Close this tab?",
  );
});

test("everything that would be lost is listed after the command", () => {
  assert.deepEqual(closeQuestion({ name: "ssh" }, { busy: true, queued: 2, draft: false }), {
    title: '"ssh" is still running. Close this tab?',
    details: ["The agent chat is still working.", "2 queued chat messages have not been sent."],
  });
});

test("a draft that was not sent is asked about", () => {
  assert.deepEqual(closeQuestion(null, { busy: false, queued: 0, draft: true }), {
    title: "The agent chat has an unsent draft. Close this tab?",
    details: [],
  });
  assert.deepEqual(closeQuestion({ name: "vim" }, { busy: true, queued: 1, draft: true })?.details, [
    "The agent chat is still working.",
    "1 queued chat message has not been sent.",
    "The agent chat has an unsent draft.",
  ]);
});

test("the shell's exit closes the tab unless its chat would lose something", () => {
  assert.equal(chatKeepsTab(null), null);
  assert.equal(chatKeepsTab({ busy: false, queued: 0, draft: false }), null);
  assert.equal(chatKeepsTab({ busy: true, queued: 0, draft: false }), "its agent chat is still working");
  assert.equal(chatKeepsTab({ busy: false, queued: 1, draft: false }), "its agent chat has queued messages");
  assert.equal(chatKeepsTab({ busy: false, queued: 0, draft: true }), "its agent chat has an unsent draft");
});
