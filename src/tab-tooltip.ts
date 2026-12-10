import { placeTooltip } from "./tab-tooltip-position.ts";

// The speech-bubble tooltip under a tab (CYBERNEURA-DEV-1467). It shows the tab's summary
// (with either tab_summary.display) or, without one, the full `-e` command.
//
// Our own element rather than the `title` attribute: the native tooltip appears after a long,
// fixed delay, cannot be styled, and is drawn at the pointer instead of under the tab.
//
// - One bubble per window, created on first use and reused (position: fixed on <body>, so the
//   tab bar's overflow does not clip it)
// - Appears SHOW_DELAY_MS after the pointer rests on a tab. Moving to another tab while it is
//   shown switches at once, like native tooltips do
// - Hidden on mouseleave, on a click (the tab is being used, not read), on scrolling the tab bar
//   (or anything containing it; other panes scrolling does not count),
//   when the window loses focus, and when the tab is closed (a removed element gets no mouseleave)
// - The text is read when shown, and again when the summary changes while it is shown

const SHOW_DELAY_MS = 400;
/** Leaving a shown bubble's tab and entering another within this time shows the new one at once */
const SWITCH_GRACE_MS = 150;
/** Height of the arrow; the bubble sits this far below the tab */
const ARROW_SIZE = 6;

type TextSource = () => string;

const sources = new WeakMap<HTMLElement, TextSource>();
let bubble: HTMLDivElement | undefined;
let bubbleText: HTMLDivElement | undefined;
/** The tab the bubble is shown for (or is about to be shown for) */
let anchor: HTMLElement | null = null;
let visible = false;
/** When a shown bubble was last hidden by leaving its tab (performance.now()) */
let leftShownAt = -Infinity;
let timer: number | undefined;
let globalListenersAdded = false;

/** Shows `text()` in the bubble while the pointer is on `button`. An empty string shows nothing. */
export function attachTabTooltip(button: HTMLElement, text: TextSource): void {
  sources.set(button, text);
  addGlobalListeners();
  button.addEventListener("mouseenter", () => {
    window.clearTimeout(timer);
    anchor = button;
    // mouseleave of the previous tab has already hidden the bubble, so "still shown" is judged by time
    if (visible || performance.now() - leftShownAt < SWITCH_GRACE_MS) {
      show(button);
      return;
    }
    timer = window.setTimeout(() => show(button), SHOW_DELAY_MS);
  });
  button.addEventListener("mouseleave", () => {
    if (anchor === button) {
      if (visible) {
        leftShownAt = performance.now();
      }
      hideTabTooltip();
    }
  });
  button.addEventListener("mousedown", () => {
    if (anchor === button) {
      hideTabTooltip();
    }
  });
}

/**
 * Call when a tab's text or name changed. Rereads the text and places the bubble again: a renamed
 * tab to the left of the hovered one changes its width and moves the hovered tab.
 */
export function refreshTabTooltip(): void {
  if (visible && anchor) {
    show(anchor);
  }
}

/** Call when `button` is removed. A removed element gets no mouseleave, so its bubble would stay. */
export function detachTabTooltip(button: HTMLElement): void {
  sources.delete(button);
  if (anchor === button) {
    hideTabTooltip();
  }
}

export function hideTabTooltip(): void {
  window.clearTimeout(timer);
  timer = undefined;
  if (anchor) {
    anchor.removeAttribute("aria-describedby");
  }
  anchor = null;
  visible = false;
  bubble?.classList.remove("visible");
}

function show(button: HTMLElement): void {
  const text = sources.get(button)?.() ?? "";
  if (!text || !button.isConnected) {
    hideTabTooltip();
    return;
  }
  const el = ensureBubble();
  bubbleText!.textContent = text;
  anchor = button;
  visible = true;
  button.setAttribute("aria-describedby", el.id);
  // Measure with the new text before placing it. The bubble is display: block even while hidden
  // (opacity), so offsetWidth is the real width. Its width shrinks to fit the room right of `left`,
  // so measure from the left edge, not from where the previous bubble was.
  el.style.left = "0px";
  const rect = button.getBoundingClientRect();
  const { left, arrowX } = placeTooltip(
    rect.left,
    rect.width,
    el.offsetWidth,
    document.documentElement.clientWidth,
  );
  el.style.left = `${left}px`;
  el.style.top = `${rect.bottom + ARROW_SIZE}px`;
  el.style.setProperty("--arrow-x", `${arrowX}px`);
  el.classList.add("visible");
}

function ensureBubble(): HTMLDivElement {
  if (bubble) {
    return bubble;
  }
  bubble = document.createElement("div");
  bubble.id = "tab-tooltip";
  bubble.setAttribute("role", "tooltip");
  bubbleText = document.createElement("div");
  bubbleText.className = "tab-tooltip-text";
  bubble.appendChild(bubbleText);
  document.body.appendChild(bubble);
  return bubble;
}

function onScroll(event: Event): void {
  const target = event.target;
  if (!anchor || target === document || (target instanceof Node && target.contains(anchor))) {
    hideTabTooltip();
  }
}

function addGlobalListeners(): void {
  if (globalListenersAdded) {
    return;
  }
  globalListenersAdded = true;
  window.addEventListener("blur", hideTabTooltip);
  window.addEventListener("resize", hideTabTooltip);
  // The tab bar scrolls sideways; the bubble would be left pointing at nothing. scroll does not
  // bubble, but capture on document sees every element's. Only scrolling that moves the tab counts:
  // the terminal and a streaming chat log scroll all the time while a summary is being read.
  document.addEventListener("scroll", onScroll, { capture: true, passive: true });
  document.addEventListener("keydown", hideTabTooltip, { capture: true });
}
