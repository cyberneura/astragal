import { invoke } from "@tauri-apps/api/core";
import type { IDisposable, Terminal } from "xterm";

// ── Automatic tab names and summaries (tab_summary.enabled) ───────────────────────
//
// Pass the last lines of a tab that had output to Rust (tab_summary.rs) and have the LLM produce a
// name and a summary. The name goes on the tab label; the summary in the tooltip or the two lines below the tab bar
// (tab_summary.display).
//
// - Only tabs where "IDLE_MS has passed since output stopped" are sent. Sending while output keeps
//   flowing would be stale at once, and CLI launches would pile up
// - At most once per interval_seconds for the same tab. The same text as last time is not sent
// - Only one generation at a time in this window. A CLI provider takes from a few to tens of seconds per call,
//   and launching one per tab side by side gets heavy (between main and small, Rust's CLI_LOCK serializes them)
// - Name width and duplicates with other tabs are normalized on the Rust side (the other tabs' current
//   names are passed along)
//
// If the setting is disabled, nothing is done (not even subscribing to events).

export interface TabSummaryConfig {
  enabled: boolean;
  display: "tooltip" | "bar";
  interval_seconds: number;
}

/** The parts of the tabs held by tabs.ts that are used here */
export interface SummaryTarget {
  id: number;
  terminal: Terminal;
  /** The name currently shown on the tab */
  title: () => string;
  /** Apply the generated name and summary */
  apply: (title: string, summary: string) => void;
}

interface TabSummary {
  title: string;
  summary: string;
}

interface TrackedTab {
  target: SummaryTarget;
  writes: IDisposable;
  /** Whether there has been output since the last send */
  dirty: boolean;
  /** Time of the last send (ms). 0 means never sent */
  lastRun: number;
  /** The text sent last time. Not sent again if unchanged */
  lastContent: string;
  summary: string;
  timer: number | undefined;
}

/** Wait time after output stops before sending */
const IDLE_MS = 5_000;
/** Number of lines sent (from the end of the normal buffer) */
const CONTENT_LINES = 120;

let config: TabSummaryConfig | undefined;
const tracked = new Map<number, TrackedTab>();
/** Tab ids waiting for generation (oldest first) */
const queue: number[] = [];
let running = false;
let bar: HTMLElement | undefined;
let getActiveId: () => number | null = () => null;

export function isTabSummaryEnabled(): boolean {
  return config !== undefined;
}

/**
 * @param barAfter When display is bar, place the summary row right after this element (the tab bar)
 */
export function initTabSummary(
  settings: TabSummaryConfig,
  barAfter: HTMLElement | null,
  activeId: () => number | null,
): void {
  if (!settings.enabled) {
    return;
  }
  config = settings;
  getActiveId = activeId;
  if (settings.display === "bar" && barAfter) {
    // The terminal's row count would move if the height changed with the summary's presence, so the row is always kept
    bar = document.createElement("div");
    bar.id = "tab-summary-bar";
    bar.setAttribute("aria-live", "polite");
    barAfter.insertAdjacentElement("afterend", bar);
    showInBar("");
  }
}

/** Start tracking a tab. Schedules generation once output stops */
export function trackTab(target: SummaryTarget): void {
  if (!config) {
    return;
  }
  const tab: TrackedTab = {
    target,
    writes: target.terminal.onWriteParsed(() => markDirty(tab)),
    dirty: false,
    lastRun: 0,
    lastContent: "",
    summary: "",
    timer: undefined,
  };
  tracked.set(target.id, tab);
}

export function untrackTab(id: number): void {
  const tab = tracked.get(id);
  if (!tab) {
    return;
  }
  tab.writes.dispose();
  window.clearTimeout(tab.timer);
  tracked.delete(id);
  const index = queue.indexOf(id);
  if (index !== -1) {
    queue.splice(index, 1);
  }
}

/** Call when the active tab changes. Makes the bar show that tab's summary */
export function syncTabSummaryWithActiveTab(): void {
  if (!bar) {
    return;
  }
  const id = getActiveId();
  showInBar(id === null ? "" : (tracked.get(id)?.summary ?? ""));
}

function markDirty(tab: TrackedTab): void {
  tab.dirty = true;
  // If output resumes after entering the wait queue, wait again until it stops
  const index = queue.indexOf(tab.target.id);
  if (index !== -1) {
    queue.splice(index, 1);
  }
  schedule(tab, IDLE_MS);
}

function schedule(tab: TrackedTab, delay: number): void {
  window.clearTimeout(tab.timer);
  tab.timer = window.setTimeout(() => onIdle(tab), delay);
}

function onIdle(tab: TrackedTab): void {
  if (!config || tracked.get(tab.target.id) !== tab || !tab.dirty) {
    return;
  }
  const wait = tab.lastRun + config.interval_seconds * 1000 - Date.now();
  if (wait > 0) {
    // Wait until the interval has passed. Output in the meantime stays dirty and is sent together afterwards
    schedule(tab, wait);
    return;
  }
  if (!queue.includes(tab.target.id)) {
    queue.push(tab.target.id);
  }
  void drain();
}

async function drain(): Promise<void> {
  if (running) {
    return;
  }
  running = true;
  try {
    for (let id = queue.shift(); id !== undefined; id = queue.shift()) {
      const tab = tracked.get(id);
      if (tab) {
        await generate(tab);
      }
    }
  } finally {
    running = false;
  }
}

async function generate(tab: TrackedTab): Promise<void> {
  tab.dirty = false;
  const content = recentText(tab.target.terminal);
  if (!content || content === tab.lastContent) {
    return;
  }
  tab.lastRun = Date.now();
  tab.lastContent = content;
  const otherTitles = [...tracked.values()]
    .filter((other) => other !== tab)
    .map((other) => other.target.title());
  try {
    const result = await invoke<TabSummary>("tab_summary_generate", { content, otherTitles });
    // Discard if the tab was closed while waiting
    if (tracked.get(tab.target.id) !== tab) {
      return;
    }
    tab.summary = result.summary;
    tab.target.apply(result.title, result.summary);
  } catch (error) {
    if (tracked.get(tab.target.id) !== tab) {
      return;
    }
    // Resend after the next output even with the same content (so a failure message does not linger
    // after logging in again or fixing the config)
    tab.lastContent = "";
    // Keep the name, and show the reason for the failure in the summary area (so a missing CLI and the like is noticed)
    console.error("astragal: could not summarize the tab", error);
    tab.summary = `Could not summarize this tab: ${String(error)}`;
    tab.target.apply(tab.target.title(), tab.summary);
  }
  if (tab.target.id === getActiveId()) {
    syncTabSummaryWithActiveTab();
  }
}

/**
 * The last CONTENT_LINES lines of the normal buffer. Even while a full-screen app such as vim is shown,
 * what was typed in the shell before it says more about what the tab is for, so the normal buffer is read.
 */
function recentText(terminal: Terminal): string {
  const buffer = terminal.buffer.normal;
  const lines: string[] = [];
  const end = buffer.length;
  for (let y = Math.max(0, end - CONTENT_LINES); y < end; y++) {
    lines.push(buffer.getLine(y)?.translateToString(true) ?? "");
  }
  return lines.join("\n").trim();
}

function showInBar(summary: string): void {
  if (!bar) {
    return;
  }
  const text = document.createElement("span");
  text.className = "tab-summary-text";
  text.textContent = summary || "No summary yet";
  bar.replaceChildren(text);
  bar.classList.toggle("empty", summary === "");
  // Whatever does not fit in the two lines is read in the tooltip
  bar.title = summary;
}
