# What Astragal can do

Astragal is a terminal app for macOS and Windows. It has a main window with tabs and a small terminal that drops
down from the menu bar, and it can work with Claude Code, Codex and other AI tools. This page shows what you can do
with it.

![Showing a chart with imgcat, then pressing Down after a failed command to get the fix typed in](images/demo.gif)

- [Drop a terminal down from the menu bar](#drop-a-terminal-down-from-the-menu-bar)
- [The window splits itself as it grows](#the-window-splits-itself-as-it-grows)
- [Chat with Claude Code or Codex next to the terminal](#chat-with-claude-code-or-codex-next-to-the-terminal)
- [Describe a command in words with Cmd+I](#describe-a-command-in-words-with-cmdi)
- [Tabs name themselves](#tabs-name-themselves)
- [Press Down for the next command](#press-down-for-the-next-command)
- [See images in the terminal](#see-images-in-the-terminal)
- [Drop files on an ssh tab to copy them](#drop-files-on-an-ssh-tab-to-copy-them)
- [Turn the mouse off for vim and tmux](#turn-the-mouse-off-for-vim-and-tmux)
- [Open a tab from the command line](#open-a-tab-from-the-command-line)
- [Know when a long command is done](#know-when-a-long-command-is-done)
- [Keep secrets in 1Password, not in the config file](#keep-secrets-in-1password-not-in-the-config-file)
- [Update from the menu](#update-from-the-menu)

## Drop a terminal down from the menu bar

![A small terminal hanging from the Astragal icon in the menu bar](images/popover.png)

Click the Astragal icon in the menu bar (the notification area on Windows) and a small terminal drops down under
it. Use it to type one command and go back to what you were doing. Click the icon again, or click somewhere else,
and it hides. Its tabs and shells keep running while it is hidden.

The popover and the main window each have a global hotkey, so you can show and hide them from any app:

```yaml
hotkeys:
  window: "Control+Option+Command+A"        # the main window
  small_window: "Shift+Option+Command+A"    # the popover
```

## The window splits itself as it grows

![A wide window split into two panes: a web server log on the left, git commands on the right](images/split-panes.png)

Make the window wide and the terminal area splits into two panes side by side. Make it tall and it splits into two
rows. You do not split by hand: when the window gets small again, the panes join back. By default the split happens
past 1,100 points wide and 800 points tall; you can set up to three widths and three heights, for a grid of up to
4 x 4.

Tabs are shown in groups, one tab for each pane. Click a tab to show its group, drag a tab to move it to another
group, and use Cmd+Option+arrow keys to move between panes.

```yaml
panes:
  column_breakpoints: [1100]   # add a column past each width
  row_breakpoints: [800]       # add a row past each height
```

## Chat with Claude Code or Codex next to the terminal

![The chat pane explains why pytest failed, and its command has been typed into the terminal](images/agent-chat.png)

Click **Chat** in the main window and a chat with Claude Code or Codex opens on the right. The window gets wider, so
the terminal keeps its size. It uses the CLI you already have and its normal login, so Astragal needs no API key.

When you send a message, the last three commands you ran in that tab and their output go with it, so you can just
ask "why did this fail?". You can see exactly what will be sent before sending, change the number (0 to 20), and
any command that contains words such as `password`, `token` or `api_key` is left out.

The agent can suggest a command, and Astragal can type it into the terminal for you. It never presses Enter: you
read the command and run it yourself. Each tab has its own conversation.

## Describe a command in words with Cmd+I

![The Ask AI bar with "find files over 100 MB under here" and the suggested find command](images/ask-ai.png)

Press Cmd+I, write what you want to do ("find files over 100 MB under here"), and press Enter. Astragal asks an AI
tool for one shell command and shows it. Press Enter again and it is typed into the prompt. **It never runs the
command for you.** Select some output first (an error message, for example) and it is sent along, so you can ask
"fix this".

You choose the AI tool: the Anthropic or OpenAI API, Claude Code, Codex, or the model built into the Mac (`fm`),
which keeps everything on the Mac. It is off until you turn it on.

## Tabs name themselves

![Tabs named "web-shop dev server", "cart.py discount" and "access.log tail", with a summary of the git tab under the tab bar](images/tab-summary.png)

Astragal can name each tab after what you are doing in it, and write a one- or two-sentence summary of what is
happening there. Hover over a tab to read the summary, or show it under the tab bar. It is updated a few seconds
after a tab stops printing, at most once every two minutes by default. It is off until you turn it on.

```yaml
tab_summary:
  enabled: true
  provider: claude-code   # or codex / fm / anthropic / openai
  display: bar        # tooltip (default) or bar
```

## Press Down for the next command

![After "No module named pytest", pressing Down types "python3 -m pip install pytest"](images/command-suggest.png)

At an empty prompt, press Down. Astragal looks at the commands you just ran and their output, and types the command
you are likely to run next, such as the fix for a command that failed. It never presses Enter. Once you type
something, Down walks your shell history as usual. It works in zsh tabs of the main window and is off until you
turn it on.

## See images in the terminal

![A bar chart shown inside the terminal with imgcat](images/inline-images.png)

Images printed with `imgcat` (iTerm2's inline image protocol) and SIXEL are drawn in the terminal. PNG, JPEG and
GIF work, so you can check a chart or a screenshot without leaving the terminal, also on a server over ssh.

## Drop files on an ssh tab to copy them

When the tab is running `ssh`, drag files onto the window. Astragal asks which folder on the server to put them in
(your home folder by default) and copies them with `scp`, using the same host, user, port and key as the ssh
command. Folders are copied with everything in them. This works on macOS when the ssh login needs no password
(keys or an agent).

## Turn the mouse off for vim and tmux

The mouse button next to `+` in the tab bar turns mouse reporting off. Then vim and tmux no longer take your clicks,
so dragging selects text you can copy, as in a plain shell. Click it again and the program gets the mouse back.

## Open a tab from the command line

```shell
astragal -e 'free -m | grep Mem'       # run a command in a new tab
astragal --working-directory ~/src     # open a new tab in ~/src
```

Scripts and other tools can open a tab and run a command in it. The tab stays open with the output after the
command ends. On macOS, the menu bar icon's menu installs the `astragal` command.

## Know when a long command is done

Start a build, go to another tab, and its tab gets a dot when the build is done: blue when it worked, red when it
failed. A yellow dot means a program rang the bell, as AI agents do when they wait for you.

If you went to another app, a notification tells you instead, for commands that took 20 seconds or more. Click it
and Astragal shows that tab, also when it is in the popover. The notification says how it ended and how long it
took; the command and its output are never in it.

```yaml
notifications:
  notify_long_command_seconds: 60   # 0 turns command notifications off
  notify_bells: false
```

## Keep secrets in 1Password, not in the config file

Settings are in `~/.config/astragal/config.yaml`, and only the values you write change the defaults.
`config_override_command` runs a command when Astragal starts and puts its output on top of the file, so API keys
can stay in 1Password:

```yaml
config_override_command: op read "op://development/astragal/config-yaml"
```

## Update from the menu

Choose Check for Updates… in the menu bar icon's right-click menu (or in the app menu on macOS). If there is a newer
release, Astragal asks first, then downloads it, installs it and restarts (on Windows, an Astragal started with `-e`
closes instead, so the command does not run again). It never checks or installs on its own.
