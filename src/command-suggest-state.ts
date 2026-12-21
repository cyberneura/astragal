// Decisions for the next-command suggestion (command-suggest.ts). Testable because it touches neither
// the DOM nor Tauri

/** Whether it is OK to intercept ↓ (an empty prompt) */
export function canSuggest(state: {
  exited: boolean;
  alternateBuffer: boolean;
  atPrompt: boolean;
  dirty: boolean;
}): boolean {
  return !state.exited && !state.alternateBuffer && state.atPrompt && !state.dirty;
}

/** Whether the reply may be pasted: still the same tab and prompt as when requested, with nothing typed */
export function canPaste(
  state: { active: boolean; exited: boolean; alternateBuffer: boolean; atPrompt: boolean; dirty: boolean; revision: number },
  requestedRevision: number,
): boolean {
  return state.active && canSuggest(state) && state.revision === requestedRevision;
}
