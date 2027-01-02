# Beckwell chat engine

Astragal's agent chat uses the shared chat engine
[cyberneura/beckwell-ai-chat](https://github.com/cyberneura/beckwell-ai-chat) (MIT), which started as
Beckwell's chat code. It is a git submodule at `vendor/beckwell-ai-chat`; run
`git submodule update --init` after cloning. Beckwell, Kayoiji and Queryfolio use the same engine.

- `vendor/beckwell-ai-chat/src/`: Claude stream-json, Codex app-server JSON-RPC, common chat
  items, questions, history decoding, sanitized Markdown and code copying.
- `src/chat/agents.ts`: picks the Claude or Codex protocol and makes Codex identify the client as
  Astragal (`ProtocolOptions.clientInfo`).
- `src-tauri/src/agent_process.rs`: adapted process supervision, JSON pipe relay,
  generation IDs, graceful termination and exit cleanup. Not part of the engine.
- `src/chat/pane.ts`: Astragal's DOM renderer and terminal integration. Beckwell's
  Svelte UI is not required. Tool approvals, questions, reasoning, streaming text,
  Markdown and usage information use the engine's common chat items. The engine mutates
  `ChatHost.items` in place; the pane re-renders after `push`, the other `ChatHost` calls and
  `handleMessage`.

Engine features Astragal relies on: Codex advertises working directory support through
`ChatProtocol.supportsWorkingDirectory`. Its `send` accepts an optional `cwd`, sent with
`turn/start` on the existing thread; the host directory is updated only when that request
succeeds. Claude does not advertise runtime directory changes and does not mark the
connection ready if initialization cannot be written. The Rust launcher
supports local agents only, uses Astragal's configured login shell, scopes events
and commands to `main`, and does not enable Chrome integration or bypass
permissions. History selection, remote targets and persistent attachments are not
exposed in this UI.

Claude's usage line lists only the windows present in `rate_limit_event`
(`five_hour`, `seven_day`). Codex shows the primary and secondary windows the
app-server reports.

`ChatHost.turnStarted`: Claude calls it after the user message is written and Codex after
`turn/start` succeeds, so the pane can tell a message the agent never accepted (safe to
re-queue) from a turn that failed later.

Result items expose `finalText` for terminal writeback. Claude uses
the successful result's text. Codex excludes commentary/partial-answer phases and
uses the last completed answer; when phase is absent, later tool/reasoning activity
invalidates that candidate. The pane records approval/question decisions before
writing responses, and the protocols restore pending decisions on write failure.
Codex process recovery after Stop resumes the existing thread and keeps the visible
transcript. `ProtocolOptions.replayHistory: false` suppresses server history replay
when the host already retains those items; explicit New chat starts a fresh thread.

`src/chat/queue.ts` ports Beckwell's message queue helpers
(`src/lib/chat/queue.ts`, revision `2953cbb9184d24990d974d3baf384c651646f77d`).
The pane renders the queue with DOM instead of Beckwell's `MessageQueue.svelte`
and keeps the same rules: queue while busy, hold after Stop / New chat, resume
with Resume or a direct send, and drop messages that were emptied.

When bumping the submodule, run `pnpm test:chat` and `pnpm build`, and exercise both
providers. The engine's own tests run in its repository. The optional live tests
`node --experimental-strip-types tests/agent-smoke.mjs claude` and
`node --experimental-strip-types tests/agent-smoke.mjs codex` send a
synthetic connectivity request using the installed CLI's login. They require
normal access to the login credentials and network. They do not send repository
or terminal contents.
Add `--follow-directory` to the Codex live test to check a second turn in a new
temporary directory while retaining the previous turn's marker. No tools or file
reads are requested.

`tests/chat-harness.html` runs the actual pane with mocked Tauri IPC under Vite.
It supplies synthetic safe and excluded turns, exercises both protocols, and
exposes sent messages and paste operations for browser assertions. Set `writes` to
`"fail"`, `"hang"` or (Codex only) `"reject"` and call `exitAgent(id)` to check messages the agent never accepted. It is not
included in production build inputs. Native window resizing must be verified in
Tauri separately.
