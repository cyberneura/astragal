// What to ask before closing a tab that is not idle (CYBERNEURA-DEV-1663). Pure, so
// `pnpm test:close` can run it under node. The dialog itself is close-confirm.ts.

/** The command in the tab's foreground (foreground.rs). The name is null when it could not be read */
export interface RunningCommand {
  name: string | null;
}

/** The tab's agent chat (agentChatActivity in chat/pane.ts) */
export interface ChatActivity {
  busy: boolean;
  queued: number;
}

export interface CloseQuestion {
  title: string;
  /** What else would be lost, one sentence per line */
  details: string[];
}

/** Null when nothing is going on in the tab, so it can be closed without asking */
export function closeQuestion(running: RunningCommand | null, chat: ChatActivity | null): CloseQuestion | null {
  const reasons: string[] = [];
  if (running) {
    reasons.push(running.name ? `"${running.name}" is still running.` : "A command is still running.");
  }
  if (chat?.busy) {
    reasons.push("The agent chat is still working.");
  }
  if (chat && chat.queued > 0) {
    reasons.push(
      chat.queued === 1
        ? "1 queued chat message has not been sent."
        : `${chat.queued} queued chat messages have not been sent.`,
    );
  }
  const [first, ...details] = reasons;
  return first === undefined ? null : { title: `${first} Close this tab?`, details };
}
