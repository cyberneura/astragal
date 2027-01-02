// What the Settings window does before it leaves a page with unsaved edits (CYBERNEURA-DEV-1770).
// No DOM here, so that `pnpm test:settings` can run it.

export type UnsavedAnswer = "save" | "discard" | "cancel";

export interface UnsavedPage {
  isDirty(): boolean;
  ask(): Promise<UnsavedAnswer>;
  /** @returns false if nothing was saved (invalid values, a write error, or the user backed out) */
  save(): Promise<boolean>;
}

/** "stay" keeps the page as it is. "saved" means save() has already reloaded the form */
export type LeaveResult = "clean" | "saved" | "discarded" | "stay";

export async function leavePage(page: UnsavedPage): Promise<LeaveResult> {
  if (!page.isDirty()) return "clean";
  const answer = await page.ask();
  if (answer === "cancel") return "stay";
  // A save that was already running can finish while the question is up
  if (!page.isDirty()) return "clean";
  if (answer === "discard") return "discarded";
  return (await page.save()) ? "saved" : "stay";
}
