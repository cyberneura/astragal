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
  /** The input has text that was not sent */
  draft: boolean;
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
  if (chat?.draft) {
    reasons.push("The agent chat has an unsent draft.");
  }
  const [first, ...details] = reasons;
  return first === undefined ? null : { title: `${first} Close this tab?`, details };
}

/**
 * Why a tab whose shell has exited must not close by itself, or null if its chat has nothing to lose
 * (CYBERNEURA-DEV-1771). Reads on from "keeping this tab open because".
 */
export function chatKeepsTab(chat: ChatActivity | null): string | null {
  if (chat?.busy) {
    return "its agent chat is still working";
  }
  if (chat && chat.queued > 0) {
    return "its agent chat has queued messages";
  }
  return chat?.draft ? "its agent chat has an unsent draft" : null;
}
