// Browser harness for the split panes (CYBERNEURA-DEV-1477): the real tabs.ts and xterm, with
// the Tauri IPC mocked. Serve the repository with vite and open /tests/panes-harness.html.
// window.setArea(width, height) resizes the terminal area across the breakpoints, and
// window.applyDisplay({ font, theme, panes }) sends what a Settings save sends.
// window.lastInput is what a tab sent to its shell last.
// With ?chat the agent chat is on. Its agent never answers until window.answer(processId) is called.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { initAgentChat } from "../src/chat/pane";
import { getActiveSession, initTabs } from "../src/tabs";
import type { AppConfig } from "../src/terminal";

const config: AppConfig = {
  font: { family: "Menlo, monospace", size: 13 },
  terminal: { close_on_exit: true, confirm_close: true },
  theme: {},
  shell_name: "zsh",
  config_path: "/tmp/config.yaml",
  warning: null,
  ai_enabled: false,
  tab_summary: { enabled: false, display: "tooltip", interval_seconds: 120 },
  command_suggest: { enabled: false, context_turns: 3 },
  agent_chat: { enabled: false, provider: "claude", context_turns: 3, blacklist: [], auto_paste: false },
  panes: { column_breakpoints: [1100], row_breakpoints: [800] },
  home_directory: "/tmp",
} as unknown as AppConfig;

const withChat = new URLSearchParams(location.search).has("chat");
config.agent_chat.enabled = withChat;
// window.config.terminal.confirm_close = false etc. apply to what happens next
(window as any).config = config;

let nextId = 1;
const log: string[] = [];
(window as any).ipcLog = log;

const encode = (text: string) => btoa(String.fromCharCode(...new TextEncoder().encode(text)));
const output = (id: number, text: string) => emit("terminal-output", { tab_id: id, data: encode(text) });

mockWindows("main");
mockIPC(
  async (cmd, args: any) => {
    log.push(cmd);
    switch (cmd) {
      case "get_config":
        return config;
      case "pending_launches":
        return [];
      case "create_terminal": {
        (window as any).lastCreate = args;
        const id = nextId++;
        setTimeout(() => output(id, `\x1b[32mshell ${id}\x1b[0m $ `), 50);
        return id;
      }
      case "copy_text":
        (window as any).copied = args.text;
        return;
      case "write_stdin": {
        const text = new TextDecoder().decode(Uint8Array.from(atob(args.data), (c) => c.charCodeAt(0)));
        (window as any).lastInput = { tabId: args.tabId, text };
        await output(args.tabId, text === "\r" ? `\r\nshell ${args.tabId} $ ` : text);
        return;
      }
      case "running_command":
        // window.running = { name: "vim" } makes every tab busy; Cmd+W and × then ask
        return (window as any).running ?? null;
      case "agent_reset":
        return { highestId: 0, generation: 1 };
      case "agent_start":
        return { cwd: args.cwd };
      default:
        return null;
    }
  },
  { shouldMockEvents: true },
);

(window as any).exitShell = (id: number) => emit("terminal-exit", { tab_id: id });
(window as any).emitOut = output;
// What choosing Copy Last Output in a menu sends. The text ends up in window.copied
(window as any).copyFromMenu = (sentAt = Date.now()) => emit("copy-last-output", sentAt);
(window as any).answer = (id: number, text = "Done.") =>
  [
    { type: "assistant", message: { content: [{ type: "text", text }] } },
    { type: "result", subtype: "success", result: text, duration_ms: 500, num_turns: 1 },
  ].reduce((sent, data) => sent.then(() => emit("agent_event", { id, line: JSON.stringify(data) })), Promise.resolve());
// What Rust sends for a finished command ("finished" / "failed"), a bell ("bell") and a clicked notification
(window as any).activity = (id: number, kind: string) => emit("tab-activity", { tab_id: id, kind });
(window as any).reveal = (id: number) => emit("reveal-tab", id);
// Stands in for Rust after Settings saves font / theme / panes
(window as any).applyDisplay = (display: unknown) => emit("display-config-changed", display);
(window as any).setArea = (width: number, height: number) => {
  const app = document.getElementById("app")!;
  app.style.width = `${width}px`;
  app.style.height = `${height}px`;
};
(window as any).state = () => {
  const panes = [...document.querySelectorAll<HTMLElement>("#terminals > .pane")].map((pane) => ({
    rect: `${pane.style.left} ${pane.style.top} ${pane.style.width} ${pane.style.height}`,
    classes: pane.className,
  }));
  const terminals = [...document.querySelectorAll<HTMLElement>("#terminals > .terminal-container")].map((el) => ({
    display: el.style.display,
    rect: `${el.style.left} ${el.style.top} ${el.style.width} ${el.style.height}`,
    text: el.querySelector(".xterm-rows")?.textContent?.trim().slice(0, 40) ?? "",
  }));
  const tabs = [...document.querySelectorAll<HTMLElement>(".tab-button")].map(
    (b) => `${b.querySelector(".tab-label")?.textContent}:${b.className.replace("tab-button", "").trim()}`,
  );
  return { panes, terminals, tabs, focus: document.activeElement?.className ?? "" };
};

window.addEventListener("load", async () => {
  await initTabs(
    {
      tabContainer: document.getElementById("tabs")!,
      terminalsContainer: document.getElementById("terminals")!,
      newTabButton: document.getElementById("new-tab")!,
    },
    config,
  );
  if (withChat) {
    await initAgentChat(config, getActiveSession);
  }
  (window as any).ready = true;
});
