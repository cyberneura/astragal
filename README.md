# Astragal

A lightweight terminal app for macOS and Windows (Tauri 2.x + xterm.js).

Website: https://www.cyberneura.com/app/astragal

![Showing a chart with imgcat, then pressing Down after a failed command to get the fix typed in](docs/images/demo.gif)

## What it can do

**[See every feature with screenshots →](docs/features.md)**

- **A terminal under the menu bar icon.** A small popover terminal drops down from the menu bar (the notification
  area on Windows). It and the tabbed main window each have a global hotkey.
- **Panes that follow the window size.** A wide window splits into columns and a tall one into rows, by itself.
- **Chat with Claude Code or Codex.** A chat pane next to the terminal, using the CLI you already log in to. Your
  last commands and their output go with each message, with secret-looking lines left out.
- **Ask AI (Cmd+I).** Describe a command in words and it is typed into the prompt. It never presses Enter.
- **Tab names and summaries.** Each tab is named after what you do in it, with a short summary.
- **Next-command suggestions.** Press Down at an empty prompt for the command you likely want next.
- **Inline images.** `imgcat` and SIXEL images are drawn in the terminal.
- **Drop files to copy them over ssh** (macOS), with the same host and key as the ssh in the tab.

The AI features can use the Anthropic or OpenAI API, Claude Code, Codex, or the model on the Mac (`fm`). Ask AI,
tab summaries and suggestions are off by default.

## Feature list

- A main window with tabs. Hiding a window with no tabs left and showing it again
  opens a fresh tab, in both the main window and the popover
- Split panes that follow the window size. When the terminal area gets wider than
  1100 points it splits into two side by side, and taller than 800 points into two
  stacked (see [Split panes](#split-panes))
- A small popover terminal that drops down from the menu bar (tray) icon
  (left click the icon to open it, right click for the menu, which also has an About
  entry with the version and links)
- Global hotkeys to show and hide the windows
- Ctrl+Tab cycles tabs in most-recently-used order, so pressing it repeatedly flips
  between the last two tabs. Hold Ctrl and press Tab twice for the second most recent
  tab, three times for the third, and add Shift to walk the other way
- Cmd+Shift+[ and Cmd+Shift+] step to the previous and next tab in tab bar order,
  wrapping around at the ends (the same shortcuts iTerm2 uses)
- Cmd+F searches the terminal output (scrollback included) of the active tab, in both
  the main window and the popover. Enter / Shift+Enter (or Cmd+G / Cmd+Shift+G) jump to
  the next / previous match, and Esc closes the search bar. Text selected in the terminal
  becomes the search term when the bar opens. Each terminal keeps its own search term and
  whether the search bar is open when switching tabs or panes
- Each tab keeps the last 10,000 lines of scrollback (a wrapped line counts once per screen row)
- Cmd+K clears the active tab's screen and scrollback, keeping the line you are typing
  (the same as Clear Buffer in iTerm2). It does nothing while a full-screen program such
  as vim or less is showing; the scrollback is still there once you leave it
- Cmd+Up and Cmd+Down scroll to the previous and next prompt, so you can get back to the start of a long
  output. Cmd+Shift+O, or Copy Last Output in the View menu and in the menu bar icon's menu, copies the output of the
  last finished command, without the prompt and the command line. A line that wraps on the screen is copied
  as one line. The menu copies from the window you used last. Both work in zsh, and in shells that print
  OSC 133 marks (fish does); elsewhere, and in full-screen programs such as vim, Cmd+Up and Cmd+Down do nothing
- New tabs start in your home directory, or in the directory of the tab you open them from with
  `terminal.new_tab_directory: current`. From a tab connected with ssh it is the local directory. On
  Windows the directory is known only when the shell reports it (OSC 7)
- A tab that is not showing gets a dot when its command finishes: blue, or red if the command failed.
  It gets a yellow dot when a program rings the bell. The dot goes away when you open the tab
- When Astragal is not in front, or the tab's window is hidden (the popover hides as you click elsewhere),
  a notification tells about bells and about commands that took 20 seconds or more. Click it to go to the
  tab. It has the tab's first name (such as `zsh 1`, not one given by an AI tool), the outcome and the time
  taken, never the command or its output. Change the
  time, or turn off any of these, under Notifications in Settings or `notifications` in the config file.
  Commands are followed in zsh, and in shells that print OSC 133 marks; elsewhere, and in tabs opened with `astragal -e`, only bells work
- Closing a tab (Cmd+W or ×) asks first when a command is still running in it (`"vim" is still
  running. Close this tab?`), or when its agent chat is answering or has queued messages or
  an unsent draft. Otherwise a tab waiting at the shell prompt closes at once. Turn it off with `terminal.confirm_close: false`.
  On Windows only the agent chat is checked, since the running command cannot be detected
- Cmd+Q asks before quitting (every terminal session ends with the app): a "Quit Astragal?"
  sheet opens on the main window, and Quit or a second Cmd+Q quits. Quit Astragal in the app menu,
  clicked with the mouse, quits at once (macOS)
- Check for Updates… in the menu bar icon's right-click menu (and in the app menu on macOS)
  looks for a newer release. It downloads and installs it, then restarts Astragal, only after
  you choose Install and Restart (on Windows, an Astragal started with `-e` closes instead of
  restarting, so the command does not run again). There is no automatic check
- Inline images: `imgcat` (iTerm2's inline image protocol) and SIXEL output are drawn in
  the terminal. See [Inline images](#inline-images)
- Mouse integration toggle: the mouse button next to `+` in the tab bar of the main
  window and the popover (also View > Mouse Integration on macOS, and the menu bar icon's right-click menu)
  turns mouse reporting on and off. When it is off, programs such as vim or tmux no longer
  receive clicks and drags, so dragging selects text for copying, and the scroll wheel
  (a two-finger swipe) is no longer sent to them, neither as mouse reports nor as Up / Down
  keys; it still scrolls the scrollback at the shell prompt. Option+click (Alt+click on Windows)
  no longer moves the cursor either, since that move is sent as arrow keys. Turning it back on
  restores the mouse mode the program asked for. It applies to every tab and the popover,
  and is on again after the app restarts
- Cmd+click a URL to open it in the default browser. Holding Cmd underlines the URL
  under the pointer, and a URL that soft-wraps across lines opens in full
- Click the menu bar icon to show or hide the popover; right-click it for the menu
- On macOS, the app icon appears in the Dock only while the main window is shown. Clicking
  it brings the main window to the front
- Settings… (the menu bar icon's right-click menu, or Astragal > Settings… / Cmd+, on macOS)
  edits the config file in a window. See [Settings window](#settings-window)
- Launch at Login in the menu bar icon's right-click menu starts Astragal when you log in,
  with only the menu bar icon (no main window). Open the main window from the same menu or
  with the hotkey
- Ask AI (optional, off by default): press Cmd+I, describe what you want to do, and a
  shell command is typed into the prompt for you to check and run yourself. See
  [Ask AI](#ask-ai)
- Drop files to copy them over ssh: while the active tab is running `ssh` (directly in the
  tab, not inside tmux), dragging files over the window highlights it as a drop zone.
  Dropping them asks for confirmation and a remote directory (your home directory by
  default), then copies them with `scp` using the same host, user, port, identity and
  `-o` options as that ssh. Folders are copied recursively. Authentication must work
  without typing (keys, an agent, or an ssh ControlMaster connection), because there is
  no terminal to type a password into
- Run a command in a new tab from the command line: `astragal -e 'free -m | grep Mem'`.
  See [Command line](#command-line)
- Configuration through `~/.config/astragal/config.yaml`

## Agent chat

Click **Chat** in the main window to open an agent pane on the right. The window
widens by the chat's width where screen space permits, so the terminal keeps its width
(the first time, the chat is half as wide as the terminal). Drag the border between the
terminal and the chat to resize them; the chat's width is remembered for the next time.
The chat uses the full window height; the tab bar and terminal summary stay in the left
pane. Closing the pane narrows the window by what opening added (dragging the border only
moves it inside the window); maximized and fullscreen windows keep their size. The menu-bar popover does not include chat.

Choose **Claude Code** or **Codex**. Install the CLI and sign in with its normal
subscription login first. The chat starts the CLI set in
[Available AI Tools](#available-ai-tools), and a tool turned off there cannot be started. Astragal uses Beckwell's stream-json / app-server chat
engine, so replies appear as chat messages, Markdown, tool activity and approval
cards, not as a CLI terminal. No API key is required by Astragal. Your CLI account,
configuration and plan limits determine authentication and billing; a CLI
configured for API billing will continue to use it. Reported dollar amounts are
CLI estimates, not necessarily subscription charges.

Press **Command+Enter** to send a message (**Ctrl+Enter** on Windows), or click
**Send**. Enter inserts a newline. The keyboard shortcut is inactive during IME
composition, including Japanese conversion.

While the agent is answering, sending does not interrupt it: the message is
queued above the input and sent automatically, oldest first, each time the agent
finishes a turn. Until a queued message is sent you can edit it in place, append
it to the message above (↑), or remove it (×). **Stop** and **New chat** hold the
queue so it does not start by itself; click **Resume** in the queue header, or
send a message directly, to continue. A message the agent never accepted (it could
not be written, or the agent exited first) is put back at the head of the held
queue. The queue belongs to the terminal tab and is
not saved when the tab is closed. Terminal context is shared when each queued
message is actually sent, not when it was queued.
Chat controls use icons: a speech bubble for chat, a paper plane for Send, a square
for Stop, a link for Follow, a history clock for Turns, and a terminal for
Auto-paste. Hover over each control for a quick tooltip, or focus it with the
keyboard. Accessible labels retain the control names.

Each terminal tab has its own conversation and agent process. The agent starts
when its chat is first opened. The directory is taken from the local shell's
notification when available, otherwise your home directory; edit the path below
the provider to choose another project. Changing provider, manually editing the
path, or clicking **+** (New chat) stops the previous process and starts a new
conversation. Closing the
pane retains the conversation and running process; closing the terminal tab or
quitting Astragal stops the process. Remote SSH terminals do not start a remote
agent: the agent always runs locally.

With **Codex**, enable **Follow** beside the path to follow this terminal tab's
directory without losing the conversation. Each new message uses the latest
local directory reported by the shell; work already running keeps its original
directory. Follow is off by default for each tab. Turn it off to keep the displayed
directory fixed. This requires local OSC 7 directory notifications (included in
Astragal's zsh integration); if the directory is unknown or reported as remote,
messages wait until a local directory is available or Follow is turned off.
Claude Code uses a fixed launch directory, so its Follow switch is disabled.

### Terminal context and privacy

Submitting a message shares the last **3 completed command turns** (command plus
output) by default. Change **Turns** in the toolbar (0–20; 0 disables new terminal
sharing). Expand the context preview to inspect exactly the terminal text that
will be included. Opening the pane alone sends no terminal text. Incomplete
commands and output before shell integration starts are not shared.

A turn containing any built-in blacklist substring is excluded in full,
case-insensitively: `password`, `passwd`, `token`, `apikey`, `api_key`, `api-key`,
`secret_`, `private key`, `private_key`, or `authorization:`. Matching ignores ANSI
formatting and normalizes Unicode compatibility characters. Additional entries
extend this list. Excluded turns are not replaced with older turns. Very large turns
are also excluded, rather than partially shared. At most 20 completed turns are held in memory per terminal.

This is a substring filter, not a secret detector: an unlabelled secret can still
be shared. It filters the terminal context Astragal attaches, not the agent's
independent file and tool access. CLI tools use their normal permissions and
configuration; approve access accordingly. Reducing Turns cannot retract text
already sent to a conversation. Use New chat to begin with fresh agent context;
provider-managed session logs and retention follow the CLI's settings.

Interactive **zsh** gets OSC 133 command boundaries automatically through temporary
startup wrappers; your dotfiles are sourced and never edited. Shells already
emitting OSC 133 A/C/D boundaries also work. Without these boundaries (including
most bash/fish/PowerShell configurations, `zsh -f`, and direct `astragal -e`
commands), the pane reports that no shell integration is available and sends no
terminal turns. Chat itself remains available. A local `ssh` invocation is one
turn until it exits unless the remote shell emits its own boundaries.

### Writing commands back

The agent can propose a command using a single-line `astragal-terminal` fenced
block. With **Auto-paste** enabled, Astragal places that command into the original
terminal only if the chat is visible, the original tab is still selected, and the
shell prompt is empty and unchanged since the request. It refuses writeback to
running commands, exited shells and alternate screens such as vim. It never
presses Enter. Review the command and press Enter yourself to execute it.

Each code block in a completed AI response has an **Insert into terminal** icon
next to Copy. It inserts that block at the current terminal cursor without pressing
Enter, even if you have edited the prompt since sending the message. Multiline
blocks and tabs require the shell's bracketed paste mode so they remain editable
input. Terminal control characters are rejected. Stop interrupts the agent's
response and disables automatic writeback for that response.

```yaml
agent_chat:
  enabled: true
  provider: claude           # claude or codex
  context_turns: 3           # 0–20; toolbar changes last for this tab
  blacklist: ["internal_id", "credential"]
  auto_paste: true           # paste only; never execute
```

The chat engine is the shared [beckwell-ai-chat](https://github.com/cyberneura/beckwell-ai-chat)
(git submodule at `vendor/beckwell-ai-chat`; run `git submodule update --init` after cloning).
How Astragal uses it is documented in [Beckwell chat engine](docs/beckwell-chat.md).

## Install

### macOS

```shell
brew install --cask cyberneura/tap/astragal
```

Releases are universal `.dmg` files (Intel / Apple Silicon), signed with a Developer ID
and notarized (both the app and the `.dmg`).

### Windows

Get the latest `Astragal_x.y.z_x64-setup.exe` from the
[Releases](https://github.com/cyberneura/astragal/releases) page and run it. The
installer is not code-signed, so SmartScreen warns on first run ("Windows protected
your PC" → More info → Run anyway). It installs for the current user and needs no
administrator rights.

Or, with winget:

```shell
winget install Cyberneura.Astragal
```

Releases are submitted to [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs)
by hand after they are published, and a version only becomes installable after
Microsoft's moderators merge it, which takes days. So winget can lag behind the latest
release. See [docs/winget.md](docs/winget.md).

### Command line

On macOS, choose **Install 'astragal' Command in PATH** from the menu bar icon's
right-click menu. It creates `/usr/local/bin/astragal`, a symbolic link to the app's
binary, and asks for an administrator password when `/usr/local/bin` is not writable.
On Windows, call `astragal.exe` from the install folder.

```shell
astragal                                # bring Astragal to the front
astragal -e 'free -m | grep Mem'        # run a command in a new tab
astragal -e ls -la "my dir"             # every argument after -e belongs to the command
astragal --working-directory ~/src      # open a new tab in ~/src
```

- `-e` / `--exec` runs the command with your shell (`shell.command` and `shell.args`
  plus `-c`; `/C` for cmd, `-Command` for PowerShell, and `-e sh -c` for `wsl.exe`),
  in a new tab of the main window. A single argument goes to the shell as is, so it
  can hold pipes; several arguments are quoted one by one and joined. On Windows, pass
  the command as one argument (`-e "dir | findstr foo"`), since cmd and PowerShell
  quote differently
- The tab starts in the current directory, or in `--working-directory`
- `astragal` returns right away and does not wait for the command. When the command
  exits, the tab stays open with its output unless you typed into it (the same rule as
  `terminal.close_on_exit`)

### Windows differences

The shell runs in a ConPTY (Windows 10 1809 or later). Everything above works on Windows
too, with these differences:

- The default shell is Windows PowerShell (`powershell.exe`) with no arguments.
  `$SHELL` is ignored. Set `shell.command` to `pwsh.exe`, `cmd.exe`, `wsl.exe`, etc.
  to use another one.
- Shortcuts follow Windows Terminal, since Ctrl alone belongs to the shell:

  | macOS | Windows |
  |---|---|
  | Cmd+T / Cmd+N (new tab) | Ctrl+Shift+T / Ctrl+Shift+N |
  | Cmd+W (close tab) | Ctrl+Shift+W |
  | Cmd+1 … Cmd+9 (go to tab) | Ctrl+Shift+1 … Ctrl+Shift+9 |
  | Cmd+F (search) | Ctrl+Shift+F |
  | Cmd+G / Cmd+Shift+G (next / previous match) | F3 / Shift+F3 (while the search bar is open) |
  | Cmd+K (clear screen and scrollback) | Ctrl+Shift+K |
  | Cmd+Up / Cmd+Down (previous / next prompt) | Ctrl+Up / Ctrl+Down, only where the shell prints OSC 133 marks. Otherwise they go to the program |
  | Cmd+Shift+O (copy the last command's output) | Ctrl+Shift+O |
  | Cmd+I (Ask AI) | Ctrl+Shift+I |
  | Cmd+= / Cmd+- / Cmd+0 (font size) | Ctrl+= / Ctrl+- / Ctrl+0 |
  | Cmd+C / Cmd+V | Ctrl+Shift+C / Ctrl+Shift+V. Ctrl+C copies when text is selected (otherwise it interrupts), Ctrl+V pastes |
  | Cmd+click a URL | Ctrl+click a URL |
  | Cmd+Shift+[ / ] (previous / next tab) | Not available; use Ctrl+Tab / Ctrl+Shift+Tab |
  | Cmd+Option+arrow keys (move between panes) | Alt+arrow keys, only while the window is split |

- Dropping files to copy them over ssh is not available.
- The popover opens from the notification area icon. With the taskbar at the bottom of
  the screen it opens above the icon.
- In `hotkeys`, `Command` / `Super` means the Windows key. The defaults
  (`Control+Option+Command+A` = Ctrl+Alt+Win+A) are kept as they are.
- The config file lives at `%USERPROFILE%\.config\astragal\config.yaml`.
- `config_override_command` is split like a POSIX shell command line, so a backslash
  escapes the next character. Write Windows paths with forward slashes
  (`C:/tools/op.exe`) or in single quotes. No directories are appended to `PATH`.

## Configuration

The config file is `~/.config/astragal/config.yaml` (or `config.yml` if that is the one
present). On first launch a template is generated with every entry commented out.
Only the entries you write override the defaults.

```yaml
font:
  # CSS font-family list passed to xterm.
  # Nerd Fonts have no CJK glyphs, so keep a CJK font in the fallbacks.
  family: "'RobotoMono Nerd Font', Menlo, 'Hiragino Sans', monospace"
  size: 13

shell:
  command: /bin/zsh # defaults to $SHELL, then /bin/zsh (powershell.exe on Windows)
  args: ["-l"] # login shell by default ([] on Windows)
  env:
    LANG: ja_JP.UTF-8

terminal:
  # Close the tab when its shell process exits. Set to false to keep the tab
  # open, so the output stays on screen and can be copied.
  # A shell that exits before you type anything in that tab keeps its tab either
  # way, so a shell that fails to start stays readable. So does a tab whose agent
  # chat is answering, has queued messages or has an unsent draft, also with
  # confirm_close off. It does not close on its own later; close it when you are done.
  close_on_exit: true
  # Ask before closing a tab where a command is still running, or whose agent chat
  # is answering, has queued messages or has an unsent draft.
  confirm_close: true
  # Where a new tab starts: home, or current for the directory of the tab you open it from.
  new_tab_directory: home

notifications:
  # Dots on tabs that are not showing
  mark_finished_commands: true
  mark_bells: true
  # Notify about commands that took at least this many seconds. 0 turns it off.
  notify_long_command_seconds: 20
  notify_bells: true

# Global hotkeys. Set an empty string to disable one.
hotkeys:
  window: "Control+Option+Command+A"
  small_window: "Shift+Option+Command+A"

window:
  main:
    width: 900
    height: 580
    hide_on_blur: false
  # The popover that drops down from the menu bar icon.
  small:
    width: 800
    height: 600
    hide_on_blur: true

panes: # Split panes; up to 3 ascending values each, [] never splits that way
  column_breakpoints: [1100] # add a column past each width (points)
  row_breakpoints: [800] # add a row past each height (points)

theme: # xterm theme; only the keys you write are overridden
  background: "#111111"
  foreground: "#e6e6e6"

ai_tools: # the AI tools the features below can use; see Available AI Tools
  claude_code:
    enabled: true
    command: "" # path or name of the CLI; empty uses claude on the login shell's PATH
    model: "" # default model (not for agent chat); empty uses each feature's default
  codex:
    enabled: true
    command: "" # empty uses codex
    model: ""
  fm:
    enabled: true
    command: "" # empty uses fm
  anthropic:
    enabled: true
    api_key: "" # empty uses the ANTHROPIC_API_KEY environment variable
    model: ""
  openai:
    enabled: true
    api_key: "" # empty uses the OPENAI_API_KEY environment variable
    model: ""

ai: # Ask AI (Cmd+I). Off by default
  enabled: false
  provider: anthropic # anthropic / claude-code / codex / fm / openai
  model: "" # empty uses the tool's model, then the default (anthropic: claude-opus-5)
  effort: low # anthropic only; sent as output_config.effort; "" to leave it out

tab_summary: # Tab names and summaries. Off by default
  enabled: false
  provider: claude-code # claude-code / codex / fm / openai / anthropic
  display: tooltip # tooltip (hover a tab) or bar (also two lines under the tab bar)
  model: "" # empty uses the tool's model, then the provider's default
  interval_seconds: 120 # at least 15

command_suggest: # Next-command suggestions with Down. Off by default
  enabled: false
  provider: claude-code # claude-code / codex / fm / openai / anthropic
  model: "" # empty uses the tool's model, then the provider's default
  context_turns: 3 # completed commands to send, 0-20
```

Hotkey modifiers are `Control` / `Option` (`Alt`) / `Shift` / `Command` (`Cmd`, `Super`).
If registration fails, the reason is printed in the terminal as a warning. Note that
macOS `RegisterEventHotKey` registers per process, so when another app or the system
already holds the same combination, **registration still succeeds — the key simply never
arrives, and no warning is printed**. If a hotkey does nothing, try a different
combination.

Set the `ASTRAGAL_CONFIG` environment variable to a config file path to start using that
file instead.

### Split panes

The terminal area of a window (the agent chat pane is not counted) is split into a grid
when it is larger than the breakpoints in `panes`. Each value a width goes past adds a
column, and each value a height goes past adds a row, so three values each give up to
4 x 4 panes.

- When split, the tab bar shows groups. Each group holds up to one tab per pane.
  Click a tab to show its group and focus that terminal. The visible group is outlined,
  and the focused tab and pane are highlighted
- A group's tabs fill the grid from left to right, starting at the top row.
  Unused panes stay empty, even when other groups contain tabs
- Drag a tab before or after another tab to reorder it or move it to another group.
  If a group exceeds the pane count, its last tab starts a group immediately to its right.
  Tabs can also be reordered when the window shows a single pane
- When the number of panes changes, Astragal regroups the tabs in tab bar order and
  keeps the focused terminal visible
- Cmd+T appends a tab to the visible group if it has room, or starts a new group
  at the right end of the tab bar. Clicking an empty pane also opens a tab in that group
- Closing a tab shifts the remaining tabs in its group toward the top left.
  Closing the last tab in the visible group switches to a neighboring group
- Cmd+Option+arrow keys (Alt+arrow keys on Windows) move between panes
- The search bar, Ask AI and dropped files work on the focused pane. While dragging
  files, the pane under the pointer becomes the focused one

### Settings window

Settings… in the menu bar icon's right-click menu (Astragal > Settings…, Cmd+, on macOS)
edits the same file with a form: one line of help per option, a Default button to go back
to the default value, and errors shown next to the field (nothing is saved while a field
is invalid). A hotkey is set in one of two ways: turn on the modifier buttons and choose
the key from the list (letters, digits, F1–F20, arrows, symbols, numpad), or click Record
and press the whole combination. The list reaches keys the window never sees when
pressed, such as F-keys that macOS turns into brightness or volume keys, or a
combination another app already holds. A value written by hand that the buttons cannot
show as it is (`CmdOrCtrl`, which means a different key on each platform, or a value
global-hotkey cannot read) is shown as written and kept until you change it.

- **Font, theme and panes apply as soon as you save**, to the open terminals in both
  windows. Everything else applies the next time Astragal starts: when a save includes
  such a change, Settings says so and Restart Now restarts it (open tabs and their shells
  are closed). Keys set by `config_override_command` keep their running values.
- Saving rewrites the file from the form, so **comments in it are removed**, and only the
  values that differ from the defaults are written. Before the first save, a copy of the
  file is kept next to it as `config.yaml.bak` (or `config.yml.bak`), and if the file has
  comments you wrote, Settings asks once before overwriting it. A symbolic link is kept;
  the file it points to is written.
- A file Astragal cannot read (a YAML error or an unknown key) is never overwritten. The
  window shows the error instead; fix it with Edit as Text or Open Config File. Edit as
  Text edits the file as it is, comments included, and only saves text Astragal can read.
- Going between the form and Edit as Text, Restart Now and closing the window ask about
  unsaved changes first: save them, discard them, or go back. Quitting Astragal does not.
- The options are split into pages, chosen on the left. A page with an invalid field is
  marked in the list.
- API key fields never show the key. You can keep the key in 1Password (recommended: the
  field shows the YAML to store and the `op read` command for `config_override_command`)
  or enter it directly, in which case it is saved in plain text in the file.
- Keys that `config_override_command` overrides are read-only in the window, and their
  values are never written to the file: the window works on the file alone, not on the
  values merged from 1Password. Test next to the command runs it and reports how many keys
  it overrides, without showing any value.

### Available AI Tools

Ask AI, tab names and summaries, next-command suggestions and agent chat each pick an AI
tool with their `provider`. The tools are set up once, in `ai_tools` (the Available AI
Tools page of the Settings window):

| Tool | Provider name | What it is |
|---|---|---|
| `claude_code` | `claude-code` (agent chat: `claude`) | the Claude Code CLI, on your Claude subscription |
| `codex` | `codex` | the Codex CLI, on your ChatGPT subscription |
| `fm` | `fm` | `fm respond`, Apple's on-device Foundation Models (needs a macOS with the `fm` command). Nothing leaves the Mac |
| `anthropic` | `anthropic` | the Anthropic API |
| `openai` | `openai` | the OpenAI API |

- All tools are on by default. Nothing is sent until you turn on a feature that uses one.
  A tool turned off cannot be used: a feature set to it reports an error instead, and the
  Settings window does not offer it.
- `command` is the full path or the name of the CLI. Empty uses `claude` / `codex` / `fm`.
  Ask AI, summaries and suggestions start it through your login shell (zsh / bash / ksh,
  without `.zshrc`), agent chat through an interactive login shell (with `.zshrc`). The
  Settings window looks the CLIs up the same ways when it opens and when you change the
  path. One it cannot find is greyed out with the reason (`Not installed: codex was not
  found on PATH.`) and cannot be picked; Claude Code or Codex found only by an
  interactive shell (a `PATH` set in `.zshrc`) can be picked for agent chat only — write
  its full path to use it everywhere. Finding the command does not mean you are logged in; that shows when it is
  used.
- `api_key` is the key of the API tools; empty uses the `ANTHROPIC_API_KEY` /
  `OPENAI_API_KEY` environment variable. Apps started from Finder or the Dock do not see
  variables set in your shell profile, so prefer putting the key in the YAML printed by
  [config_override_command](#config_override_command), e.g. a 1Password item holding
  `ai_tools: {anthropic: {api_key: sk-ant-...}}`.
- `model` is the tool's default model for Ask AI, summaries and suggestions (agent chat
  uses the CLI's own setting). A feature's own `model` wins over it, and an empty one
  falls back to the feature's default.

### Ask AI

Press Cmd+I (Ctrl+Shift+I on Windows), write what you want to do in plain words
("find files over 100 MB under here", "undo the last git commit but keep the changes"),
and press Enter. Astragal asks the provider for a single shell command and shows it in the bar.
Press Enter again to type it into the prompt of the tab you opened the bar in. **It never
presses Enter in the terminal for you** — read the command, edit it if needed, and run it
yourself. Esc closes the bar, and so does switching tabs.

Select some terminal output (an error message, say) before pressing Cmd+I to send it
along as context ("fix this"). The bar tells you when a selection will be sent.

It is off until you turn it on, because it sends text to an outside service:

```yaml
ai:
  enabled: true
```

- **What is sent** to the provider: what you typed in the bar, the OS and shell
  names, and the terminal text you had selected when you opened the bar (if any). Nothing
  else from the terminal is sent.
- **Provider**: a tool from [Available AI Tools](#available-ai-tools); `anthropic` by
  default. The CLIs run as for [tab names and summaries](#tab-names-and-summaries):
  without tools, in an empty directory, with sandboxing required for Claude Code and
  Codex, so they cannot read your files or use your skills. With `fm`, the request and
  selection together are limited to 2,000 characters. Starting a CLI takes a few seconds,
  so the API is quicker.
- **Model**: `ai.model`, then the tool's `model`. Without either, `anthropic` uses
  `claude-opus-5` with `effort: low`. For quicker answers set `model: claude-haiku-4-5` and
  `effort: ""` (Haiku does not accept the effort setting). The other providers use the
  same defaults as tab names and summaries; `effort` is not used.
- An answer that spans several lines or contains control characters is shown as an error
  instead of being typed in, so nothing can run before you see it. Nothing is typed in
  while a full-screen program such as vim is showing either.

### Tab names and summaries

Astragal can name each tab after what you are doing in it ("API server", "cargo test")
and write a one- or two-sentence summary of its latest state. A name is at most 10
full-width or 20 half-width characters and differs from the names of the other open tabs
(a number is added when two would clash). The summary shows in a speech bubble under the
tab when you hover it, and with `display: bar` also in two lines under the tab bar (longer
text ends in an ellipsis; hover the tab to read all of it).

It is off until you turn it on, because it sends what is on the screen to the provider:

```yaml
tab_summary:
  enabled: true
  provider: claude-code
```

`provider` is a tool from [Available AI Tools](#available-ai-tools). The model is
`tab_summary.model`, then the tool's `model`, then:

| `provider` | Runs | Default model |
|---|---|---|
| `claude-code` | `claude -p` | `haiku` |
| `codex` | `codex exec` | the CLI's default |
| `fm` | `fm respond` | — |
| `openai` | the OpenAI API | `gpt-6-luna` |
| `anthropic` | the Anthropic API | `claude-haiku-5-5` |

- **When it runs**: 5 seconds after a tab stops printing, at most once per
  `interval_seconds` (120 by default) per tab, one tab at a time. A tab whose text has not
  changed since the last time is not sent again.
- **What is sent**: the last 120 lines of the tab's main screen (up to 8,000 characters;
  2,000 for `fm`) and the names of the other tabs. The text of a full-screen program such
  as vim is not sent.
- **The CLIs run without tools.** Terminal output can contain anything, including text
  written to look like instructions, so `claude` is started with `--tools ""` and no MCP
  servers or user/project settings, and `codex` with its shell, code, image, browser, app and sub-agent tools disabled and without your
  `~/.codex/config.toml` (so no MCP servers). They
  run in an empty temporary directory.
- **Sandboxing is required for Claude Code and Codex summaries.** Codex uses
  `--sandbox read-only`. Claude Code is started with sandboxing enabled,
  `failIfUnavailable: true` and `allowUnsandboxedCommands: false`: it refuses to start
  if sandboxing is unavailable and cannot retry commands outside the sandbox.
  This requires a Claude Code version that supports these settings and a supported
  sandbox environment; native Windows cannot run Claude Code summaries this way.
- `claude` and `codex` are started through your login shell (zsh / bash) so that they find
  `node` and themselves on your usual `PATH`. With another shell, or if they are installed
  somewhere unusual, set the tool's `command` (`ai_tools.claude_code.command` and so on) to
  the full path. On Windows, it must point to an executable (`.exe`), not a `.cmd` shim.
- When a summary fails (the CLI is not installed, not logged in, no API key…), the reason
  is shown where the summary would be and the tab keeps its name.

### Next-command suggestions

At an empty shell prompt, press **Down** and Astragal asks the provider for the next
command you are likely to run (for example, the fix for the command that just failed, or
its usual follow-up) and types it in. **It never presses Enter**; you read it and decide.

```yaml
command_suggest:
  enabled: true
  provider: claude-code # or codex / fm / openai / anthropic
```

- **When Down is taken**: only in the main window's zsh tabs (where Astragal knows the
  prompt boundaries), at the prompt, before you have typed anything on it. Once you type
  or press Up, Down walks the shell history as usual. In vim and other full-screen
  programs Down is left alone.
- **What is sent**: the OS and shell names, the current directory, and the last
  `context_turns` (3 by default) completed commands with their output (each turn up to
  2,000 characters, 8,000 in total; 2,000 for `fm`). Turns containing secret-looking words
  (`password`, `token`, `api_key`, ... and `agent_chat.blacklist`) are left out entirely.
- **Providers** are the tools from [Available AI Tools](#available-ai-tools), with the
  same default models as tab names and summaries, run the same way (the CLIs without
  tools, in an empty directory, with sandboxing required).
- A reply with more than one line or control characters is rejected. If you type, leave
  the prompt, switch tabs, start typing with an input method or move the focus away while
  waiting, the suggestion is dropped.
- Astragal sees keystrokes, not zsh's line editor: a line placed in the editor by
  `print -z` or a `zle-line-init` widget still looks like an empty prompt, and the
  suggestion is inserted at the cursor.

### config_override_command

Runs a command that writes YAML to stdout and recursively merges the result on top of
the config file. This is the hook for pulling settings out of 1Password and the like.

```yaml
config_override_command: op read "op://development/astragal/config-yaml"
```

- Mappings are merged recursively; scalars and lists are replaced wholesale.
- **The command runs without a shell.** It has to be on `PATH` or written as an absolute
  path (on macOS, `/opt/homebrew/bin` and `/usr/local/bin` are appended to `PATH`).
- It times out after 60 seconds. If the command fails, Astragal starts with the local
  config and prints the reason in the terminal as a warning.

## Inline images

Astragal draws images sent with iTerm2's inline image protocol (what `imgcat` from
iTerm2's shell integration emits, `ESC ] 1337 ; File=inline=1;size=N: <base64> BEL`)
and SIXEL, using xterm.js's image addon. PNG, JPEG and GIF (first frame only) are
supported. The `size` field has to be the exact byte count of the file; `imgcat` sends it
that way, but a sequence with a wrong size is dropped silently. Images are kept per tab up
to 64 MB of decoded pixels; older ones are evicted first and leave a placeholder pattern in
the scrollback.

## Troubleshooting

Astragal writes down why it stopped, so that a bug report can say more than the system crash
report does. Attach these files to a bug report:

- `panic.log`: the message, source location and stack of an internal error (a Rust panic)
  that ended the app.
- `exceptions.log` (macOS): an Objective-C exception that AppKit raised while dispatching an
  event (a click, a key press, a menu). These no longer quit Astragal: it records the name,
  reason and stack, also sends them to Console.app, and keeps running, as other Cocoa apps do.
  Exceptions raised from inside Astragal's own native code are not covered and still end
  the app.

The files are in `~/Library/Logs/Astragal/` on macOS and `%LOCALAPPDATA%\Astragal\logs\` on
Windows (`$XDG_DATA_HOME/Astragal/logs/` or `~/.local/share/Astragal/logs/` on Linux).

## Development

```shell
pnpm install
pnpm tauri dev
```

## Build

```shell
pnpm tauri build
```

The build produces `src-tauri/target/release/bundle/macos/Astragal.app` on macOS
(`./astragal` is a CLI wrapper that launches that bundle) and the NSIS installer under
`src-tauri/target/release/bundle/nsis/` on Windows (`pnpm tauri build --bundles nsis`).

### Local deployment on macOS

```shell
pnpm deploy:local
```

`scripts/local-deploy.sh` builds for the current Mac, signs the app with the installed
`Developer ID Application: Cyberneura K.K. (2YN5TLNQ9J)` certificate, and replaces
`/Applications/Astragal.app`. Set `SIGN_IDENTITY` to use another signing identity or
`DEST_DIR` to use another existing installation directory. Reusing the same identity
keeps macOS folder access permissions stable across builds.

The script verifies the signature before replacing the installed app and removes the
build-directory copy after installation. It does not notarize, publish a release, or
restart the running app. Restart Astragal when ready to use the new build.

## Release

A release is triggered by the version in `src-tauri/tauri.conf.json`. Change the version
and land it on `main`, and `.github/workflows/release.yml` builds it and creates a
GitHub Release; leave the version alone and nothing happens no matter how many times you
push (what decides whether it runs is not the diff but whether that version has already
been released).

```shell
pnpm release            # bump the patch version, push to main, and watch the build
pnpm release minor
pnpm release major
```

`scripts/release.sh` only runs when `main` is clean and matches `origin/main`. The build
runs on macOS and Windows runners in parallel. The macOS job goes through Developer ID
signing and notarization (the tauri CLI notarizes the `.app`, then `notarytool` notarizes
and staples the `.dmg`) and uploads the universal `.dmg`; the Windows job uploads the
unsigned NSIS installer (`*_x64-setup.exe`). Both go into one draft Release for the
`v<version>` tag, which is published only after both succeed. Pull requests run the
tests on both macOS and Windows. The signing secrets
(`APPLE_CERTIFICATE` / `APPLE_CERTIFICATE_PASSWORD` / `APPLE_SIGNING_IDENTITY` /
`APPLE_ID` / `APPLE_PASSWORD` / `APPLE_TEAM_ID`) are already registered on the
repository, and the build fails up front, naming the missing one, if any of them is
missing (the tauri CLI would otherwise skip signing or notarizing the app without an
error).

Check for Updates… needs every release signed with the updater key: the
`TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` secrets, whose public half
is `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`. The build stops if either secret is
missing. Before publishing, the workflow verifies both platforms' update files against that
public key and attaches `latest.json`, which the app reads from the latest release.

The Homebrew cask (cyberneura/homebrew-tap) updates itself hourly from the latest
release, so it can take up to an hour for a new version to show up in `brew`. winget is
not updated by the workflow: after the release is published, run `pnpm winget:submit`
on a Mac to open the pull request to microsoft/winget-pkgs; see [docs/winget.md](docs/winget.md).

## Third-party licenses

`THIRD-PARTY-NOTICES.txt` lists the licenses of the libraries bundled into the app: every
Rust crate compiled into the macOS and Windows binaries, and the npm packages named in
`dependencies` in `package.json` (they bring no further runtime packages of their own). It is
compiled into the app and shown by "Third-Party Licenses" in the tray menu (and in the app menu
on macOS). Regenerate it
after adding or updating a dependency; the Rust tests fail if a direct dependency is missing
from it.

```shell
cargo install cargo-about --locked --features cli   # once
pnpm notices
```

## Tests

```shell
cd src-tauri && cargo test
pnpm exec tsc --noEmit
pnpm test:mouse
pnpm test:search
pnpm test:command-suggest
pnpm test:panes
```

## Icons

The masters live in `resources/app-icons/` and are rendered from SVG by `generate.py`
(which needs `rsvg-convert`). There are five of them because padding, artwork size and
color are handled differently per use.

| File | Use |
|---|---|
| `astragal-mac-icon.png` | macOS app icon. 10% padding around the artwork |
| `astragal-win-icon.png` | Windows app icon (`icon.ico`, Square/Store logos). No padding, and the artwork is enlarged to fill the plate |
| `astragal-favicon.png` | Web, and the plain PNGs (`32x32.png` etc.). No padding, artwork laid out as on macOS |
| `tray-mac.png` | Menu bar. Monochrome + transparency (a template image) |
| `tray-win.png` | Windows tray. Full color |

The Windows icon enlarges the artwork itself, not just the plate. The dark plate
blends into a dark Windows taskbar, so what reads as the icon's size there is the
light artwork; at its macOS proportions it looked small next to other apps.

Apply them to `src-tauri/icons/` in the order below. `pnpm tauri icon` overwrites the
whole of `src-tauri/icons/` every time, so running it once on its own silently drops the
padding on the macOS icon and the enlarged artwork on the Windows icon.

```shell
python3 resources/app-icons/generate.py

pnpm tauri icon "$PWD/resources/app-icons/astragal-favicon.png"
rm -rf src-tauri/icons/android src-tauri/icons/ios

# Windows-only assets come from the Windows master
tmp=$(mktemp -d)
pnpm tauri icon "$PWD/resources/app-icons/astragal-win-icon.png" -o "$tmp"
cp "$tmp"/icon.ico "$tmp"/Square*Logo.png "$tmp"/StoreLogo.png src-tauri/icons/
rm -rf "$tmp"

cp resources/app-icons/astragal-mac-icon.png resources/app-icons/mac-original.png
bash scripts/generate-macos-icons.sh

cp resources/app-icons/tray-mac.png resources/app-icons/tray-win.png src-tauri/icons/
```

`icon.ico` is also the NSIS installer icon (`bundle.windows.nsis.installerIcon`).
Without that setting the installer shows the stock NSIS icon.

To see which resolutions the generated `.icns` actually holds — useful when an icon
looks soft somewhere and you need to tell whether the bundle is at fault — run:

```shell
python3 resources/app-icons/inspect_icns.py
```

It needs nothing but the standard library, and exits non-zero if any of the sizes
macOS asks for (16 through 512) is missing. 1024 is reported when it is absent but
does not fail the check: an app whose master artwork is 512px cannot produce one,
and an upscaled entry is not resolution — macOS falls back to 512 either way.

For macOS, use `bash scripts/generate-macos-icons.sh`, not the legacy
single-master `build_icns.py`. The fixed master, separate small-size layout,
ARGB encoding, asset-catalog registration and native rendering verification are
documented in [resources/app-icons/README.md](resources/app-icons/README.md).
The ICNS stays largest-first for 1Password, while 16pt/32pt @1x use their own
full-bleed artwork. Windows and tray assets keep their separate source images.

### Notarized local installation

`pnpm deploy:local` builds and signs the app with the Cyberneura Developer ID, submits it to Apple for notarization, staples the ticket, and verifies it before replacing `/Applications/Astragal.app`. It uses the `cyberneura-notary` Keychain profile (`NOTARY_PROFILE` overrides it). A failed build or notarization leaves the installed app intact. Running terminal sessions remain open; restart Astragal when ready.

On a new Mac, register credentials interactively with `xcrun notarytool store-credentials cyberneura-notary --team-id 2YN5TLNQ9J`. Use the notarization Apple ID and app-specific password stored in the 1Password `development/github-secrets-apple-signing/env` item. Never commit or log credential values.
