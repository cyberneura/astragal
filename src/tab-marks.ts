/**
 * The dot on a tab where something happened while it was not showing (CYBERNEURA-DEV-1665). Rust finds it in the
 * output (activity.rs) and does not send the kinds that are turned off in the config.
 */
export type TabMark = "finished" | "bell" | "failed";

/** For screen readers: the dots only differ in color */
export const MARK_LABELS: Record<TabMark, string> = {
  finished: "Command finished",
  bell: "Bell",
  failed: "Command failed",
};

const STRENGTH: Record<TabMark, number> = { finished: 1, bell: 2, failed: 3 };

/**
 * There is one dot per tab, so what most needs a look stays until the tab is shown: a later success does not cover
 * up a failure nobody has seen, nor the bell of the command that rang it.
 */
export function strongerMark(current: TabMark | undefined, next: TabMark): TabMark {
  return current && STRENGTH[current] >= STRENGTH[next] ? current : next;
}
