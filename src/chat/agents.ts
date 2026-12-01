// チャットのエンジン (vendor/beckwell-ai-chat) から、Astragal が使うエージェントのプロトコルを選ぶ
import { createClaudeProtocol } from "../../vendor/beckwell-ai-chat/src/claude.ts";
import { createCodexProtocol } from "../../vendor/beckwell-ai-chat/src/codex.ts";
import type { ChatHost, ChatProtocol, ProtocolOptions } from "../../vendor/beckwell-ai-chat/src/types.ts";

export type ChatAgent = "claude" | "codex";

const CLIENT_INFO = { name: "astragal", title: "Astragal", version: "0" };

export function createProtocol(agent: ChatAgent, host: ChatHost, options: ProtocolOptions): ChatProtocol {
  return agent === "codex"
    ? createCodexProtocol(host, { clientInfo: CLIENT_INFO, ...options })
    : createClaudeProtocol(host, options);
}
