import type { Terminal } from "xterm";
import { SearchAddon } from "xterm-addon-search";
import type { ISearchOptions } from "xterm-addon-search";
import { IS_WINDOWS, shortcutLabel } from "./platform";
import { speedUpLongLines } from "./search-long-lines";
import type { Session } from "./terminal";

// ── Terminal Search (Cmd+F) ──────────────────────────────────────────────────
//
// One shared DOM bar displays the active terminal's own query and visibility.
// Session keys are weak so closing a terminal also releases its search state.
// Each window runs in its own JS context, so the state is kept in module variables.

/**
 * Highlight limit. The addon highlights from the oldest match, so beyond the limit the newest ones get
 * no color until selected and the count can only be shown as "limit+" (resultIndex arrives as -1 for those).
 * Each highlight keeps a marker that is updated on every trimmed line, and clearing them is quadratic:
 * at 10,000 a keystroke blocks for over 0.5 s.
 */
const HIGHLIGHT_LIMIT = 3000;

/** Colors must be #RRGGBB (an addon restriction) */
const SEARCH_OPTIONS: ISearchOptions = {
  decorations: {
    matchBackground: "#5a4a14",
    activeMatchBackground: "#c77d00",
    // The overview ruler is not used (overviewRulerWidth is not set), but the type requires this
    matchOverviewRuler: "#ffd23f",
    activeMatchColorOverviewRuler: "#ff9f0a",
  },
};

/**
 * Load the search addon onto a terminal.
 *
 * xterm-addon-search 0.13 caches each line's text for up to 15 seconds and discards it only when the
 * cursor moves (onCursorMove) or on resize. When the prompt returns to the same position as before
 * after a command's output (the same column on the bottom row), the output grew but the cursor "did not move",
 * so the stale cache remains and new output is not found by the search (confirmed by measurement).
 * Discard it on every write. It is a private method, so do nothing if it is absent
 * (xterm-addon-search is deprecated and 0.13.0 is the last version. Revisit when moving to @xterm/addon-search).
 */
export function createSearchAddon(terminal: Terminal): SearchAddon {
  const search = new SearchAddon({ highlightLimit: HIGHLIGHT_LIMIT });
  speedUpLongLines(search);
  terminal.loadAddon(search);
  terminal.onWriteParsed(() => destroyLinesCache(search));
  return search;
}

function destroyLinesCache(search: SearchAddon): void {
  const internals = search as unknown as { _destroyLinesCache?: () => void };
  internals._destroyLinesCache?.();
}

let bar: HTMLElement;
let input: HTMLInputElement;
let count: HTMLElement;
let getActiveSession: () => Session | undefined;
/** The session carrying the highlights. Its highlights are cleared on tab switch */
let searchedSession: Session | null = null;
/** Sessions whose count is already subscribed. Subscribe only once per session */
const subscribed = new WeakSet<Session>();
const states = new WeakMap<Session, { term: string; open: boolean }>();
let displayedSession: Session | undefined;

function saveSearchState(): void {
  if (displayedSession) {
    states.set(displayedSession, { term: input.value, open: !bar.hidden });
  }
}

function button(label: string, title: string, onClick: () => void): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = "button";
  el.className = "search-button";
  el.textContent = label;
  el.title = title;
  el.setAttribute("aria-label", title);
  // Do not take focus away from the input on press. If it did, Enter / Esc would stop working
  el.addEventListener("mousedown", (e) => e.preventDefault());
  el.addEventListener("click", onClick);
  return el;
}

export function initSearch(container: HTMLElement, activeSession: () => Session | undefined): void {
  getActiveSession = activeSession;

  bar = document.createElement("div");
  bar.id = "search-bar";
  bar.hidden = true;

  input = document.createElement("input");
  input.type = "text";
  input.className = "search-input";
  input.placeholder = IS_WINDOWS ? "Find (Enter / Shift+Enter)" : "Find";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.setAttribute("aria-label", "Find in terminal");

  count = document.createElement("span");
  count.className = "search-count";
  count.setAttribute("aria-live", "polite");

  bar.append(
    input,
    count,
    button("↑", `Previous match (${shortcutLabel("⇧⌘G", "Shift+F3")})`, () => findInTerminal(-1)),
    button("↓", `Next match (${shortcutLabel("⌘G", "F3")})`, () => findInTerminal(1)),
    button("×", "Close (Esc)", closeSearch),
  );
  container.appendChild(bar);

  input.addEventListener("input", () => {
    saveSearchState();
    runSearch(true);
  });
  syncSearchWithActiveTab();
  input.addEventListener("keydown", handleInputKeydown);
}

function handleInputKeydown(e: KeyboardEvent): void {
  // Enter / Esc that commit an IME conversion are not search actions
  if (e.isComposing) {
    return;
  }
  if (e.key === "Escape") {
    e.preventDefault();
    closeSearch();
  } else if (e.key === "Enter") {
    e.preventDefault();
    findInTerminal(e.shiftKey ? -1 : 1);
  }
}

export function isSearchOpen(): boolean {
  return bar !== undefined && !bar.hidden;
}

/**
 * Open the search bar and focus the input. If already open, reselect the input
 * (so pressing Cmd+F again lets you type the next term right away).
 *
 * When opening from the closed state, a one-line selection in the terminal becomes the search term.
 */
export function openSearch(): void {
  if (!bar) {
    return;
  }
  syncSearchWithActiveTab();
  if (!getActiveSession()) {
    return;
  }
  if (bar.hidden) {
    const selection = getActiveSession()?.terminal.getSelection() ?? "";
    if (selection && !selection.includes("\n")) {
      input.value = selection;
    }
    bar.hidden = false;
    saveSearchState();
    runSearch(true);
  }
  input.focus();
  input.select();
}

/**
 * Close the search bar, clear the highlights and return focus to the terminal.
 *
 * The current match's selection is deliberately kept, so the found text can be copied with Cmd+C
 * right away; this matches the search in other terminals (iTerm2 / VSCode).
 */
export function closeSearch(): void {
  if (!bar || bar.hidden) {
    return;
  }
  bar.hidden = true;
  saveSearchState();
  clearSearchedSession();
  count.textContent = "";
  getActiveSession()?.terminal.focus();
}

/**
 * Move to the next (1) / previous (-1) match. Even if the search bar is closed, if the previous search
 * term remains, open the bar and search (the Cmd+G behavior).
 */
export function findInTerminal(direction: 1 | -1): void {
  if (!bar) {
    return;
  }
  syncSearchWithActiveTab();
  if (!input.value) {
    return;
  }
  if (bar.hidden) {
    bar.hidden = false;
  }
  saveSearchState();
  runSearch(false, direction);
}

/** Restore the active terminal's query and visibility without copying another tab's search. */
export function syncSearchWithActiveTab(): void {
  if (!bar) {
    return;
  }
  const session = getActiveSession();
  if (session === displayedSession) {
    return;
  }
  const hadInputFocus = document.activeElement === input;
  saveSearchState();
  clearSearchedSession();
  displayedSession = session;
  const state = session ? states.get(session) : undefined;
  input.value = state?.term ?? "";
  bar.hidden = !(state?.open ?? false);
  count.textContent = "";
  bar.classList.remove("no-results");
  if (!bar.hidden) {
    runSearch(true);
  } else if (hadInputFocus) {
    input.blur();
    session?.terminal.focus();
  }
}

function clearSearchedSession(): void {
  searchedSession?.search.clearDecorations();
  searchedSession = null;
}

/**
 * Call after clearing the active tab's buffer (Cmd+K).
 *
 * `terminal.clear()` is neither a write nor a cursor move, so the addon does not discard the line text
 * cache and does not recount the matches either. Discard the cache so the next Cmd+G does not act on
 * the contents of cleared lines, and recount on the current buffer if the search bar is open.
 *
 * Before recounting, `clearDecorations()` also discards the search-term cache. When the term is the
 * same as last time, the addon skips recomputing all matches and returns the number of highlights it has,
 * so searching again without discarding it would keep the count of cleared lines (pointed out by Codex).
 */
export function syncSearchAfterClear(): void {
  if (!bar) {
    return;
  }
  const session = getActiveSession();
  if (!session) {
    return;
  }
  destroyLinesCache(session.search);
  session.search.clearDecorations();
  if (!bar.hidden) {
    runSearch(true);
  }
}

/**
 * @param incremental Search on every keystroke. Stays on the current match as long as it still matches the term
 * @param direction 1 goes down (newer output), -1 goes up (older output)
 */
function runSearch(incremental: boolean, direction: 1 | -1 = 1): void {
  const session = getActiveSession();
  if (!session) {
    return;
  }
  subscribeResults(session);
  searchedSession = session;

  const term = input.value;
  if (!term) {
    // Called with an empty term, the addon only clears highlights and selection and sends no count event
    session.search.clearDecorations();
    session.terminal.clearSelection();
    showCount(session, -1, 0, false);
    return;
  }
  const options = { ...SEARCH_OPTIONS, incremental };
  if (direction === 1) {
    session.search.findNext(term, options);
  } else {
    session.search.findPrevious(term, options);
  }
}

function subscribeResults(session: Session): void {
  if (subscribed.has(session)) {
    return;
  }
  subscribed.add(session);
  // When output grows, the addon searches again by itself and sends an event, so the count is
  // updated from the events alone, without recounting from here
  session.search.onDidChangeResults(({ resultIndex, resultCount }) => {
    showCount(session, resultIndex, resultCount, true);
  });
}

function showCount(session: Session, index: number, total: number, searched: boolean): void {
  // Do not overwrite the visible display with a count that arrives late from a background tab's addon
  if (session !== getActiveSession() || bar.hidden) {
    return;
  }
  bar.classList.toggle("no-results", searched && total === 0);
  if (!searched) {
    count.textContent = "";
  } else if (total === 0) {
    count.textContent = "No results";
  } else if (index >= 0) {
    count.textContent = `${index + 1} of ${total}${total >= HIGHLIGHT_LIMIT ? "+" : ""}`;
  } else if (total >= HIGHLIGHT_LIMIT) {
    count.textContent = `${HIGHLIGHT_LIMIT}+ matches`;
  } else {
    count.textContent = `${total} matches`;
  }
}
