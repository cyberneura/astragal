import { applyTerminalBackground, loadConfig, showStartupError } from "./terminal";
import { initAgentChat } from "./chat/pane";
import { getActiveSession, initTabs } from "./tabs";
import { initCommandSuggest } from "./command-suggest";
import { applyPlatformClass } from "./platform";
import { initMouseIntegration } from "./mouse-integration";

applyPlatformClass();

const terminalsContainer = document.getElementById("terminals")!;

window.addEventListener("load", async () => {
  try {
    const config = await loadConfig();
    applyTerminalBackground(config);
    await initTabs(
      {
        tabContainer: document.getElementById("tabs")!,
        terminalsContainer,
        newTabButton: document.getElementById("new-tab")!,
      },
      config,
    );
    // The ↓ command suggestion is main only (only the main zsh emits OSC 133 boundaries)
    initCommandSuggest(terminalsContainer, config.command_suggest, config.agent_chat.blacklist, getActiveSession);
    // No need to read the state before the tabs (a state that arrives later is applied to every open tab).
    // The tabs and the chat should work even if this fails, so continue without waiting
    initMouseIntegration(document.getElementById("mouse-toggle") as HTMLButtonElement).catch(console.error);
    await initAgentChat(config, getActiveSession);
  } catch (e) {
    showStartupError(terminalsContainer, e);
  }
});
