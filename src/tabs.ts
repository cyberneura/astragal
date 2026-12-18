import { closeAgentChat, syncAgentChat } from "./chat/pane";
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
import { initRemoteDrop } from "./remote-drop";
import {
  initTabSummary,
  syncTabSummaryWithActiveTab,
  trackTab,
  untrackTab,
} from "./tab-summary";
import { attachTabTooltip, detachTabTooltip, hideTabTooltip, refreshTabTooltip } from "./tab-tooltip";
import { initTabDrag } from "./tab-drag";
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

// ── Types ────────────────────────────────────────────────────────────────────

interface TerminalTab {
  session: Session;
  element: HTMLDivElement;
  button: HTMLButtonElement;
  /** タブ名。閉じるボタンと分けてあるので、名前だけを書き換えられる */
  label: HTMLSpanElement;
}

interface TabCreationTarget {
  group: TerminalTab[] | undefined;
  anchor: TerminalTab | undefined;
}

/** コマンドラインから届いたタブを開く要求 (lib.rs の LaunchInfo) */
interface LaunchInfo {
  id: number;
  /** `-e` のコマンド。無ければシェルの名前でタブを名付ける */
  label: string | null;
}

/** タブ名に出すコマンドの最大文字数。全文はツールチップに出す */
const LAUNCH_LABEL_MAX = 24;

export interface TabElements {
  tabContainer: HTMLElement;
  terminalsContainer: HTMLElement;
  newTabButton: HTMLElement;
}

// ── State ────────────────────────────────────────────────────────────────────
//
// ウインドウごとに別の JS コンテキストで動くので、モジュール変数で持つ。

let groups: TerminalTab[][] = [];
let activeGroup: TerminalTab[] | undefined;
/** フォーカス中のペインのセッション。空のペインにフォーカスがある時は null */
let activeTabId: number | null = null;
/** タブ名の連番。閉じても戻さない (同じ名前のタブが 2 つ並ばないように) */
let nextTabNumber = 1;
/**
 * 最近使った順のタブ id。先頭がアクティブなタブで、Ctrl+Tab はこの順に辿る。
 * タブバーの表示順とは独立していて、タブの並べ替えでは動かない。
 */
let mruOrder: number[] = [];
/** Ctrl を押している間だけ立つ、Ctrl+Tab の巡回状態 */
let cycle: { order: number[]; index: number } | null = null;
let tabCreation = Promise.resolve();
const queuedCreations = new Set<{ target: TabCreationTarget; launch?: LaunchInfo }>();
let lastCreationTarget: TabCreationTarget | undefined;
/**
 * タブにした (しかけた) 要求の id。起動時の pending_launches とイベントの両方で
 * 同じ要求が届くことがあるので、1 回だけ開く
 */
const handledLaunches = new Set<number>();
let elements: TabElements;
let appConfig: AppConfig;

// ── Panes ────────────────────────────────────────────────────────────────────
//
// 選んだグループのタブを、左上から行ごとに並べる。セッションの要素は #terminals の
// 直下に置いたまま left / top / width / height で動かす。付け替えると xterm の
// textarea からフォーカスが外れ、IME の変換中なら確定前の文字が失われるため。

let grid: Grid = { cols: 1, rows: 1 };
let layout: Layout = { slots: new Map(), focused: slotAt(0, 0) };
/** スロットごとの枠 (分割時の区切り線、空ペインの案内とクリック先) */
const panes = new Map<Slot, HTMLDivElement>();
let startingTarget: TabCreationTarget | undefined;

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
): { button: HTMLButtonElement; label: HTMLSpanElement } {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "tab-button";
  button.setAttribute("role", "tab");
  button.dataset.tabId = String(tabId);

  const text = document.createElement("span");
  text.className = "tab-label";
  text.textContent = label;
  button.appendChild(text);
  // ドラッグを取り消した時や背面のタブを閉じた時も、入力先の端末にフォーカスを残す。
  button.addEventListener("mousedown", (e) => {
    if (e.button === 0) e.preventDefault();
  });
  button.addEventListener("click", () => switchToTab(tabId));

  const close = document.createElement("span");
  close.className = "tab-close";
  close.textContent = "×";
  close.addEventListener("click", (e) => {
    e.stopPropagation();
    closeTab(tabId);
  });
  button.appendChild(close);

  return { button, label: text };
}

/** タブを要求された順に起動して、同じグループの空きへ順に入れる */
export function createTab(launch?: LaunchInfo): Promise<void> {
  // 待ち行列に入る時点のグループを覚える。同じグループで続けて開く時は、
  // 満杯になって新しいグループへ移った後も、そこへ入れられるように起動先を共有する。
  const target = lastCreationTarget && creationGroup(lastCreationTarget) === activeGroup
    ? lastCreationTarget
    : { group: activeGroup, anchor: activeTab() ?? activeGroup?.[0] };
  lastCreationTarget = target;
  const request = { target, launch };
  queuedCreations.add(request);
  const opening = tabCreation.then(() => {
    queuedCreations.delete(request);
    return openTab(request.target, request.launch);
  }).finally(() => {
    if (!hasPendingCreates()) {
      lastCreationTarget = undefined;
    }
  });
  tabCreation = opening.catch(console.error);
  return opening;
}

async function openTab(target: TabCreationTarget, launch?: LaunchInfo): Promise<void> {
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
    session = await startSession(element, appConfig, launch?.id);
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
  // 起動を待っている間に Settings の保存でフォント・テーマが変わっていることがある
  // (グループに載る前なので applyDisplayConfig の対象に入っていない)
  applyAppearance(session, appConfig);
  // ペインをクリックした時にそのペインをアクティブにする。xterm がマウスレポートを
  // アプリへ送っている間は textarea にフォーカスが移らないことがあるので、pointerdown も見る
  element.addEventListener("pointerdown", () => activateSession(session.id), true);
  element.addEventListener("focusin", () => activateSession(session.id));

  const { button, label } = createTabButton(session.id, tabLabel(launch));
  // ホバーで出す吹き出し (tab-tooltip.ts)。要約が無ければ -e のコマンドの全文を出す
  let tooltipSummary = "";
  attachTabTooltip(button, () => tooltipSummary || launch?.label || "");
  let group = creationGroup(target);
  const activate = group === activeGroup;
  if (!group || group.length === capacity()) {
    group = [];
    groups.push(group);
  }
  const tab = { session, element, button, label };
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
      // 名前が変わるとタブの幅が変わり、右隣のタブに出ている吹き出しの位置もずれる
      refreshTabTooltip();
    },
  });
  // startSession を待っている間に、残っていたタブが自動で閉じて通知が出ることがある。
  // タブが載る以上、その通知は消す。
  clearEmptyNotice();
  setSessionExitHandler(session, () => {
    closeTab(session.id);
    // 自動で閉じた結果ウインドウが空になると、シェルの出力ごと消えて何が起きたのか
    // 分からない。閉じる判定 (入力の有無) をどう組んでも、判定を外した時に無言の
    // 空ウインドウが残ることは避けられないので、痕跡はここで必ず残す。
    // closeTab はグループから外すところまで同期で終わるので、ここで数を見てよい。
    if (groups.length === 0) {
      showEmptyNotice();
    }
  });
  renderTabBar();
  if (activate) {
    switchToTab(session.id);
  } else {
    mruOrder.push(session.id);
    showGroup(activeGroup, activeTabId, layout.focused, true);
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
  // リサイズでグループを組み直した場合は、起動を頼んだタブをたどる。
  return groupOf(target.anchor) ?? groups.find((group) => group.some((tab) => target.group?.includes(tab)));
}

function groupOf(tab: TerminalTab | undefined): TerminalTab[] | undefined {
  return tab && groups.find((group) => group.includes(tab));
}

function findTab(id: number): TerminalTab | undefined {
  return groups.flat().find((tab) => tab.session.id === id);
}

/** グループの構成が変わった時だけタブを並べ直す */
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

/** コマンドラインからの要求をタブにする。同じ要求は 1 回だけ開く */
function openLaunch(launch: LaunchInfo): Promise<void> | undefined {
  if (handledLaunches.has(launch.id)) {
    return undefined;
  }
  handledLaunches.add(launch.id);
  return createTab(launch);
}

/** 最後のタブが自動で閉じた時に、空のウインドウへ出しておく説明 */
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
 * ウインドウが表示された時、タブが 1 つも無ければ 1 つ作る。最後のタブを閉じた
 * まま隠したウインドウを開き直すと、空のままでは Cmd+T を押すまで何もできない。
 *
 * タブの作成中 (起動直後の初回を含む) は数に入らないので、それも待つ。
 */
function refillIfEmpty(): void {
  if (groups.length === 0 && !hasPendingCreates()) {
    createTab();
  }
}

/**
 * タブを切り替え、最近使った順の先頭へ持ち上げる。ユーザーが「このタブを使う」と
 * 決めた時の入口はすべてこちらを通す。
 */
function switchToTab(tabId: number) {
  if (!showTab(tabId)) {
    return;
  }
  touchMru(tabId);
}

/** タブのグループ全体を表示し、そのタブにフォーカスを移す */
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

/** 配置を DOM に反映する。アクティブなセッションが変わったら、それに付いてくる表示も合わせる */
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
    placeElement(tab.element, slot);
    tab.element.style.display = "block";
    fitLater(tab);
  }

  // 検索バー等はフォーカス中のペインの角に出す (styles.css が --pane-* を使う)
  const rect = slotRect(layout.focused, grid);
  const style = elements.terminalsContainer.style;
  style.setProperty("--pane-left", `${rect.left}%`);
  style.setProperty("--pane-top", `${rect.top}%`);
  style.setProperty("--pane-width", `${rect.width}%`);
  style.setProperty("--pane-right", `${100 - rect.left - rect.width}%`);
  style.setProperty("--pane-bottom", `${100 - rect.top - rect.height}%`);

  // 空ペインに置いていたフォーカスは、そのペインが消えた (縮小) か埋まった (背面のタブが
  // 入った) 時に行き場を失う。そのままだと打鍵がどこにも届かないので、今のペインへ移す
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

/** グリッドのスロットごとの枠を作り、状態をクラスで付ける */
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
    // 起動を待っている間も、クリックしただけでは入力先を変えない。
    if (e.button === 0 && e.target instanceof Element && !e.target.closest(".startup-error")) {
      e.preventDefault();
    }
  });
  pane.addEventListener("click", (e) => {
    // 起動に失敗した理由はコピーできるように、クリックしても起動し直さない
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

/** 空のペインでターミナルを起動する */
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
 * フォーカス中のペインへキー入力を向ける。空のペインなら枠そのものにフォーカスを置く
 * (前のターミナルの textarea にフォーカスが残ると、見えている枠と違うシェルへ打鍵が届く)。
 */
function focusActive(): void {
  const tab = activeTab();
  if (tab) {
    // フォーカスは同期で移す。分割時は前のペインも見えたままなので、遅らせるとその間の
    // 打鍵が前のシェルへ届く (render が display を戻した直後なので、ここで focus できる)
    tab.session.terminal.focus();
    fitLater(tab);
    return;
  }
  panes.get(layout.focused)?.focus();
}

/** ペインがクリックされた時。ユーザーが選んだので最近使った順も動かす */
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
  // タッチでのスクロール等、xterm が textarea にフォーカスを移さない操作でも入力先を揃える
  focusActive();
}

/** 隣のペインへフォーカスを移す (Cmd+Option+矢印 / Windows は Alt+矢印) */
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
 * 画面上の点 (CSS px) の下にあるペインをアクティブにする。ファイルのドロップ先を
 * ドロップした位置のペインにするため (別のペインの ssh 先へ送らないように)。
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
 * Settings で保存されたフォント・テーマ・ペインの分割を、再起動せずに反映する。
 * appConfig は main.ts / chat と共有している同じオブジェクトなので、中身を書き換える。
 */
function applyDisplayConfig(display: DisplayConfig): void {
  appConfig.font = display.font;
  appConfig.theme = display.theme;
  appConfig.panes = display.panes;
  applyTerminalBackground(appConfig);
  groups.flat().forEach((tab) => applyAppearance(tab.session, appConfig));
  // 見えているターミナルの fit もここで済む。背面のタブは表示した時に render が fit する
  relayout();
}

/**
 * ターミナル領域の大きさから分割数を決め直す。変わったら配置を作り直し、変わらなければ
 * 見えているターミナルを新しい大きさに合わせるだけ。
 */
function relayout(): void {
  const { clientWidth: width, clientHeight: height } = elements.terminalsContainer;
  // 非表示のウインドウは、表示された時に実際の大きさで分割する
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

/** そのタブを最近使った順の先頭へ移す */
function touchMru(tabId: number): void {
  const index = mruOrder.indexOf(tabId);
  if (index !== -1) {
    mruOrder.splice(index, 1);
  }
  mruOrder.unshift(tabId);
}

/**
 * レイアウトが確定してからターミナルを表示サイズに合わせる (直後は要素のサイズが
 * まだ確定していない)。待っている間にシェルが終了してタブが閉じられることがあるので、
 * dispose 済みの Terminal には触らない。
 */
function fitLater(tab: TerminalTab): void {
  setTimeout(() => {
    if (slotOfSession(tab.session.id) === undefined) {
      return;
    }
    fitSession(tab.session);
  }, 10);
}

async function closeTab(tabId: number) {
  const tab = findTab(tabId);
  const group = groupOf(tab);
  if (!tab || !group) {
    return;
  }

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

  // ほかのグループから補充せず、残りのタブを左上へ詰める。
  // 切り替えは close_terminal の往復を待つ前に済ませる。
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

  await closeSession(tab.session);
}

function activeTab(): TerminalTab | undefined {
  return activeGroup?.find((tab) => tab.session.id === activeTabId);
}

/**
 * 表示順で隣のタブへ移る。端まで行ったら反対の端へ回り込む (iTerm2 と同じ)。
 * 最近使った順ではなくタブバーの並び順で動くので、Ctrl+Tab の巡回とは別物。
 *
 * @param step -1 で左のタブ、1 で右のタブ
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
 * Cmd+Shift+[ / ] なら移動方向を返す。そうでなければ null。
 *
 * **`key` を先に見る。** `code` はキーの物理位置 (US 配列基準) なので、JIS 配列では
 * "[" のキーが `BracketRight` として来る。配列に従った文字である `key` を優先すれば
 * どちらの配列でも刻印どおりに動く。macOS は Cmd を押している間 Shift を文字へ
 * 適用しないことがあるため、"[" と "{" の両方を受ける。
 *
 * `code` は **`key` が文字を特定できなかった時だけ**の保険 ("Dead" /
 * "Unidentified" 等。名前付きのキーは 1 文字にならないので長さで判別できる)。
 * 文字が取れているのに `code` まで見ると、その位置に別の文字が載っている配列
 * (ドイツ語の `BracketRight` は "+" 等) でタブ移動が誤爆する。
 *
 * Option (`altKey`) を弾くのは `code` で判定する側だけ。北欧系の配列では
 * "[" / "]" の入力自体に Option が要る (Option+8 / Option+9) ので、`key` が
 * 文字として取れている側で弾くと、それらの配列から刻印どおりに押しても
 * 届かなくなる (Codex 指摘)。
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
 * アクティブなタブのスクロールバックと画面を消す (Cmd+K。iTerm2 の Clear Buffer)。
 *
 * シェルへは何も送らない。`terminal.clear()` はカーソルのある行 (プロンプト) を
 * 最上行へ持ち上げてそれ以外を捨てるので、入力中のコマンドはそのまま残る。
 *
 * 代替バッファ (vim / less 等の全画面アプリ) が表示中の時は何もしない。そちらを
 * 消してもアプリは描き直さず、画面が空のまま操作だけ効く状態になる。スクロール
 * バックは通常バッファ側にあり、アプリを抜ければそのまま見える。
 */
function clearActiveTerminal(): void {
  const terminal = activeTab()?.session.terminal;
  if (!terminal || terminal.buffer.active.type === "alternate") {
    return;
  }
  terminal.clear();
  syncSearchAfterClear();
}

// ── Ctrl+Tab Cycling ─────────────────────────────────────────────────────────
//
// ブラウザや VSCode と同じ「最近使った順」の巡回。Ctrl を押している間は順序を
// 固定したまま表示だけ動かし、Ctrl を離した時点のタブを先頭へ確定する。これで
// Ctrl+Tab を単発で繰り返すと 2 つのタブを行き来し、Ctrl を押したまま Tab を
// 2 回・3 回と押すと 2 つ前・3 つ前のタブへ届く。

/**
 * 巡回を 1 つ進める。
 *
 * @param step 1 で過去へ (Ctrl+Tab)、-1 で戻る (Ctrl+Shift+Tab)
 */
function cycleTabs(step: number): void {
  if (!cycle) {
    // 巡回中は順序を固定する。1 回ごとに並べ替えると Tab を押し続けても
    // 2 つのタブを往復するだけになり、3 つ前のタブへ届かない。
    const order = mruOrder.filter((id) => findTab(id));
    if (!order.some((id) => id !== activeTabId)) {
      return;
    }
    // 空のペインにフォーカスがある時は今のタブが無いので、最初の 1 回で先頭 (最後に使ったタブ) へ届くようにする
    const current = activeTabId === null ? -1 : order.indexOf(activeTabId);
    const index = current !== -1 ? current : step > 0 ? -1 : order.length;
    cycle = { order, index };
  }

  // 巡回中にシェルが終了してタブが閉じることがある。消えた id は飛ばす。
  const { order } = cycle;
  for (let i = 0; i < order.length; i++) {
    cycle.index = (cycle.index + step + order.length) % order.length;
    if (showTab(order[cycle.index], true)) {
      return;
    }
  }
  cycle = null;
}

/** Ctrl が離れた時点で、表示中のタブを最近使った順の先頭へ確定する */
function commitCycle(): void {
  if (!cycle) {
    return;
  }
  cycle = null;
  // 閉じたタブの配置変更から確定した時、activeTabId はまだ閉じたタブを指している
  const shown = activeTabId;
  if (shown !== null && findTab(shown)) {
    touchMru(shown);
  }
}

/**
 * Ctrl+Tab を xterm より先に捕まえる。xterm は Ctrl の有無に関わらず Tab を
 * タブ文字として pty へ送る (Keyboard.ts の keyCode 9) ので、バブリングを待つと
 * シェルの補完が動いてしまう。capture で拾って伝播ごと止める。
 */
function handleCycleKeydown(e: KeyboardEvent): void {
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

/** キーを消費する。xterm (textarea のリスナー) へも、既定の動作へも渡さない */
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
 * アクティブなタブの選択範囲をクリップボードへ。選択が無ければ何もしない。
 *
 * Clipboard API は secure context でしか生えない。Tauri の webview は secure context
 * だが、無かった時は copy コマンドに落とす (xterm が自分の要素の copy イベントで
 * 選択範囲を書き込む。ターミナルにフォーカスがある時だけ効く)。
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

/**
 * Windows のショートカット (Windows Terminal に合わせる)。
 *
 * macOS の Cmd に当たるキーが無く、Ctrl 単独はシェルのキー (Ctrl+W で単語削除、
 * Ctrl+T で文字の入れ替え等) なので、タブと検索は Ctrl+Shift に寄せる。
 * フォントサイズ (Ctrl+= / Ctrl+- / Ctrl+0) とコピー・貼り付けは Windows Terminal と同じ。
 *
 * xterm は Ctrl 付きのキーを制御文字として pty へ送るので、Ctrl+Tab と同じく
 * document の capture で先に拾って伝播を止める。キーは `code` (物理位置) で見る。
 * Shift を押しているので `key` は配列ごとに違う記号になるため。
 */
function handleWindowsKeydown(e: KeyboardEvent): void {
  if (e.target instanceof Element && e.target.closest("#agent-chat")) return;
  // Alt+矢印でペイン間を移る (Windows Terminal と同じ)。分割していない時はシェルへ通す
  const paneDirection = ARROW_DIRECTIONS[e.key];
  if (paneDirection && e.altKey && !e.ctrlKey && !e.shiftKey && !e.metaKey && grid.cols * grid.rows > 1) {
    consume(e);
    movePaneFocus(paneDirection);
    return;
  }
  if (e.altKey || e.metaKey) {
    return;
  }
  // F3 / Shift+F3 は検索バーが開いている時だけ奪う。閉じている時は mc 等の
  // ファンクションキーとして pty へ流す。
  if (e.key === "F3" && !e.ctrlKey && isSearchOpen()) {
    consume(e);
    findInTerminal(e.shiftKey ? -1 : 1);
    return;
  }
  if (!e.ctrlKey) {
    return;
  }

  // 検索欄でのコピー・貼り付けは入力欄の既定の動作のまま
  if ((e.code === "KeyC" || e.code === "KeyV") && e.target instanceof HTMLInputElement) {
    return;
  }
  // 貼り付けは既定の動作 (textarea への paste イベント) に任せ、xterm がそれを pty へ
  // 送る。xterm の keydown まで届くと ^V を送ってイベントを止めてしまうので、
  // 伝播だけ止めて preventDefault はしない。
  if (e.code === "KeyV") {
    e.stopPropagation();
    return;
  }
  // Ctrl+C は選択がある時だけコピー。無ければ従来どおり割り込み (^C) として pty へ
  if (e.code === "KeyC" && !e.shiftKey) {
    if (copySelection()) {
      consume(e);
      activeTab()?.session.terminal.clearSelection();
    }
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
      if (activeTabId !== null) closeTab(activeTabId);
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
  }
}

function handleKeydown(e: KeyboardEvent) {
  // Ctrl は pty に通す。Ctrl+W (直前の単語を削除) や Ctrl+N (履歴を次へ) は
  // シェルの日常的なキーバインドで、奪うとタブごとシェルが消える。
  // 例外は Ctrl+Tab だけで、こちらは handleCycleKeydown が先に捕まえる
  // (tty では Ctrl+Tab と Tab を区別できないので、奪ってもシェルのキーバインドは
  // 素の Tab で届く)。
  if (!e.metaKey) {
    return;
  }
  const paneDirection = ARROW_DIRECTIONS[e.key];
  if (paneDirection && e.altKey && !e.shiftKey && !e.ctrlKey) {
    e.preventDefault();
    movePaneFocus(paneDirection);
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
  } else if (e.key === "i" && !e.shiftKey) {
    e.preventDefault();
    openAi();
  } else if (e.key === "g" || e.key === "G") {
    // macOS は Cmd を押している間 Shift を文字へ適用しないことがあるので両方受ける
    e.preventDefault();
    findInTerminal(e.shiftKey ? -1 : 1);
  } else if (e.key === "t" || e.key === "n") {
    e.preventDefault();
    createTab();
  } else if (e.key === "w") {
    e.preventDefault();
    if (activeTabId !== null) closeTab(activeTabId);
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
  initSearch(ui.terminalsContainer, () => activeTab()?.session);
  initAi(ui.terminalsContainer, config.ai_enabled, () => activeTab()?.session);
  initTabSummary(config.tab_summary, ui.tabContainer.closest("#tab-bar"), () => activeTabId);
  void initRemoteDrop(ui.terminalsContainer, () => activeTab()?.session, activatePaneAt);
  document.addEventListener("keydown", handleCycleKeydown, true);
  document.addEventListener("keyup", handleCycleKeyup, true);
  // ウインドウが背面へ回ると Ctrl の keyup が届かない (吹き出しは blur で隠れる)。
  // 巡回したまま残すと、次の Ctrl+Tab が古い順序の続きから動く。
  window.addEventListener("blur", commitCycle);
  if (IS_WINDOWS) {
    document.addEventListener("keydown", handleWindowsKeydown, true);
  } else {
    document.addEventListener("keydown", handleKeydown);
  }
  // 最初のタブより先にグリッドを決める (大きなウインドウでは最初から分割して出す)
  relayout();
  render();
  // ウインドウの大きさだけでなく、要約バーの出し入れでも領域の高さは変わる
  new ResizeObserver(relayout).observe(ui.terminalsContainer);

  // 起動済みのところへ届いた要求。表示の合図 (window-shown) より先に送られてくるので、
  // ここで同期的に createTab で起動を予約すれば、空のタブは補充されない
  try {
    await getCurrentWebviewWindow().listen<LaunchInfo>("launch-requested", ({ payload }) => {
      openLaunch(payload);
    });
  } catch (e) {
    console.error("Failed to subscribe to the launch-requested event:", e);
  }
  try {
    await getCurrentWebviewWindow().listen<DisplayConfig>("display-config-changed", ({ payload }) => {
      applyDisplayConfig(payload);
    });
    // 起動時の get_config からこの購読までの間に保存されていたら、その通知は届いていない
    const latest = await loadConfig();
    const pick = (c: DisplayConfig): DisplayConfig => ({ font: c.font, theme: c.theme, panes: c.panes });
    if (JSON.stringify(pick(latest)) !== JSON.stringify(pick(appConfig))) {
      applyDisplayConfig(pick(latest));
    }
  } catch (e) {
    console.error("Failed to subscribe to the display-config-changed event:", e);
  }
  // 起動時の引数や、購読より前に届いた要求。あればそれを最初のタブにする
  const launches = await invoke<LaunchInfo[]>("pending_launches").catch((e) => {
    console.error("Failed to read pending launches:", e);
    return [] as LaunchInfo[];
  });

  // 最初のタブを先に作り始める。起動の予約があるので、購読の直後に
  // 表示の合図が来ても二重には作らない。
  const opening = launches.map(openLaunch).filter((p) => p !== undefined);
  const firstTab =
    opening.length > 0 || groups.length > 0 || hasPendingCreates()
      ? Promise.all(opening)
      : createTab();

  // 表示の合図は Rust が main / small を出すたびに送る (起動時の最初の表示は
  // この購読より前なので届かないが、上の createTab が同じ役を果たす)。
  // 購読に失敗しても、Cmd+T で作れるので初期化は止めない。
  try {
    await getCurrentWebviewWindow().listen("window-shown", refillIfEmpty);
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
