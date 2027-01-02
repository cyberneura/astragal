import { agentChatActivity, closeAgentChat, syncAgentChat } from "./chat/pane";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  applyAppearance,
  applyTerminalBackground,
  closeSession,
  fitSession,
  loadConfig,
  setSessionExitHandler,
  showStartupError,
  startSession,
  writeConfigWarning,
} from "./terminal";
import type { AppConfig, DisplayConfig, Session } from "./terminal";
import {
  closeSearch,
  findInTerminal,
  initSearch,
  isSearchOpen,
  openSearch,
  syncSearchAfterClear,
  syncSearchWithActiveTab,
} from "./search";
import { IS_WINDOWS, shortcutLabel } from "./platform";
import { closeAi, initAi, openAi, syncAiWithActiveTab } from "./ai";
import { cancelCommandSuggest } from "./command-suggest";
import { askToClose, dismissCloseConfirm, initCloseConfirm, isCloseConfirmOpen } from "./close-confirm";
import { chatKeepsTab, closeQuestion } from "./close-question";
import type { RunningCommand } from "./close-question";
import { initRemoteDrop } from "./remote-drop";
import {
  initTabSummary,
  syncTabSummaryWithActiveTab,
  trackTab,
  untrackTab,
} from "./tab-summary";
import { attachTabTooltip, detachTabTooltip, hideTabTooltip, refreshTabTooltip } from "./tab-tooltip";
import { initTabDrag } from "./tab-drag";
import { initNotice, showNotice } from "./notice";
import { MARK_LABELS, strongerMark } from "./tab-marks";
import type { TabMark } from "./tab-marks";
import {
  colOf,
  gridFor,
  groupTabs,
  layoutForGroup,
  moveTab,
  neighbor,
  rowOf,
  slotAt,
  slotRect,
  slotsOf,
} from "./pane-layout";
import type { Direction, Grid, Layout, Slot } from "./pane-layout";
import { VisibleRenderers } from "./visible-renderers";
import { attachWebgl, roundCellWidth } from "./webgl";

// ── Types ────────────────────────────────────────────────────────────────────

interface TerminalTab {
  session: Session;
  element: HTMLDivElement;
  button: HTMLButtonElement;
  /** The tab name. Kept separate from the close button so only the name can be rewritten */
  label: HTMLSpanElement;
  /** The dot for something that happened while the tab was not showing */
  mark: HTMLSpanElement;
}

interface TabCreationTarget {
  group: TerminalTab[] | undefined;
  anchor: TerminalTab | undefined;
}

/** A request from the command line to open a tab (LaunchInfo in lib.rs) */
interface LaunchInfo {
  id: number;
  /** The `-e` command. Without one, the tab is named after the shell */
  label: string | null;
}

/** Maximum number of characters of the command shown in the tab name. The full text goes in the tooltip */
const LAUNCH_LABEL_MAX = 24;

export interface TabElements {
  tabContainer: HTMLElement;
  terminalsContainer: HTMLElement;
  newTabButton: HTMLElement;
}

// ── State ────────────────────────────────────────────────────────────────────
//
// Each window runs in its own JS context, so this is kept in module variables.

let groups: TerminalTab[][] = [];
let activeGroup: TerminalTab[] | undefined;
/** The session of the focused pane. null when an empty pane has focus */
let activeTabId: number | null = null;
/** Sequence number for tab names. Not rewound on close (so two tabs with the same name are never side by side) */
let nextTabNumber = 1;
/**
 * Tab ids in most-recently-used order. The first is the active tab, and Ctrl+Tab follows this order.
 * It is independent of the tab bar's display order and does not change when tabs are reordered.
 */
let mruOrder: number[] = [];
/** Ctrl+Tab cycling state, set only while Ctrl is held */
let cycle: { order: number[]; index: number } | null = null;
let tabCreation = Promise.resolve();
const queuedCreations = new Set<{ target: TabCreationTarget; launch?: LaunchInfo; source?: Session }>();
let lastCreationTarget: TabCreationTarget | undefined;
/**
 * Ids of requests already turned (or being turned) into tabs. The same request can arrive both via
 * pending_launches at startup and via the event, so it is opened only once
 */
const handledLaunches = new Set<number>();
/** Tabs being checked for a running command before closing (requestCloseTab) */
const closeChecks = new Set<number>();
let elements: TabElements;
let appConfig: AppConfig;

// ── Panes ────────────────────────────────────────────────────────────────────
//
// Lay out the selected group's tabs row by row from the top left. Session elements stay directly under
// #terminals and are moved with left / top / width / height. Reparenting would drop focus from xterm's
// textarea, and an IME conversion in progress would lose its uncommitted text.

let grid: Grid = { cols: 1, rows: 1 };
let layout: Layout = { slots: new Map(), focused: slotAt(0, 0) };
/** A frame per slot (the dividers when split, the empty pane's hint and click target) */
const panes = new Map<Slot, HTMLDivElement>();
let startingTarget: TabCreationTarget | undefined;
const renderers = new VisibleRenderers(attachWebgl, (terminal) => {
  const tab = groups.flat().find((t) => t.session.terminal === terminal);
  if (tab) {
    // Not fitLater: a frame drawn before the fit would cut off the last columns
    fitNow(tab);
  }
});

const ARROW_DIRECTIONS: Record<string, Direction> = {
  ArrowLeft: "left",
  ArrowRight: "right",
  ArrowUp: "up",
  ArrowDown: "down",
};

// ── Tabs ─────────────────────────────────────────────────────────────────────

function createTabButton(
  tabId: number,
  label: string,
): { button: HTMLButtonElement; label: HTMLSpanElement; mark: HTMLSpanElement } {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "tab-button";
  button.setAttribute("role", "tab");
  button.dataset.tabId = String(tabId);

  const mark = document.createElement("span");
  mark.className = "tab-mark";
  mark.setAttribute("role", "img");
  mark.hidden = true;
  button.appendChild(mark);

  const text = document.createElement("span");
  text.className = "tab-label";
  text.textContent = label;
  button.appendChild(text);
  // Keep focus on the input terminal also when a drag is cancelled or a background tab is closed.
  button.addEventListener("mousedown", (e) => {
    if (e.button === 0) e.preventDefault();
  });
  button.addEventListener("click", () => switchToTab(tabId));

  const close = document.createElement("span");
  close.className = "tab-close";
  close.textContent = "×";
  close.addEventListener("click", (e) => {
    e.stopPropagation();
    void requestCloseTab(tabId);
  });
  button.appendChild(close);

  return { button, label: text, mark };
}

/** Start tabs in the order requested, filling the free slots of the same group in turn */
export function createTab(launch?: LaunchInfo): Promise<void> {
  // Remember the group at the time of queuing. When opening several in a row in the same group,
  // the launch target is shared so they can still go there after it fills up and moves on to a new group.
  const target = lastCreationTarget && creationGroup(lastCreationTarget) === activeGroup
    ? lastCreationTarget
    : { group: activeGroup, anchor: activeTab() ?? activeGroup?.[0] };
  lastCreationTarget = target;
  // Chosen now, not when its turn in the queue comes: by then another tab may be active
  const request = { target, launch, source: launch ? undefined : sourceSession() };
  queuedCreations.add(request);
  const opening = tabCreation.then(() => {
    queuedCreations.delete(request);
    return openTab(request.target, request.launch, request.source);
  }).finally(() => {
    if (!hasPendingCreates()) {
      lastCreationTarget = undefined;
    }
  });
  tabCreation = opening.catch(console.error);
  return opening;
}

/**
 * The tab a new one is opened from. With an empty pane focused (a click on it moves the focus there first),
 * that is the tab of the group used last
 */
function sourceSession(): Session | undefined {
  const lastUsed = () => mruOrder.map(findTab).find((tab) => tab && groupOf(tab) === activeGroup);
  return (activeTab() ?? lastUsed())?.session;
}

async function openTab(target: TabCreationTarget, launch?: LaunchInfo, source?: Session): Promise<void> {
  clearEmptyNotice();
  elements.terminalsContainer
    .querySelectorAll(":scope > .startup-error, :scope > .pane > .startup-error")
    .forEach((box) => box.remove());

  startingTarget = target;
  const slot = startingSlot() ?? slotAt(0, 0);
  renderPanes(capacity() > 1);

  const element = document.createElement("div");
  element.className = "terminal-container";
  element.style.visibility = "hidden";
  placeElement(element, slot);
  elements.terminalsContainer.appendChild(element);

  let session: Session;
  try {
    session = await startSession(element, appConfig, launch?.id, source);
  } catch (e) {
    console.error("Failed to create terminal:", e);
    element.remove();
    const slot = creationGroup(target) === activeGroup ? firstEmptySlot() : undefined;
    startingTarget = undefined;
    renderPanes(capacity() > 1);
    const pane = slot === undefined ? undefined : panes.get(slot);
    showStartupError(pane ?? elements.terminalsContainer, e);
    return;
  }
  startingTarget = undefined;
  // The font / theme may have changed by a Settings save while waiting for the start
  // (it is not yet in a group, so applyDisplayConfig did not cover it)
  applyAppearance(session, appConfig);
  // Activate the pane when it is clicked. While xterm is sending mouse reports to the app,
  // focus may not move to the textarea, so pointerdown is watched as well
  element.addEventListener("pointerdown", () => activateSession(session.id), true);
  element.addEventListener("focusin", () => activateSession(session.id));

  const name = tabLabel(launch);
  const { button, label, mark } = createTabButton(session.id, name);
  // Notifications must not have the command or its output in them. A tab opened with -e is named after its
  // command, and the names given by an AI tool (trackTab below) are made from the output, so neither is used
  invoke("set_tab_name", {
    tabId: session.id,
    name: launch?.label ? appConfig.shell_name : name,
  }).catch(console.error);
  // The bubble shown on hover (tab-tooltip.ts). Without a summary it shows the full -e command
  let tooltipSummary = "";
  attachTabTooltip(button, () => tooltipSummary || launch?.label || "");
  let group = creationGroup(target);
  const activate = group === activeGroup;
  if (!group || group.length === capacity()) {
    group = [];
    groups.push(group);
  }
  const tab = { session, element, button, label, mark };
  group.push(tab);
  target.group = group;
  target.anchor = tab;
  element.style.visibility = "";
  trackTab({
    id: session.id,
    terminal: session.terminal,
    title: () => label.textContent ?? "",
    apply: (title, summary) => {
      label.textContent = title;
      tooltipSummary = summary;
      // A name change changes the tab's width, which also shifts the bubble shown for the tab to its right
      refreshTabTooltip();
    },
  });
  // While waiting for startSession, a remaining tab may have closed automatically and shown a notice.
  // Since a tab is now being added, remove that notice.
  clearEmptyNotice();
  setSessionExitHandler(session, () => {
    // The chat lives only in its tab and runs on without the shell. Nobody asked to close the chat, so
    // this does not depend on confirm_close. The tab then stays until the user closes it
    const kept = chatKeepsTab(agentChatActivity(session));
    if (kept) {
      return kept;
    }
    closeTab(session.id);
    // If the window becomes empty because of an automatic close, the shell's output disappears with it and
    // there is no telling what happened. However the close check (whether there was input) is built, a silent
    // empty window cannot be avoided when it misjudges, so a trace is always left here.
    // closeTab removes the tab from its group synchronously, so the count can be checked here.
    if (groups.length === 0) {
      showEmptyNotice();
    }
    return null;
  });
  renderTabBar();
  if (activate) {
    switchToTab(session.id);
  } else {
    mruOrder.push(session.id);
    showGroup(activeGroup, activeTabId, layout.focused, true);
  }
}

/** Put a dot on a tab that is not showing. render() takes it off when the tab is shown */
function markTab(tabId: number, mark: TabMark): void {
  const tab = findTab(tabId);
  if (!tab || slotOfSession(tabId) !== undefined) {
    return;
  }
  setMark(tab, strongerMark(tab.mark.dataset.mark as TabMark | undefined, mark));
}

function setMark(tab: TerminalTab, mark: TabMark | undefined): void {
  tab.mark.hidden = mark === undefined;
  if (mark === undefined) {
    delete tab.mark.dataset.mark;
    tab.mark.removeAttribute("aria-label");
  } else {
    tab.mark.dataset.mark = mark;
    tab.mark.setAttribute("aria-label", MARK_LABELS[mark]);
  }
}

function capacity(): number {
  return grid.cols * grid.rows;
}

function firstEmptySlot(): Slot | undefined {
  return slotsOf(grid)[activeGroup?.length ?? 0];
}

function startingSlot(): Slot | undefined {
  if (
    (startingTarget && creationGroup(startingTarget) === activeGroup) ||
    Array.from(queuedCreations).some(({ target }) => creationGroup(target) === activeGroup)
  ) {
    return firstEmptySlot();
  }
  return undefined;
}

function hasPendingCreates(): boolean {
  return startingTarget !== undefined || queuedCreations.size > 0;
}

function creationGroup(target: TabCreationTarget): TerminalTab[] | undefined {
  if (target.group && groups.includes(target.group)) {
    return target.group;
  }
  // If the groups were rebuilt by a resize, follow the tab whose start was requested.
  return groupOf(target.anchor) ?? groups.find((group) => group.some((tab) => target.group?.includes(tab)));
}

function groupOf(tab: TerminalTab | undefined): TerminalTab[] | undefined {
  return tab && groups.find((group) => group.includes(tab));
}

function findTab(id: number): TerminalTab | undefined {
  return groups.flat().find((tab) => tab.session.id === id);
}

/** Re-layout the tabs only when the group composition changes */
function renderTabBar(): void {
  hideTabTooltip();
  const focusedButton = document.activeElement;
  elements.tabContainer.classList.toggle("grouped", capacity() > 1);
  const wrappers = groups.map((group, index) => {
    const wrapper = document.createElement("div");
    wrapper.className = "tab-group";
    if (capacity() > 1) {
      wrapper.setAttribute("role", "group");
      wrapper.setAttribute("aria-label", `Tab group ${index + 1}`);
    } else {
      wrapper.setAttribute("role", "presentation");
    }
    wrapper.append(...group.map((tab) => tab.button));
    return wrapper;
  });
  elements.tabContainer.replaceChildren(...wrappers);
  if (focusedButton instanceof HTMLButtonElement && elements.tabContainer.contains(focusedButton)) {
    focusedButton.focus({ preventScroll: true });
  }
}

function reorderTab(sourceId: number, targetId: number, before: boolean): void {
  const source = findTab(sourceId);
  const target = findTab(targetId);
  if (!source || !target || source === target) {
    return;
  }
  const focused = activeTab();
  moveTab(groups, source, target, before, capacity());
  const group = groupOf(focused) ?? (activeGroup && groups.includes(activeGroup) ? activeGroup : groupOf(source));
  renderTabBar();
  showGroup(group, focused?.session.id ?? null, layout.focused);
}

function tabLabel(launch?: LaunchInfo): string {
  const command = launch?.label;
  if (!command) {
    return `${appConfig.shell_name} ${nextTabNumber++}`;
  }
  return command.length > LAUNCH_LABEL_MAX
    ? `${command.slice(0, LAUNCH_LABEL_MAX - 1)}…`
    : command;
}

/** Turn a command-line request into a tab. The same request is opened only once */
function openLaunch(launch: LaunchInfo): Promise<void> | undefined {
  if (handledLaunches.has(launch.id)) {
    return undefined;
  }
  handledLaunches.add(launch.id);
  return createTab(launch);
}

/** The explanation shown in the empty window when the last tab closed automatically */
let emptyNotice: HTMLElement | null = null;

function showEmptyNotice(): void {
  if (emptyNotice) {
    return;
  }
  const box = document.createElement("pre");
  box.className = "empty-notice";
  box.textContent =
    "The shell exited and its tab closed.\n" +
    `Press ${shortcutLabel("Cmd+T", "Ctrl+Shift+T")} for a new tab, or set terminal.close_on_exit to false in the ` +
    "config file to keep tabs open after the shell exits.";
  elements.terminalsContainer.appendChild(box);
  emptyNotice = box;
}

function clearEmptyNotice(): void {
  emptyNotice?.remove();
  emptyNotice = null;
}

/**
 * When the window is shown and there are no tabs, create one. Reopening a window that was hidden
 * with its last tab closed would otherwise leave it empty and unusable until Cmd+T is pressed.
 *
 * Tabs being created (including the first one right after startup) are not counted, so wait for those too.
 */
function refillIfEmpty(): void {
  if (groups.length === 0 && !hasPendingCreates()) {
    createTab();
  }
}

/**
 * Switch tabs and move the tab to the front of the most-recently-used order. Every entry point where the
 * user decides "I will use this tab" goes through here.
 */
function switchToTab(tabId: number) {
  if (!showTab(tabId)) {
    return;
  }
  touchMru(tabId);
}

/** Show the tab's whole group and move focus to that tab */
function showTab(tabId: number, preview = false): boolean {
  const tab = findTab(tabId);
  const group = groupOf(tab);
  if (!tab || !group) {
    return false;
  }
  showGroup(group, tabId, slotAt(0, 0), preview);
  focusActive();
  tab.button.scrollIntoView({ block: "nearest", inline: "nearest" });
  return true;
}

function showGroup(
  group: TerminalTab[] | undefined,
  focusedTab: number | null,
  fallback?: Slot,
  preview = false,
): void {
  if (activeGroup !== group) {
    elements.terminalsContainer.querySelectorAll(":scope > .pane > .startup-error").forEach((box) => box.remove());
  }
  activeGroup = group;
  setLayout(layoutForGroup(group?.map((tab) => tab.session.id) ?? [], grid, focusedTab, fallback), preview);
}

function slotOfSession(tabId: number): Slot | undefined {
  for (const [slot, id] of layout.slots) {
    if (id === tabId) {
      return slot;
    }
  }
  return undefined;
}

function setLayout(next: Layout, preview = false): void {
  if (!preview) {
    commitCycle();
  }
  layout = next;
  render();
}

/** Apply the layout to the DOM. When the active session changes, update what follows it as well */
function render(): void {
  const previous = activeTabId;
  activeTabId = layout.slots.get(layout.focused) ?? null;
  const split = capacity() > 1;
  elements.terminalsContainer.classList.toggle("split", split);
  const focusedPane = document.activeElement instanceof HTMLElement && document.activeElement.classList.contains("pane")
    ? document.activeElement
    : null;
  renderPanes(split);

  groups.forEach((group, index) => {
    elements.tabContainer.children[index].classList.toggle("visible-group", group === activeGroup);
  });
  for (const tab of groups.flat()) {
    const slot = slotOfSession(tab.session.id);
    const isActive = tab.session.id === activeTabId;
    tab.button.classList.toggle("active", isActive);
    tab.button.setAttribute("aria-selected", String(isActive));
    tab.button.classList.toggle("in-pane", split && slot !== undefined && !isActive);
    if (slot === undefined) {
      tab.element.style.display = "none";
      continue;
    }
    setMark(tab, undefined);
    placeElement(tab.element, slot);
    tab.element.style.display = "block";
    fitLater(tab);
  }
  syncRenderers();

  // The search bar etc. appear at the corner of the focused pane (styles.css uses --pane-*)
  const rect = slotRect(layout.focused, grid);
  const style = elements.terminalsContainer.style;
  style.setProperty("--pane-left", `${rect.left}%`);
  style.setProperty("--pane-top", `${rect.top}%`);
  style.setProperty("--pane-width", `${rect.width}%`);
  style.setProperty("--pane-right", `${100 - rect.left - rect.width}%`);
  style.setProperty("--pane-bottom", `${100 - rect.top - rect.height}%`);

  // Focus placed on an empty pane loses its home when that pane disappears (shrinking) or is filled (a
  // background tab moved in). Keystrokes would then go nowhere, so move it to the current pane
  if (focusedPane && (!focusedPane.isConnected || focusedPane !== panes.get(layout.focused) || activeTabId !== null)) {
    focusActive();
  }

  if (activeTabId !== previous) {
    syncSearchWithActiveTab();
    syncAiWithActiveTab();
    cancelCommandSuggest();
    syncAgentChat();
    syncTabSummaryWithActiveTab();
  }
}

function syncRenderers(): void {
  const visible = groups.flat().filter((tab) => slotOfSession(tab.session.id) !== undefined);
  renderers.sync(visible.map((tab) => tab.session.terminal));
}

/** Give WebGL back to visible terminals that lost it. Called when the window is shown */
function restoreRenderers(): void {
  renderers.forgetLost();
  syncRenderers();
  activeGroup?.forEach(fitLater);
}

/** Create the frame for each grid slot and mark its state with classes */
function renderPanes(split: boolean): void {
  const wanted = new Set(slotsOf(grid));
  for (const [slot, pane] of panes) {
    if (!wanted.has(slot)) {
      pane.remove();
      panes.delete(slot);
    }
  }
  const starting = startingSlot();
  for (const slot of wanted) {
    const pane = panes.get(slot) ?? createPane(slot);
    const empty = !layout.slots.has(slot);
    placeElement(pane, slot);
    pane.classList.toggle("empty", empty);
    pane.classList.toggle("starting", slot === starting);
    pane.classList.toggle("focused", split && slot === layout.focused);
    pane.classList.toggle("last-col", colOf(slot) === grid.cols - 1);
    pane.classList.toggle("last-row", rowOf(slot) === grid.rows - 1);
    pane.setAttribute("aria-hidden", String(!empty));
  }
}

function createPane(slot: Slot): HTMLDivElement {
  const pane = document.createElement("div");
  pane.className = "pane";
  pane.tabIndex = -1;
  pane.setAttribute("role", "button");
  pane.setAttribute("aria-label", "Start a terminal");
  const hint = document.createElement("span");
  hint.className = "pane-hint";
  hint.textContent = "Click to start a terminal";
  pane.appendChild(hint);
  pane.addEventListener("mousedown", (e) => {
    // Even while waiting for the start, a click alone does not change the input target.
    if (e.button === 0 && e.target instanceof Element && !e.target.closest(".startup-error")) {
      e.preventDefault();
    }
  });
  pane.addEventListener("click", (e) => {
    // The reason for a failed start should be copyable, so clicking does not restart it
    if (e.target instanceof Element && e.target.closest(".startup-error")) {
      return;
    }
    startInPane(slot);
  });
  pane.addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      startInPane(slot);
    }
  });
  elements.terminalsContainer.appendChild(pane);
  panes.set(slot, pane);
  return pane;
}

/** Start a terminal in an empty pane */
function startInPane(slot: Slot): void {
  const target = firstEmptySlot();
  if (target === undefined || layout.slots.has(slot) || startingSlot() !== undefined) {
    return;
  }
  setLayout({ slots: layout.slots, focused: target });
  focusActive();
  void createTab();
}

function placeElement(element: HTMLElement, slot: Slot): void {
  const rect = slotRect(slot, grid);
  element.style.left = `${rect.left}%`;
  element.style.top = `${rect.top}%`;
  element.style.width = `${rect.width}%`;
  element.style.height = `${rect.height}%`;
}

/**
 * Direct key input to the focused pane. For an empty pane, focus goes to the frame itself
 * (if focus stayed in the previous terminal's textarea, keystrokes would reach a shell other than the visible frame).
 */
function focusActive(): void {
  const tab = activeTab();
  if (tab) {
    // Move focus synchronously. When split, the previous pane stays visible, so delaying it would send the
    // keystrokes in between to the previous shell (render has just restored display, so focus works here)
    tab.session.terminal.focus();
    fitLater(tab);
    return;
  }
  panes.get(layout.focused)?.focus();
}

/** When a pane is clicked. The user chose it, so the most-recently-used order moves too */
function activateSession(tabId: number): void {
  if (tabId === activeTabId) {
    return;
  }
  const slot = slotOfSession(tabId);
  if (slot === undefined) {
    return;
  }
  setLayout({ slots: layout.slots, focused: slot });
  touchMru(tabId);
  // Align the input target even for actions where xterm does not move focus to the textarea, such as touch scrolling
  focusActive();
}

/** Move focus to the adjacent pane (Cmd+Option+arrow / Alt+arrow on Windows) */
function movePaneFocus(direction: Direction): void {
  const target = neighbor(layout.focused, grid, direction);
  if (target === null) {
    return;
  }
  setLayout({ slots: layout.slots, focused: target });
  if (activeTabId !== null) {
    touchMru(activeTabId);
  }
  focusActive();
}

/**
 * Activate the pane under a point on the screen (CSS px), so that a file drop goes to the pane at
 * the drop position (and is not sent to another pane's ssh host).
 */
function activatePaneAt(x: number, y: number): void {
  const rect = elements.terminalsContainer.getBoundingClientRect();
  if (x < rect.left || y < rect.top || x >= rect.right || y >= rect.bottom) {
    return;
  }
  const col = Math.min(grid.cols - 1, Math.floor(((x - rect.left) / rect.width) * grid.cols));
  const row = Math.min(grid.rows - 1, Math.floor(((y - rect.top) / rect.height) * grid.rows));
  const slot = slotAt(row, col);
  if (slot === layout.focused) {
    return;
  }
  setLayout({ slots: layout.slots, focused: slot });
  if (activeTabId !== null) {
    touchMru(activeTabId);
  }
  focusActive();
}

/**
 * Apply the font, theme and pane splits saved in Settings without a restart.
 * appConfig is the same object shared with main.ts / chat, so its contents are rewritten.
 */
function applyDisplayConfig(display: DisplayConfig): void {
  appConfig.font = display.font;
  appConfig.theme = display.theme;
  appConfig.panes = display.panes;
  applyTerminalBackground(appConfig);
  groups.flat().forEach((tab) => applyAppearance(tab.session, appConfig));
  // This also fits the visible terminals. Background tabs are fitted by render when shown
  relayout();
}

/**
 * Recompute the number of splits from the terminal area's size. If it changed, rebuild the layout; if not,
 * just fit the visible terminals to the new size.
 */
function relayout(): void {
  const { clientWidth: width, clientHeight: height } = elements.terminalsContainer;
  // A hidden window is split at its real size when it is shown
  if (width === 0 || height === 0) {
    return;
  }
  const next = gridFor(width, height, appConfig.panes.column_breakpoints, appConfig.panes.row_breakpoints);
  if (next.cols === grid.cols && next.rows === grid.rows) {
    activeGroup?.forEach(fitLater);
    return;
  }
  const previousCapacity = capacity();
  const focused = activeTab();
  const anchor = focused ?? activeGroup?.[0];
  grid = next;
  if (capacity() !== previousCapacity) {
    groups = groupTabs(groups.flat(), capacity());
    renderTabBar();
  }
  showGroup(groupOf(anchor), focused?.session.id ?? null, layout.focused);
}

/** Move the tab to the front of the most-recently-used order */
function touchMru(tabId: number): void {
  const index = mruOrder.indexOf(tabId);
  if (index !== -1) {
    mruOrder.splice(index, 1);
  }
  mruOrder.unshift(tabId);
}

/**
 * Fit the terminal to its displayed size once the layout has settled (right after, the elements' sizes
 * are not settled yet). The shell may exit and the tab may be closed while waiting, so
 * a disposed Terminal is not touched.
 */
function fitLater(tab: TerminalTab): void {
  setTimeout(() => {
    if (slotOfSession(tab.session.id) !== undefined) {
      fitNow(tab);
    }
  }, 10);
}

function fitNow(tab: TerminalTab): void {
  roundCellWidth(tab.session.terminal, renderers.has(tab.session.terminal));
  fitSession(tab.session);
}

/**
 * Refit when the window moves to a display with another scale. The area keeps its size, so the ResizeObserver
 * is silent, but WebGL's character width changes and the last columns would be cut off.
 */
function watchPixelRatio(): void {
  window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`).addEventListener(
    "change",
    () => {
      activeGroup?.forEach(fitLater);
      watchPixelRatio();
    },
    { once: true },
  );
}

/**
 * Close a tab at the user's request (× and Cmd+W), asking first when something is still going on in it.
 * A tab closed because its shell exited does not come through here.
 *
 * The tab is looked up again after the round trip: it may have been closed meanwhile.
 */
async function requestCloseTab(tabId: number): Promise<void> {
  const session = findTab(tabId)?.session;
  if (!session || isCloseConfirmOpen() || closeChecks.has(tabId)) {
    return;
  }
  if (appConfig.terminal.confirm_close) {
    closeChecks.add(tabId);
    const running = session.exited
      ? null
      : await invoke<RunningCommand | null>("running_command", { tabId }).catch((e: unknown) => {
          console.error("Failed to check for a running command:", e);
          return null;
        });
    closeChecks.delete(tabId);
    const tab = findTab(tabId);
    if (!tab || isCloseConfirmOpen()) {
      return;
    }
    // The shell may have exited during the round trip (with close_on_exit off, the tab stays)
    const question = closeQuestion(session.exited ? null : running, agentChatActivity(session));
    if (question && askToClose(tabId, tab.label.textContent ?? "", question, () => void closeTab(tabId))) {
      return;
    }
  }
  await closeTab(tabId);
}

/** Dispose of the tab without asking */
async function closeTab(tabId: number) {
  const tab = findTab(tabId);
  const group = groupOf(tab);
  if (!tab || !group) {
    return;
  }

  dismissCloseConfirm(tabId);
  closeAgentChat(tab.session);
  const wasActive = activeTabId === tabId;
  const index = group.indexOf(tab);
  const groupIndex = groups.indexOf(group);
  tab.element.remove();
  detachTabTooltip(tab.button);
  tab.button.remove();
  group.splice(index, 1);
  if (group.length === 0) {
    groups.splice(groupIndex, 1);
  }
  untrackTab(tabId);
  mruOrder = mruOrder.filter((id) => id !== tabId);

  // Do not refill from other groups; pack the remaining tabs toward the top left.
  // The switch is done before waiting for the close_terminal round trip.
  let nextGroup = activeGroup;
  let nextTab = activeTabId;
  const removedActiveGroup = group === activeGroup && group.length === 0;
  if (removedActiveGroup) {
    nextGroup = groups[Math.min(groupIndex, groups.length - 1)];
    nextTab = nextGroup?.[0].session.id ?? null;
  } else if (wasActive) {
    nextTab = group[Math.min(index, group.length - 1)].session.id;
  }
  renderTabBar();
  showGroup(nextGroup, nextTab, layout.focused, group !== activeGroup);

  if (wasActive || removedActiveGroup) {
    if (activeTabId !== null) {
      touchMru(activeTabId);
    } else {
      closeSearch();
      closeAi();
    }
    focusActive();
  }

  renderers.release(tab.session.terminal);
  await closeSession(tab.session);
}

function activeTab(): TerminalTab | undefined {
  return activeGroup?.find((tab) => tab.session.id === activeTabId);
}

/**
 * Move to the adjacent tab in display order, wrapping around to the opposite end at the edges (like iTerm2).
 * It follows the tab bar order, not the most-recently-used order, so it is separate from Ctrl+Tab cycling.
 *
 * @param step -1 for the tab to the left, 1 for the tab to the right
 */
function switchToAdjacentTab(step: number): void {
  const tabs = groups.flat();
  if (activeTabId === null || tabs.length < 2) {
    return;
  }
  const index = tabs.findIndex((tab) => tab.session.id === activeTabId);
  if (index === -1) {
    return;
  }
  const next = (index + step + tabs.length) % tabs.length;
  switchToTab(tabs[next].session.id);
}

/**
 * For Cmd+Shift+[ / ], return the direction to move. Otherwise null.
 *
 * **`key` is checked first.** `code` is the physical key position (based on the US layout), so on the JIS
 * layout the "[" key arrives as `BracketRight`. Preferring `key`, the character according to the layout,
 * works as labelled on either layout. macOS sometimes does not apply Shift to the character while Cmd
 * is held, so both "[" and "{" are accepted.
 *
 * `code` is a fallback **only when `key` could not identify a character** ("Dead" /
 * "Unidentified" etc. Named keys are not a single character, so they can be told apart by length).
 * Looking at `code` even when a character was obtained would misfire tab moves on layouts that put
 * a different character in that position (`BracketRight` is "+" etc. on German).
 *
 * Option (`altKey`) is rejected only on the side that decides by `code`. Nordic layouts need
 * Option to type "[" / "]" themselves (Option+8 / Option+9), so rejecting it on the side where `key`
 * yields a character would make it unreachable from those layouts even when pressing the labelled
 * keys (pointed out by Codex).
 */
function bracketTabStep(e: KeyboardEvent): number | null {
  if (!e.shiftKey || e.ctrlKey) {
    return null;
  }
  if (e.key === "[" || e.key === "{") {
    return -1;
  }
  if (e.key === "]" || e.key === "}") {
    return 1;
  }
  if (e.altKey || e.key.length === 1) {
    return null;
  }
  if (e.code === "BracketLeft") {
    return -1;
  }
  if (e.code === "BracketRight") {
    return 1;
  }
  return null;
}

function setFontSize(size: number) {
  const tab = activeTab();
  if (!tab) {
    return;
  }
  tab.session.terminal.options.fontSize = size;
  fitLater(tab);
}

/**
 * Clear the active tab's scrollback and screen (Cmd+K; iTerm2's Clear Buffer).
 *
 * Nothing is sent to the shell. `terminal.clear()` moves the cursor's line (the prompt) up to the
 * top row and discards everything else, so the command being typed stays as it is.
 *
 * Does nothing while the alternate buffer (a full-screen app such as vim / less) is shown. Clearing it
 * would not make the app redraw, leaving an empty screen whose controls still work. The scroll-
 * back is in the normal buffer and is visible as is once the app exits.
 */
function clearActiveTerminal(): void {
  const session = activeTab()?.session;
  if (!session || session.terminal.buffer.active.type === "alternate") {
    return;
  }
  session.marks.clear();
  syncSearchAfterClear();
}

// ── Ctrl+Tab Cycling ─────────────────────────────────────────────────────────
//
// Most-recently-used cycling as in browsers and VSCode. While Ctrl is held the order stays
// fixed and only the display moves; the tab shown when Ctrl is released is committed to the front. So
// repeating single Ctrl+Tab presses goes back and forth between two tabs, and pressing Tab
// 2 or 3 times while holding Ctrl reaches the tab 2 or 3 back.

/**
 * Advance the cycle by one.
 *
 * @param step 1 goes back in time (Ctrl+Tab), -1 goes forward (Ctrl+Shift+Tab)
 */
function cycleTabs(step: number): void {
  if (!cycle) {
    // The order is fixed while cycling. Reordering on every press would just bounce between two tabs
    // however long Tab is pressed, and never reach the tab 3 back.
    const order = mruOrder.filter((id) => findTab(id));
    if (!order.some((id) => id !== activeTabId)) {
      return;
    }
    // When an empty pane has focus there is no current tab, so the first press reaches the front (the last used tab)
    const current = activeTabId === null ? -1 : order.indexOf(activeTabId);
    const index = current !== -1 ? current : step > 0 ? -1 : order.length;
    cycle = { order, index };
  }

  // The shell may exit and close a tab during cycling. Skip ids that are gone.
  const { order } = cycle;
  for (let i = 0; i < order.length; i++) {
    cycle.index = (cycle.index + step + order.length) % order.length;
    if (showTab(order[cycle.index], true)) {
      return;
    }
  }
  cycle = null;
}

/** When Ctrl is released, commit the tab being shown to the front of the most-recently-used order */
function commitCycle(): void {
  if (!cycle) {
    return;
  }
  cycle = null;
  // When committing from a layout change caused by a closed tab, activeTabId still points at the closed tab
  const shown = activeTabId;
  if (shown !== null && findTab(shown)) {
    touchMru(shown);
  }
}

/**
 * Catch Ctrl+Tab before xterm. xterm sends Tab to the pty as a tab character whether or not Ctrl
 * is held (keyCode 9 in Keyboard.ts), so waiting for bubbling would
 * trigger shell completion. Catch it in the capture phase and stop propagation entirely.
 */
function handleCycleKeydown(e: KeyboardEvent): void {
  if (isCloseConfirmOpen()) return;
  if (e.target instanceof Element && e.target.closest("#agent-chat")) return;
  if (e.key !== "Tab" || !e.ctrlKey || e.metaKey || e.altKey) {
    return;
  }
  e.preventDefault();
  e.stopPropagation();
  cycleTabs(e.shiftKey ? -1 : 1);
}

function handleCycleKeyup(e: KeyboardEvent): void {
  if (e.key === "Control" || !e.ctrlKey) {
    commitCycle();
  }
}

// ── Keyboard Shortcuts ───────────────────────────────────────────────────────

/** Consume the key. Pass it neither to xterm (the textarea's listener) nor to the default action */
function consume(e: KeyboardEvent): void {
  e.preventDefault();
  e.stopPropagation();
}

function selectTabByNumber(digit: number): void {
  const tabs = groups.flat();
  const index = digit - 1;
  if (index < tabs.length) switchToTab(tabs[index].session.id);
}

/**
 * Copy the active tab's selection to the clipboard. Does nothing if there is no selection.
 *
 * The Clipboard API only exists in a secure context. Tauri's webview is a secure context,
 * but if it is missing, fall back to the copy command (xterm writes the selection in its
 * element's copy event. Works only while the terminal has focus).
 */
function copySelection(): boolean {
  const selection = activeTab()?.session.terminal.getSelection() ?? "";
  if (!selection) {
    return false;
  }
  if (navigator.clipboard) {
    navigator.clipboard.writeText(selection).catch((error: unknown) => {
      console.error("astragal: could not copy the selection", error);
    });
  } else {
    document.execCommand("copy");
  }
  return true;
}

const COPY_REQUEST_LIFETIME_MS = 3000;

/** Copy the output of the last finished command in the active tab (command-marks.ts) */
async function copyLastOutput(): Promise<void> {
  const session = activeTab()?.session;
  if (!session) {
    return;
  }
  const output = session.marks.lastOutput();
  if (!output) {
    showNotice("There is no output of a finished command to copy.");
    return;
  }
  try {
    await invoke("copy_text", { text: output });
    showNotice("Copied the last output.");
  } catch (error) {
    showNotice(`Could not copy the last output: ${String(error)}`, true);
  }
}

/**
 * Cmd+Up / Cmd+Down (Ctrl on Windows): to the previous / next prompt.
 *
 * Returns false when the key is not ours: in a full-screen program, in a shell that does not mark its
 * prompts, and in a text field other than the terminal's (the search bar, Ask AI, the agent chat).
 */
function moveToPrompt(e: KeyboardEvent): boolean {
  const marks = activeTab()?.session.marks;
  const inOtherField =
    (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) && !e.target.closest(".xterm");
  if ((e.key !== "ArrowUp" && e.key !== "ArrowDown") || e.shiftKey || e.altKey || e.isComposing || inOtherField || !marks?.canMove) {
    return false;
  }
  marks.move(e.key === "ArrowUp" ? -1 : 1);
  return true;
}

/**
 * Windows shortcuts (matching Windows Terminal).
 *
 * There is no key corresponding to macOS's Cmd, and Ctrl alone is for shell keys (Ctrl+W deletes a word,
 * Ctrl+T transposes characters, etc.), so tabs and search are moved to Ctrl+Shift.
 * Font size (Ctrl+= / Ctrl+- / Ctrl+0) and copy / paste are the same as Windows Terminal.
 *
 * xterm sends keys with Ctrl to the pty as control characters, so like Ctrl+Tab they are
 * caught first in the capture phase on document and propagation is stopped. Keys are checked by
 * `code` (physical position), because with Shift held `key` is a different symbol on each layout.
 */
function handleWindowsKeydown(e: KeyboardEvent): void {
  if (isCloseConfirmOpen()) return;
  if (e.target instanceof Element && e.target.closest("#agent-chat")) return;
  // Alt+arrow moves between panes (same as Windows Terminal). When not split, it is passed to the shell
  const paneDirection = ARROW_DIRECTIONS[e.key];
  if (paneDirection && e.altKey && !e.ctrlKey && !e.shiftKey && !e.metaKey && grid.cols * grid.rows > 1) {
    consume(e);
    movePaneFocus(paneDirection);
    return;
  }
  if (e.altKey || e.metaKey) {
    return;
  }
  // F3 / Shift+F3 are taken only while the search bar is open. When it is closed they go to the pty
  // as function keys for mc and the like.
  if (e.key === "F3" && !e.ctrlKey && isSearchOpen()) {
    consume(e);
    findInTerminal(e.shiftKey ? -1 : 1);
    return;
  }
  if (!e.ctrlKey) {
    return;
  }

  // Copy / paste in the search field keep the input's default behavior
  if ((e.code === "KeyC" || e.code === "KeyV") && e.target instanceof HTMLInputElement) {
    return;
  }
  // Paste is left to the default action (a paste event on the textarea), and xterm sends it to the
  // pty. If it reached xterm's keydown, xterm would send ^V and stop the event, so
  // only propagation is stopped, without preventDefault.
  if (e.code === "KeyV") {
    e.stopPropagation();
    return;
  }
  // Ctrl+C copies only when there is a selection. Otherwise it goes to the pty as an interrupt (^C) as before
  if (e.code === "KeyC" && !e.shiftKey) {
    if (copySelection()) {
      consume(e);
      activeTab()?.session.terminal.clearSelection();
    }
    return;
  }

  if (moveToPrompt(e)) {
    consume(e);
    return;
  }
  if (!e.shiftKey) {
    const fontSize = activeTab()?.session.terminal.options.fontSize ?? appConfig.font.size;
    if (e.key === "=" || e.key === "+" || e.code === "NumpadAdd") {
      consume(e);
      setFontSize(Math.min(fontSize + 1, 32));
    } else if (e.key === "-" || e.code === "NumpadSubtract") {
      consume(e);
      setFontSize(Math.max(fontSize - 1, 8));
    } else if (e.key === "0" || e.code === "Numpad0") {
      consume(e);
      setFontSize(appConfig.font.size);
    }
    return;
  }

  const digit = /^Digit([1-9])$/.exec(e.code);
  if (digit) {
    consume(e);
    selectTabByNumber(Number(digit[1]));
    return;
  }
  switch (e.code) {
    case "KeyT":
    case "KeyN":
      consume(e);
      createTab();
      break;
    case "KeyW":
      consume(e);
      if (activeTabId !== null) void requestCloseTab(activeTabId);
      break;
    case "KeyF":
      consume(e);
      openSearch();
      break;
    case "KeyK":
      consume(e);
      clearActiveTerminal();
      break;
    case "KeyI":
      consume(e);
      openAi();
      break;
    case "KeyC":
      consume(e);
      copySelection();
      break;
    case "KeyO":
      consume(e);
      void copyLastOutput();
      break;
  }
}

function handleKeydown(e: KeyboardEvent) {
  // Ctrl is passed to the pty. Ctrl+W (delete the previous word) and Ctrl+N (next in history) are
  // everyday shell key bindings, and taking them would make the tab (and its shell) disappear.
  // The only exception is Ctrl+Tab, which handleCycleKeydown catches first
  // (a tty cannot tell Ctrl+Tab from Tab, so even if taken, the shell's key binding still
  // arrives as a plain Tab).
  if (!e.metaKey) {
    return;
  }
  if (isCloseConfirmOpen()) {
    // Left alone, a repeated Cmd+W would reach Close Window in the app menu
    if (e.key === "w") e.preventDefault();
    return;
  }
  const paneDirection = ARROW_DIRECTIONS[e.key];
  if (paneDirection && e.altKey && !e.shiftKey && !e.ctrlKey) {
    e.preventDefault();
    movePaneFocus(paneDirection);
    return;
  }
  if (!e.ctrlKey && moveToPrompt(e)) {
    e.preventDefault();
    return;
  }
  const fontSize = activeTab()?.session.terminal.options.fontSize ?? appConfig.font.size;

  const bracketStep = bracketTabStep(e);
  if (bracketStep !== null) {
    e.preventDefault();
    switchToAdjacentTab(bracketStep);
    return;
  }

  if (e.key === "f" && !e.shiftKey) {
    e.preventDefault();
    openSearch();
  } else if (e.key === "k" && !e.shiftKey) {
    e.preventDefault();
    clearActiveTerminal();
  } else if ((e.key === "o" || e.key === "O") && e.shiftKey) {
    e.preventDefault();
    void copyLastOutput();
  } else if (e.key === "i" && !e.shiftKey) {
    e.preventDefault();
    openAi();
  } else if (e.key === "g" || e.key === "G") {
    // macOS sometimes does not apply Shift to the character while Cmd is held, so accept both
    e.preventDefault();
    findInTerminal(e.shiftKey ? -1 : 1);
  } else if (e.key === "t" || e.key === "n") {
    e.preventDefault();
    createTab();
  } else if (e.key === "w") {
    e.preventDefault();
    if (activeTabId !== null) void requestCloseTab(activeTabId);
  } else if (e.key >= "1" && e.key <= "9") {
    e.preventDefault();
    selectTabByNumber(parseInt(e.key));
  } else if (e.key === "=" || e.key === "+") {
    e.preventDefault();
    setFontSize(Math.min(fontSize + 1, 32));
  } else if (e.key === "-") {
    e.preventDefault();
    setFontSize(Math.max(fontSize - 1, 8));
  } else if (e.key === "0") {
    e.preventDefault();
    setFontSize(appConfig.font.size);
  }
}

// ── Init ─────────────────────────────────────────────────────────────────────

export async function initTabs(ui: TabElements, config: AppConfig): Promise<void> {
  elements = ui;
  appConfig = config;

  initTabDrag(ui.tabContainer, reorderTab);
  ui.newTabButton.addEventListener("click", () => createTab());
  ui.newTabButton.title = `New tab (${shortcutLabel("⌘T", "Ctrl+Shift+T")})`;
  initCloseConfirm(focusActive);
  initSearch(ui.terminalsContainer, () => activeTab()?.session);
  initNotice(ui.terminalsContainer);
  initAi(ui.terminalsContainer, config.ai_enabled, () => activeTab()?.session);
  initTabSummary(config.tab_summary, ui.tabContainer.closest("#tab-bar"), () => activeTabId);
  void initRemoteDrop(ui.terminalsContainer, () => activeTab()?.session, activatePaneAt);
  document.addEventListener("keydown", handleCycleKeydown, true);
  document.addEventListener("keyup", handleCycleKeyup, true);
  // When the window goes to the background, Ctrl's keyup does not arrive (the popover hides on blur).
  // If cycling were left in progress, the next Ctrl+Tab would continue from the stale order.
  window.addEventListener("blur", commitCycle);
  if (IS_WINDOWS) {
    document.addEventListener("keydown", handleWindowsKeydown, true);
  } else {
    document.addEventListener("keydown", handleKeydown);
  }
  // Decide the grid before the first tab (a large window is split from the start)
  relayout();
  render();
  // The area's height changes not only with the window size but also when the summary bar is shown or hidden
  new ResizeObserver(relayout).observe(ui.terminalsContainer);
  watchPixelRatio();
  // Sleep can take the WebGL contexts away. With a single tab nothing else would bring them back
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) {
      restoreRenderers();
    }
  });

  // Requests that arrived after startup. They are sent before the show signal (window-shown),
  // so reserving a start here synchronously with createTab prevents an empty tab from being added
  try {
    await getCurrentWebviewWindow().listen<LaunchInfo>("launch-requested", ({ payload }) => {
      openLaunch(payload);
    });
  } catch (e) {
    console.error("Failed to subscribe to the launch-requested event:", e);
  }
  try {
    await getCurrentWebviewWindow().listen<{ tab_id: number; kind: TabMark }>("tab-activity", ({ payload }) => {
      markTab(payload.tab_id, payload.kind);
    });
    // A click on a notification. The tab may have been closed since
    await getCurrentWebviewWindow().listen<number>("reveal-tab", ({ payload }) => {
      switchToTab(payload);
    });
  } catch (e) {
    console.error("Failed to subscribe to the tab activity events:", e);
  }
  try {
    await getCurrentWebviewWindow().listen<number>("copy-last-output", ({ payload }) => {
      // Late if the page was suspended (copy_output.rs)
      if (Date.now() - payload < COPY_REQUEST_LIFETIME_MS) {
        void copyLastOutput();
      }
    });
  } catch (e) {
    console.error("Failed to subscribe to the copy-last-output event:", e);
  }
  try {
    await getCurrentWebviewWindow().listen<DisplayConfig>("display-config-changed", ({ payload }) => {
      applyDisplayConfig(payload);
    });
    // If something was saved between get_config at startup and this subscription, that notice did not arrive
    const latest = await loadConfig();
    const pick = (c: DisplayConfig): DisplayConfig => ({ font: c.font, theme: c.theme, panes: c.panes });
    if (JSON.stringify(pick(latest)) !== JSON.stringify(pick(appConfig))) {
      applyDisplayConfig(pick(latest));
    }
  } catch (e) {
    console.error("Failed to subscribe to the display-config-changed event:", e);
  }
  // Arguments at startup, or requests that arrived before subscribing. If any, make it the first tab
  const launches = await invoke<LaunchInfo[]>("pending_launches").catch((e) => {
    console.error("Failed to read pending launches:", e);
    return [] as LaunchInfo[];
  });

  // Start creating the first tab first. Since a start is reserved, a show signal right after
  // subscribing does not create a second one.
  const opening = launches.map(openLaunch).filter((p) => p !== undefined);
  const firstTab =
    opening.length > 0 || groups.length > 0 || hasPendingCreates()
      ? Promise.all(opening)
      : createTab();

  // Rust sends the show signal every time it shows main / small (the first show at startup
  // happens before this subscription and does not arrive, but the createTab above plays the same role).
  // Even if subscribing fails, tabs can be created with Cmd+T, so initialization is not stopped.
  try {
    await getCurrentWebviewWindow().listen("window-shown", () => {
      // visibilitychange is not reliable when macOS shows a hidden window again
      restoreRenderers();
      refillIfEmpty();
    });
  } catch (e) {
    console.error("Failed to subscribe to the window-shown event:", e);
  }

  await firstTab;
  const tab = activeTab();
  if (tab) {
    writeConfigWarning(tab.session, config);
  }
}

export function getActiveSession(): Session | undefined { return activeTab()?.session; }
