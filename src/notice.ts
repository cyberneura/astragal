// A short message in the corner of the focused pane, for actions that show nothing by themselves.

const SHOWN_MS = 2500;

let notice: HTMLElement | undefined;
let timer: number | undefined;

export function initNotice(container: HTMLElement): void {
  notice = document.createElement("div");
  notice.id = "terminal-notice";
  notice.hidden = true;
  notice.setAttribute("aria-live", "polite");
  container.appendChild(notice);
}

export function showNotice(text: string, isError = false): void {
  if (!notice) {
    return;
  }
  const shown = notice;
  window.clearTimeout(timer);
  shown.textContent = text;
  shown.classList.toggle("error", isError);
  shown.hidden = false;
  timer = window.setTimeout(() => {
    shown.hidden = true;
  }, SHOWN_MS);
}
