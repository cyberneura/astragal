// チャットペインとターミナルの境界線のドラッグ (main ウインドウだけ)。
//
// チャットの幅は論理ポイントで持ち、localStorage に残す (次に開いた時も同じ幅)。開く時はウインドウを
// その幅だけ広げ、閉じる時は広げた分だけ戻す (chat_window.rs) ので、開閉でターミナルの幅は
// 変わらない。ドラッグはウインドウの中での配分だけを変える。

const STORAGE_KEY = "astragal.chat.width";
/** これより狭いとヘッダーの操作部品が収まらない */
export const MIN_CHAT_WIDTH = 280;
/** ターミナル側に残す最小の幅 */
export const MIN_TERMINAL_WIDTH = 200;

/**
 * 境界線をポインタの位置へ動かした時のチャットの幅。両側の最小幅に収める
 * (ウインドウが両方の最小幅の合計より狭い時はターミナル側を優先して削る)。
 */
export function chatWidthAt(pointerX: number, workspaceLeft: number, workspaceWidth: number): number {
  const width = workspaceLeft + workspaceWidth - pointerX;
  const max = Math.max(MIN_CHAT_WIDTH, workspaceWidth - MIN_TERMINAL_WIDTH);
  return Math.round(Math.min(max, Math.max(MIN_CHAT_WIDTH, width)));
}

/**
 * 開く時のチャットの幅。保存した幅が無ければ (初回)、ターミナルの半分 (開いた後の比率が
 * ターミナル 2 : チャット 1 になる。以前の固定比率と同じ)。
 */
export function initialChatWidth(stored: string | null, terminalWidth: number): number {
  const saved = Number(stored);
  if (stored !== null && Number.isFinite(saved) && saved >= MIN_CHAT_WIDTH) {
    return Math.round(saved);
  }
  return Math.max(MIN_CHAT_WIDTH, Math.round(terminalWidth / 2));
}

export function storedChatWidth(): string | null {
  try {
    return localStorage.getItem(STORAGE_KEY);
  } catch {
    return null;
  }
}

/** #workspace の CSS 変数に幅を書く。styles は pane.css の --chat-width */
export function applyChatWidth(workspace: HTMLElement, width: number): void {
  workspace.style.setProperty("--chat-width", `${width}px`);
}

/** 境界線の要素を作って、チャットペインの直前に置く */
export function attachChatResizer(workspace: HTMLElement, pane: HTMLElement): HTMLElement {
  const handle = document.createElement("div");
  handle.className = "chat-resizer";
  handle.setAttribute("role", "separator");
  handle.setAttribute("aria-orientation", "vertical");
  handle.setAttribute("aria-label", "Resize the agent chat");
  handle.hidden = true;
  pane.before(handle);

  handle.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    handle.setPointerCapture(e.pointerId);
    document.body.classList.add("chat-resizing");
    const move = (event: PointerEvent) => {
      const rect = workspace.getBoundingClientRect();
      applyChatWidth(workspace, chatWidthAt(event.clientX, rect.left, rect.width));
    };
    const end = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
      handle.removeEventListener("lostpointercapture", end);
      document.body.classList.remove("chat-resizing");
      try {
        localStorage.setItem(STORAGE_KEY, String(Math.round(pane.getBoundingClientRect().width)));
      } catch {
        // 保存できなくても、このウインドウの間はドラッグした幅のまま使える
      }
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
    // capture は pointerup / pointercancel 無しで外れることがある。残すと pointer-events: none が解けない
    handle.addEventListener("lostpointercapture", end);
  });
  return handle;
}
