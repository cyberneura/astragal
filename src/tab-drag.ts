// Reorder tabs by pointer drag. File drops are received by Tauri's WebView.
const DRAG_THRESHOLD = 5;
const SCROLL_EDGE = 24;

interface DropTarget {
  button: HTMLButtonElement;
  before: boolean;
}

export function initTabDrag(
  bar: HTMLElement,
  move: (sourceId: number, targetId: number, before: boolean) => void,
): void {
  let drag: {
    button: HTMLButtonElement;
    pointerId: number;
    x: number;
    y: number;
    started: boolean;
    cancelled: boolean;
  } | undefined;
  let target: DropTarget | undefined;
  let scrollFrame = 0;

  function markTarget(next?: DropTarget): void {
    if (target?.button === next?.button && target?.before === next?.before) {
      return;
    }
    target?.button.classList.remove("drop-before", "drop-after");
    target = next;
    target?.button.classList.add(target.before ? "drop-before" : "drop-after");
  }

  function targetAt(x: number, y: number): DropTarget | undefined {
    const rect = bar.getBoundingClientRect();
    if (x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom) {
      return undefined;
    }
    const buttons = Array.from(bar.querySelectorAll<HTMLButtonElement>(".tab-button"));
    for (const button of buttons) {
      const bounds = button.getBoundingClientRect();
      if (bounds.right >= x) {
        return { button, before: x < bounds.left + bounds.width / 2 };
      }
    }
    const last = buttons[buttons.length - 1];
    return last && { button: last, before: false };
  }

  function updateTarget(x: number, y: number): void {
    markTarget(targetAt(x, y));
    cancelAnimationFrame(scrollFrame);
    if (!target) {
      return;
    }
    const rect = bar.getBoundingClientRect();
    const edge = Math.min(SCROLL_EDGE, rect.width / 3);
    const delta = x < rect.left + edge ? -8 : x > rect.right - edge ? 8 : 0;
    if (delta !== 0) {
      scrollFrame = requestAnimationFrame(() => {
        const previous = bar.scrollLeft;
        bar.scrollLeft += delta;
        if (bar.scrollLeft !== previous) {
          updateTarget(x, y);
        }
      });
    }
  }

  function finish(): void {
    const previous = drag;
    drag = undefined;
    previous?.button.classList.remove("dragging");
    markTarget();
    cancelAnimationFrame(scrollFrame);
    if (previous && bar.hasPointerCapture(previous.pointerId)) {
      bar.releasePointerCapture(previous.pointerId);
    }
  }

  bar.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || !event.isPrimary || !(event.target instanceof Element)) {
      return;
    }
    const button = event.target.closest<HTMLButtonElement>(".tab-button");
    if (!button || event.target.closest(".tab-close")) {
      return;
    }
    finish();
    drag = {
      button,
      pointerId: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      started: false,
      cancelled: false,
    };
  });

  // Capture starts only once the movement exceeds the threshold, so ordinary clicks reach the button.
  window.addEventListener("pointermove", (event) => {
    if (!drag || event.pointerId !== drag.pointerId) {
      return;
    }
    if ((event.buttons & 1) === 0) {
      finish();
      return;
    }
    if (drag.cancelled) {
      return;
    }
    if (!drag.started) {
      if (Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < DRAG_THRESHOLD) {
        return;
      }
      drag.started = true;
      bar.setPointerCapture(event.pointerId);
      drag.button.classList.add("dragging");
    }
    updateTarget(event.clientX, event.clientY);
  });

  window.addEventListener("pointerup", (event) => {
    if (!drag || event.pointerId !== drag.pointerId) {
      return;
    }
    const source = drag.button;
    // Even if another tab closes during the drag, the last marked tab is the insertion target.
    const drop = drag.started && !drag.cancelled && target?.button.isConnected ? target : undefined;
    finish();
    if (drop) {
      move(Number(source.dataset.tabId), Number(drop.button.dataset.tabId), drop.before);
    }
  });

  bar.addEventListener("lostpointercapture", (event) => {
    if (event.target === bar && event.pointerId === drag?.pointerId) {
      finish();
    }
  });
  window.addEventListener("pointercancel", (event) => {
    if (event.pointerId === drag?.pointerId) {
      finish();
    }
  });
  window.addEventListener("blur", finish);
  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && drag?.started) {
      event.preventDefault();
      event.stopPropagation();
      // Keep the capture until the button is released, to prevent a click on the original tab.
      drag.cancelled = true;
      drag.button.classList.remove("dragging");
      markTarget();
      cancelAnimationFrame(scrollFrame);
    }
  }, true);
}
