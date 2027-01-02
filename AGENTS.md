# Astragal

A lightweight terminal app for macOS. Tauri 2 (Rust) + xterm.js.

The user-facing description and the configuration reference are in `README.md`. Only things an
agent needs to know while working, and that are hard to read from the code, are written here.

## Language

This is a public repository, so **the README, UI strings, error messages and warnings are all written in English**
(as instructed in CYBERNEURA-DEV-656). **This AGENTS.md (= `CLAUDE.md`) is in English too.**
It is the development notes for agents, and developer documentation in the public repositories
is kept in English as well.

Code comments, test names and scripts are in English too (CYBERNEURA-DEV-1608 translated the last Japanese ones).
Japanese stays only where it is data: test inputs for CJK width, full-width text and the like.

## Layout

| Path | Role |
|---|---|
| `src-tauri/src/lib.rs` | pty sessions, window placement, tray, hotkeys |
| `src-tauri/src/config.rs` | Loading and merging `~/.config/astragal/config.yaml` |
| `src/terminal.ts` | Creating xterm and applying the theme, the inline image (imgcat / SIXEL) addon |
| `src/links.ts` | Detecting URLs and opening them with Cmd+click |
| `src-tauri/src/cli.rs` | Command-line arguments (`-e` / `--working-directory`), relaunching when started from a terminal, installing into `/usr/local/bin` |
| `src/tabs.ts` | Tab management, Cmd key bindings, Ctrl+Tab tab cycling, Cmd+Shift+[ / ] tab moves, Cmd+K clear |
| `src/ai.ts` / `src-tauri/src/ai.rs` | Cmd+I Ask AI (turns a request into a one-line shell command and pastes it at the prompt with a tool from Available AI Tools. Disabled by default) |
| `src-tauri/src/ai_tools.rs` | Settings' Available AI Tools: looks up whether the CLI tools exist (`settings_detect_tools`). The tool settings themselves are `ai_tools` in `config.rs` |
| `src/tab-summary.ts` / `src-tauri/src/tab_summary.rs` | Automatic generation of tab names and summaries (when to send and display / launching the provider and shaping the reply. Disabled by default) |
| `src/command-suggest.ts` / `src/command-suggest-state.ts` / `src-tauri/src/command_suggest.rs` | Down at an empty prompt suggests the next command (key handling and pasting / the pure checks / the prompt and reply parsing. Disabled by default) |
| `src/remote-drop.ts` / `src-tauri/src/remote_drop.rs` | Dropping files onto a tab running ssh to send them with scp (drop zone and confirmation dialog / interpreting the ssh argv and building scp arguments) |
| `src/command-marks.ts` / `src/notice.ts` / `src-tauri/src/copy_output.rs` | Moving between prompts and Copy Last Output (the rows of OSC 133 as xterm markers / the short message in the pane's corner / the menu items, which window they mean, and the clipboard) |
| `src/mouse-integration.ts` / `src/mouse-gate.ts` / `src-tauri/src/mouse_integration.rs` | Mouse integration ON / OFF (tab bar button, View menu, tray menu / the gatekeeper that stops xterm's mouse reports / app-wide state and menu check marks) |
| `src/pane-layout.ts` | Split panes: the grid size from the breakpoints and which session goes in which slot (pure; tested by `pnpm test:panes`). `tabs.ts` applies it to the DOM |
| `src/visible-renderers.ts` / `src/webgl.ts` | Drawing with WebGL: which terminals get it (pure; tested by `pnpm test:renderers`) / turning the xterm addon on and off for one terminal |
| `src/search.ts` / `src/search-long-lines.ts` | The Cmd+F search bar (xterm-addon-search). One per window; it searches the active tab / keeps the addon fast on lines that wrap over thousands of rows |
| `src-tauri/src/activity.rs` / `src-tauri/src/notify.rs` / `src-tauri/src/macos/notification.m` / `src/tab-marks.ts` | Finished commands and bells: finding them in the output / the OS notification / its macOS side / the dot on the tab (`pnpm test:marks`) |
| `src-tauri/src/start_dir.rs` | The directory a new tab starts in with `terminal.new_tab_directory: current` |
| `src/close-question.ts` / `src/close-confirm.ts` / `src-tauri/src/foreground.rs` | The question before closing a busy tab (what to ask, pure; tested by `pnpm test:close` / the dialog / the pty's foreground command) |
| `src/main.ts` / `src/small.ts` | Entry points for the main window / the popover |
| `src/about.ts` / `src/built.ts` / `src-tauri/src/about.rs` | The window opened from About in the tray menu. Shows the build time in local time below the version (`built_at` / `zone` from `app_info`; the line is formatted in `built.ts`) |
| `src/settings.ts` / `src/settings-fields.ts` / `src-tauri/src/settings.rs` | The Settings window (form, pure helpers / reading, writing and validating the settings file) |
| `src/licenses.ts` | The window opened from Third-Party Licenses in the tray menu (shows `THIRD-PARTY-NOTICES.txt`) |
| `src-tauri/src/update.rs` | Check for Updates… (tauri-plugin-updater, all in Rust). See "Updates" |
| `src-tauri/src/crash_log.rs` | Recording why the app crashed. Writes to `panic.log` from a panic hook, and on macOS installs the exception guard below |
| `src-tauri/src/objc_exception.rs` / `src-tauri/src/macos/exception_guard.m` | macOS: wraps `-sendEvent:` of NSApplication and NSWindow so that Objective-C exceptions thrown by AppKit during event handling do not crash the app |
| `resources/app-icons/` | Master icon artwork and `generate.py` / `inspect_icns.py` |

There are two resident windows: `main` (with tabs) and `small` (the popover that appears directly below
the menu bar icon). They behave differently, so do not fix only one of them and call it done. `about` / `licenses` / `settings` are created every time they are opened
and destroyed when closed.

## Showing the build time (src-tauri/build.rs)

The About window shows two lines, `Version N.N.N` and below it `(YYYY-mm-dd HH:MM <zone>)`, the build time in the
**local time zone of the machine showing it** (CYBERNEURA-DEV-1458; the format shared by all the desktop apps, with
cyberneura/flintkey as the reference). Releases are built by GitHub Actions in UTC, so the build machine's local
time must not be embedded.

- `build.rs` embeds `ASTRAGAL_BUILT_AT`, the build time in seconds since 1970 (UTC; `SOURCE_DATE_EPOCH` if set).
  Do not embed a formatted string: it could no longer be converted to local time. `about::built_at` reads it.
  On release builds a `rerun-if-changed` on a nonexistent path makes build.rs run every time (tauri-build only
  emits `rerun-if-changed` for the config files, so a build that changed only sources would keep a stale time).
  Development builds leave it out so that they are not recompiled every time; their time can be old.
- The zone abbreviation comes from Rust: `about::zone_abbreviation` calls `localtime_r` at the build time and reads
  `tm_zone` from the system's tzdata (`JST`, `PDT`, `+04` where the zone has no letters). **Do not switch it to
  `Intl`**: `Intl.DateTimeFormat(undefined, { timeZoneName: "short" })` depends on the display language, and an
  English-language Mac in Tokyo gets `GMT+9` from it.
- Windows has no abbreviations, so `zone` is `None` there and `builtLine` falls back to the WebView's `Intl` name
  (`GMT+9` unless the display language has an abbreviation).
- The date and time themselves are built in the page from `Date`'s local getters (`builtLine` in `src/built.ts`,
  tested by `pnpm test:about` with dates made from local values, since CI runs in UTC).

About in the macOS app menu also opens the same About window as the tray, not the standard panel (`APP_MENU_ABOUT_ID`).
The standard panel's version line is a single line "Version <ApplicationVersion> (<Version>)", and muda's `AboutMetadata` passes
`version` outside the parentheses (ApplicationVersion) and `short_version` inside them (Version).
There is no field for "build date on the line below the version", so do not go back to the standard panel.

## License notices for dependencies

`THIRD-PARTY-NOTICES.txt` is generated by `scripts/generate-third-party-notices.sh` (`pnpm notices`);
`lib.rs` embeds it with `include_str!` and shows it in Third-Party Licenses in the tray menu (the `licenses` window).
**When adding or upgrading dependencies, rerun it and commit the result** (`cargo test` fails if a direct
dependency is missing). The Rust side uses cargo-about, narrowed to the distribution targets
(mac / Windows) by `targets` in `src-tauri/about.toml`. cargo-about does not include the binary unless `--features cli` is passed.
The npm side covers only `dependencies` in `package.json` (devDependencies are not shipped).

## Settings window (CYBERNEURA-DEV-1297)

Opened from Settings… in the tray's right-click menu and in the macOS app menu (Cmd+,).
Like `about` / `licenses`, it is created each time it is opened and destroyed when closed. Flashcap's Preferences is the model.
Design invariants:

- **The GUI handles only the local file.** Do not pass the result of `config_override_command` (the merged values) to the
  webview, and do not write it to the file. The overridden keys are recorded by `config::load` at startup in
  `LoadedConfig.override_keys` (dot-separated leaves); the GUI makes them read-only, and
  `settings::build_document` copies back "the value that was in the file" for just those keys on save
  (it does not write them back whatever the GUI sends). The override keys are those from startup, so
  even if the command changes, the list stays the old one until restart
- **The values of API keys (`ai_tools.anthropic.api_key` / `ai_tools.openai.api_key`) are not passed to the webview.**
  The snapshot leaves them empty and returns only "whether it is in the file / whether it is overridden", and saving
  accepts `keep` / `set` / `clear`. Only text editing (`settings_read_text`) shows the file
  as is (it is read only when the user explicitly opens it)
- Unreadable files (YAML errors, unknown keys) are not written. `save` rereads the current file before
  writing and refuses if it cannot be read. It also confirms that what it writes can be read with the same `parse_config` used at startup
- Saving rewrites the YAML from the structure, dropping values equal to the defaults and nulls (comments are lost).
  A null in `hotkeys.*` (= disabled) would bring back the default hotkey if dropped, so it is written as an empty string.
  The window's `hide_on_blur` has different defaults for main and small, so the front end sends null when it equals the default
- Writes are serialized with `WRITE_LOCK` and renamed from a temporary file in the same directory. For a symlink,
  the canonicalized target is written. `<name>.bak` is created only when it does not exist (= before the first overwrite). The original permissions are carried over
- Font, theme and panes apply on save without a restart; everything else is read once at startup (`AppState.config`
  is immutable) and takes effect on restart (`settings_restart` = `AppHandle::restart`). The live part is
  `AppState.display` (`config::DisplayConfig`): after a save, `settings::live_display` builds it from the saved file,
  keeping the running value for keys `config_override_command` sets (the command is not rerun on save, since it can
  wait for 1Password), `get_config` serves it to windows created later, and `display-config-changed` goes to main and
  small (`applyDisplayConfig` in `tabs.ts`; it rewrites the shared `AppConfig` object, resets per-tab font zoom, and
  relayouts). `SaveOutcome.restart_needed` comes from `settings::needs_restart` (any other leaf that differs from the
  running config, ignoring overridden keys) or a changed `config_override_command`, so Restart Now only appears when it
  is needed. Both sanitize the saved config first, as startup does: Edit as Text skips the per-field validation, and
  comparing an unsanitized file with the sanitized running config would ask for a restart on every save.
  `needs_restart` walks the YAML trees instead of dotted paths, since env names and theme keys may contain dots.
  Windows created before a save resync from `get_config` right after subscribing, and a session that finishes
  starting after a save gets the current font and theme. Making the rest live would require re-registering the
  hotkeys and re-initialising each feature
- `settings_*` commands are restricted by `require_settings_window` to calls from the Settings window
- The override test run (`settings_test_override`) returns only the number of keys. Even when the merged result cannot be used,
  it does not show the serde message (which may contain values), only the key names. Execution failures are also turned by
  `override_failure` into fixed text + exit code (the original error contains the full command and the child's stderr, which may include values)
- **Anything that replaces the page or closes the window goes through `leaveCurrentPage`** (CYBERNEURA-DEV-1770), which
  asks about unsaved edits (`leavePage` in `unsaved-changes.ts`, pure). Revert is the exception: it is the discard itself.
  Closing uses `onCloseRequested`; Tauri then leaves the closing to the page, hence `core:window:allow-destroy` in the
  capability. Quit (⌘Q, tray, app menu) is left out on purpose: it has its own question, and it must not depend on this
  webview answering. Not verified on a real machine
- The confirmation dialog is our own `<dialog>`, not `window.confirm` (confirm does not work in some webviews)
- Global hotkeys (`hotkeyControl`): modifier toggles + key list, plus Record. **The screen must never show a hotkey
  other than the saved one.** `parseShortcut` returns `raw` for anything the toggles cannot show exactly (CmdOrCtrl,
  which is a different key per platform; empty tokens; two keys; keys global-hotkey cannot read; non-ASCII
  whitespace, which Rust and JS trim differently), and the field shows it as written until the user changes it.
  The list leaves out NumpadEqual / NumpadEnter: global-hotkey 0.8.0 registers them on Windows as E and the main
  Enter key. Record accepts every name global-hotkey parses (`OTHER_KEYS`). Record is a readonly `<input>`, not a
  button: WebKit does not focus a button on click. A rejected Record press restores the field's state and error
  from focus time without writing the draft
- A field with `usedWhen` (a predicate in `settings-fields.ts`) is greyed out while the other settings make Astragal
  ignore it: Ask AI's provider / model / effort need `ai.enabled` and a provider that reads them; a tool's model and
  API key need the tool turned on. A condition on a key that `config_override_command` overrides counts as met
  (the window does not see that value).
  The control sits in a `<fieldset>` that is disabled, which also disables the secret field's radios and buttons.
  The value stays in the draft and the file
- **Available AI Tools** (`ai_tools`): one place for each tool's on/off, CLI command, API key and default model. The
  features only pick a provider. Resolution is in `Config` (`tool_enabled` / `tool_command` / `tool_model` / `api_key`)
  and `tab_summary::provider_call`, which refuses a tool turned off and builds the `ProviderCall` every feature uses
  (model: feature → tool → feature default). Agent chat uses the same `command` and on/off
  (`agent_process::agent_start`), not the model
- The tool page looks the CLIs up when the form is drawn and 600 ms after a CLI command changes (`detectTools`, newer
  lookups win). `ai_tools::detect` looks up as the features start them: first `<shell> -lc` (`run_cli`; no `.zshrc`),
  then `-lic` (`pipe_command` of agent chat; not for fm, which agent chat does not start). Found only by the second →
  `interactive`: agent chat may pick it, the others may not. `command -v` writes to fd 3 and the shell's own output
  goes to /dev/null (dotfiles that print would otherwise be read as the path); the name is passed as `"$1"`. A miss
  writes a marker line, so an EOF without it (the shell failed or exited first) is `unknown`, not `missing`. fd 3 is
  read on a thread with the 10 s deadline, and the shell runs in its own process group that is killed afterwards:
  a daemon started by the dotfiles can keep fd 3 open after the shell exits. An alias or function (`command -v`
  prints no path; `exec "$@"` does not expand aliases) is `unknown`. Relative paths are refused: they resolve
  against a different directory at run time. On Windows only `.exe` counts. A `found` tool is not re-checked with
  `-lic`, so a `.zshrc` that removes its directory from `PATH` is not caught; editing `shell.command` does not
  re-run the lookup (it uses the shell Astragal started with). A descendant that moves to another session and keeps
  fd 3 open leaves the reader thread blocked (the result is still returned in time) `missing` greys out the checkbox and disables the option in the provider selects (the
  selected one stays enabled and gets a warning); `unknown` (timeout) greys out nothing, and neither does a command
  overridden by 1Password (the lookup sees only the file). API keys are not checked: the window cannot see the
  environment variables
- The Rust tests are unit tests in `settings.rs` (round trip, not writing back override keys, keep / set / clear for API keys,
  `.bak`, unreadable files, symlinks). The pure front-end helpers are tested by `pnpm test:settings`.
  **Not yet verified on a real machine** (as of 2026-11-17). This host has no GTK .so files and cargo test cannot link, so
  config.rs and settings.rs were extracted into a temporary crate and run there

## Moving between prompts and Copy Last Output (CYBERNEURA-DEV-1769)

`src/command-marks.ts` handles OSC 133 in **xterm's parser** and puts markers on the rows. `chat/context.ts` and
`activity.rs` parse the same sequences from the bytes and know nothing about rows; leave the three separate.

- "Previous" and "next" are counted from the row at the top of the view, so a prompt that is already visible
  below it is a stop too. At the ends nothing moves, and the key is still taken. Without any prompt, and in the alternate buffer, the key
  is not taken (Windows: Ctrl+Up reaches the program. macOS: xterm sends nothing for Cmd+arrow anyway)
- Erasing the screen (CSI J: Ctrl+L, `clear`) and Cmd+K dispose the markers there, and zsh does not print A again for
  the prompt it redraws. A handler of CSI J runs before xterm's and moves the prompt being shown and the start of the running output to
  the top of the screen. Clear through `CommandMarks.clear`, not `terminal.clear`
- Positions are characters into a whole line, not columns: reflow moves a marker with its row, but not a column
- zsh prints `%` and a row of spaces after output without a final newline, before D. Only the default bold, inverse
  `%` / `#` is left out of the copy; a PROMPT_EOL_MARK of the user's own is copied
- What a `precmd` hook of the user's own prints comes before D (ours is registered last), so it counts as output.
  Blank lines at the end are dropped for that reason
- Every marker is called for each line that leaves a full scrollback. Keep markers only for prompts and the last output
- `reset` (RIS) replaces xterm's buffer without disposing its markers, so they are dropped by hand
- The clipboard is written in Rust (arboard): the webview's Clipboard API needs a key press or click in the page, and a
  menu item is neither. The menus mean the terminal window that had the focus last (`track_focus`). macOS may have
  suspended its page, so a request that arrives late is dropped rather than replacing a newer clipboard
- `pnpm test:command-marks` runs the real xterm without a page. `tests/panes-harness.html` covers the keys
  (`window.copyFromMenu()` stands in for the menus). **Not yet verified on a real machine**: the menu items, the clipboard, and
  which window the tray menu means

## Key bindings

Cmd shortcuts are caught by bubbling on `document`. xterm does not pass keys with Cmd
to the pty, so that is enough.

**Ctrl shortcuts are a different story.** xterm sends Tab to the pty as a tab character whether or not
Ctrl is held (keyCode 9 in `xterm/src/common/input/Keyboard.ts`), so if you wait for Ctrl+Tab
by bubbling, shell completion runs first. xterm's listener is attached to the textarea,
so we catch it in the **capture** phase on `document` and go as far as `stopPropagation()`
(`handleCycleKeydown`). Any other Ctrl shortcut you add needs the same treatment.

Ctrl+Tab cycles in most-recently-used (MRU) order; while Ctrl is held the order is frozen and
only the display moves, and it is committed on Ctrl's keyup. When the window goes to the background the keyup
does not arrive, so it is also committed on `blur` (required, since the popover hides on blur).

Cmd+Shift+[ / ] is the same as iTerm2: "to the adjacent tab in display order". It moves in tab bar
order, not MRU, and wraps around to the opposite end at the edges. The check looks at `key` (the character
according to the layout) first, with `code` (the physical position based on the US layout) as a fallback. On the JIS layout
the key labelled "[" arrives as `code: "BracketRight"`, so preferring `code` would swap left and right. macOS sometimes
does not apply Shift to the character while Cmd is held, so both "[" and "{" are accepted.
`code` is consulted only when `key` could not identify a character (values that are not a single character,
such as `"Dead"` / `"Unidentified"`). Falling back to `code` when a character was obtained would misfire tab moves
on layouts that put a different character in that position (`BracketRight` on German is "+").
Option (`altKey`) is rejected only on the side that decides by `code`. Nordic layouts need
Option to type "[" / "]" (Option+8 / Option+9), so rejecting it on the side where `key` yields a character
would make those unreachable.

Cmd+F / Cmd+G / Cmd+K are not stolen by native menu accelerators (Tauri's default
menu has no Find or Clear items). If you assign these when adding menus,
the keys no longer reach the WebView and search and clear stop working.
Settings… in the app menu has Cmd+, (it is not used by the terminal key bindings.
If you start using it there, remove this accelerator).

Cmd+K (Ctrl+Shift+K on Windows) is `terminal.clear()` and sends nothing to the shell
(the same as iTerm2's Clear Buffer. Unlike Ctrl+L it also clears the scrollback). While the alternate
buffer (vim / less) is shown it does nothing — xterm's `clear()` clears the active buffer,
so only the full-screen app's drawing would disappear while its controls keep working. Clearing is neither a write
nor a cursor move, so the search addon's line cache and match count stay stale. `syncSearchAfterClear`
discards the line cache and the search-term cache (`clearDecorations()`) and recounts. If the search-term
cache remains, the addon skips recomputing all matches when the same term is searched again, and returns the stale count.

Esc in the search bar works only when the input field has focus. Esc on the terminal side is passed
straight to the pty for vim and the like.

`xterm-addon-search` 0.13 discards its line text cache only on cursor moves,
so when the prompt returns to the same position new output is not searchable. `createSearchAddon`
works around this by calling the private `_destroyLinesCache` on every write.

The scrollback is 10,000 rows (`terminal.ts`). Both renderers only draw the rows on screen, so it does not cost
drawing time. The addon is what limits it: it is quadratic in the rows of one wrapped line (a 4,000-row line took over
50 s to search in headless Chromium), so `speedUpLongLines` replaces its private `_findInLine` for plain searches in
the normal buffer (`pnpm test:search` compares the matches with the original addon). `HIGHLIGHT_LIMIT` stays far below the scrollback
because the cost of highlights is quadratic too. Recheck both when moving to `@xterm/addon-search`.

## Asking before a busy tab closes (CYBERNEURA-DEV-1663)

× and Cmd+W go through `requestCloseTab` in `tabs.ts`; `closeTab` disposes without asking and is what the shell's
exit uses. A new user action that closes a tab must call `requestCloseTab`.

- A command is running when the pty's foreground process group is not the shell's own (`foreground.rs`). A tab opened
  with `-e` always counts until it exits, since its shell usually replaces itself with the command. Not seen:
  background jobs, shell builtins such as `read`, a program started with `exec` (OSC 133 could tell, but would then
  ask at every prompt after `exec zsh`, which no longer emits it), and anything on Windows (ConPTY), where only the chat is checked
- `agentChatActivity` is what both the question and the shell's exit go by. On exit `chatKeepsTab` keeps the tab while the
  chat is answering, has queued messages or a draft (CYBERNEURA-DEV-1771), with one line in the terminal saying why. It
  applies with `confirm_close: false` too, since the chat was not what the user ended, and nothing closes the tab later: the
  answer that just arrived is what it was kept for. Anything else the chat holds only in the tab belongs in `ChatActivity`.
  With Follow on, queued messages wait (held) after the exit: there is no terminal directory to follow any more
- The dialog keeps the id of the tab it asks about, and `closeTab` dismisses it when that tab goes away
- It is a modal `<dialog>`, but keydown still bubbles to `document`, so the key handlers in `tabs.ts` return while
  `isCloseConfirmOpen()`. Cmd+W is still swallowed there, or it would reach Close Window in the app menu
- Focus is on the dialog and not on Close, so a space typed for the shell does not press it. Enter closes the tab
- **Not yet verified on a real machine**

## Directory of a new tab (CYBERNEURA-DEV-1664)

With `terminal.new_tab_directory: current` a tab starts in the directory of the tab it is opened from.

- The front end sends the source tab with every new tab (`sourceSession` in `tabs.ts`), chosen when the user asks, not when
  the creation queue gets to it. **Only Rust reads the setting and decides** (`source_directory` in `lib.rs`)
- `start_dir::resolve` goes by the cwd of the shell process (macOS `proc_pidinfo`, Linux `/proc`). The directory
  reported with OSC 7 is only taken when the shell or the tab's foreground process is really there. It then gives the path with
  its symbolic links (passed on in `PWD`), or the directory of a shell running inside the shell. A server's report during or after ssh
  fails this check, so ssh does not have to be recognized
- Windows has neither the API nor an integration: a report is used as it is, but only a drive path (`//server/share` would
  connect to the server)
- The directory must exist and be enterable, or the shell would not start at all
- A relative `shell.command`, or a relative entry in `PATH`, is looked up from the directory the shell starts in, so such a
  shell keeps starting in home (`found_from_anywhere`)
- A tab from the command line never looks at the source tab: `--working-directory` or the caller's directory decides

## Finished commands and bells (CYBERNEURA-DEV-1665)

- **Found in Rust, on the thread that reads the pty** (`activity.rs`), not in the front end. macOS suspends the page of a
  window that has been hidden for some minutes, and the popover is hidden most of the time. `TerminalContext` reads the same
  OSC 133 marks for the agent chat; the two are independent
- Every zsh tab gets the integration, in the popover too, whatever the settings (Copy Last Output needs it). `/etc/zshrc` of macOS runs while `ZDOTDIR`
  points at the integration's temporary directory and sets `HISTFILE` from it, so `.zshrc` moves it back; without that the
  history would be deleted with the tab. Not for `-e` tabs, so only their bells are noticed
- The dot: `tab-activity` goes to the front end, which marks the tab unless it is in the group on screen, and `render()` takes the
  mark off. The kinds turned off in the config are not sent
- The notification: only when the user is away (`user_is_away`: the window is hidden or minimized, or no window of Astragal has
  the focus). So a tab on screen is notified about too when another app is in front. Bells: at most one per 30 seconds and tab
- **The command and its output must not get into a notification.** The name is the one the tab got when it was
  opened (`set_tab_name`): the names of tab-summary.ts are made from the output. For a tab opened with `-e`, whose label is the
  command, it is the shell's name
- **The thread that reads the pty must never wait for the main thread** (`notify::Gate`), which is what asking a window
  anything does there. On Windows closing a tab makes the main thread wait for that thread to drain the output
- A shell on a server that prints OSC 133 ends the count of the ssh around it, so the end of that ssh is not noticed (its own
  commands are)
- tauri-plugin-notification is not used: it does not tell about clicks. macOS goes through `NSUserNotificationCenter`
  directly, Windows through the crate the plugin uses. The identifier has the PID, so that a notification of an earlier run does not
  open an unrelated tab. Development builds have no bundle / Start menu entry and show nothing
- Not checked on a real machine: the notification itself, the click, and whether macOS also sends a reopen event with the
  click (`NOTIFICATION_REOPEN_WINDOW` ignores one)

## Split panes (CYBERNEURA-DEV-1477)

`#terminals` is split into a grid of slots by `panes.column_breakpoints` / `row_breakpoints` (points, measured on
`#terminals`, so the chat pane is not counted). The user-facing rules are in "Split panes" in `README.md`. Design premises:

- **Session elements are never reparented.** Every `.terminal-container` stays a direct child of `#terminals` and is
  moved with `left / top / width / height` in % (`placeElement`). Moving an xterm element drops the textarea's focus
  (and an IME composition in progress). Background tabs are `display: none`, as before
- A slot is `row * 4 + col`, independent of the grid size. The selected tab group supplies the sessions in
  row order, from top left. Each group holds up to the pane count. Empty panes never draw sessions from
  other groups. When the pane count changes, tabs are regrouped in tab bar order and the focused tab
  stays selected. A grid shape change with the same capacity keeps the groups
- Tab dragging uses pointer events so native file drops can keep going through Tauri. The drag updates the
  order on release. Session elements stay in place in the DOM throughout
- `activeTabId` is the session in the focused slot, and is null when the focused pane is empty. Everything that
  followed "the active tab" (search, Ask AI, Down suggestions, chat, tab summary, scp drop) follows the focused pane
  through `render`, which runs the sync functions only when the active session changes (a resize must not cancel a
  suggestion). When the focus is on an empty pane, DOM focus goes to the `.pane` element itself; leaving it in the
  previous terminal's textarea would send keystrokes to a shell other than the framed one
- `.pane` elements are frames over the terminals (`z-index: 1`, `pointer-events: none` unless empty). The overlays are
  placed on the focused pane through `--pane-*` custom properties that `render` writes on `#terminals`
- A pane is activated by `pointerdown` as well as `focusin`: while xterm reports the mouse to the app the textarea may not
  get focus. Dropped files activate the pane under the pointer (`activatePaneAt`) so that an scp drop never goes to the ssh host
  of another pane. Tauri types the drop position as `PhysicalPosition`, but on macOS wry 0.55 passes
  `draggingLocation` in points unscaled (tauri-runtime-wry only wraps it), so only Windows (WebView2 client pixels)
  is divided by `devicePixelRatio`. Recheck this when upgrading wry
- The grid is recomputed by a `ResizeObserver` on `#terminals` (window size and the summary bar). A 0 size (hidden) is
  ignored, otherwise hiding would regroup all the tabs
- Cmd+Option+arrows are always taken on macOS (xterm does not send Cmd keys). Alt+arrows on Windows are taken only
  while split, so a single pane still sends them to the shell
- `tests/panes-harness.html` runs the real `tabs.ts` and xterm with mocked IPC (`pnpm exec vite --port 1430`, then
  open `/tests/panes-harness.html`; `setArea(w, h)` resizes the area, `applyDisplay(...)` sends what a Settings
  save sends; the first load right after starting vite can come before its dependency optimisation, so reload once).
  On 2026-12-05 growing to 2 x 2 and back, click / keyboard focus, background tabs, empty panes, Cmd+T and closing
  were checked there in Chrome.
  **Not yet verified on a real machine**

## Drawing with WebGL

Terminals are drawn with `xterm-addon-webgl` (0.16.0, the last version for the legacy `xterm` 5.x), with xterm's DOM
renderer as the fallback. Design premises:

- **Only the visible terminals and the 4 hidden most recently hold a WebGL context** (`VisibleRenderers`). A webview has
  16 at most, and past that the browser takes the oldest away, which can be the one on screen. Attaching on every tab
  switch instead took about 30 ms per switch in WKWebView (3 ms when kept)
- Detaching must call `loseContext()`: a context otherwise counts towards the 16 until garbage collection.
  `renderers.release` must run before `terminal.dispose()`: the addon puts the DOM renderer back while detaching, which
  throws on a disposed terminal
- The two renderers give different character widths: the DOM uses the font's own, WebGL whole device pixels, so it also
  changes between displays with different scales. Whatever changes the width must be followed by a fit: a renderer
  switch, and moving to another display (`watchPixelRatio`; the ResizeObserver does not notice it, and about 5 columns
  were cut off going from 1x to 2x). `roundCellWidth` makes WebGL round to the nearest pixel instead of down
- When the context is lost, the terminal goes back to the DOM at once, instead of after the addon's 3-second wait.
  It gets WebGL again when it is next shown or when the window becomes visible, not immediately, so a broken GPU cannot
  cause a loop
- WebGL is not used when it would run in software (`failIfMajorPerformanceCaveat`) or on WebKit before Safari 16, which
  draws the addon's output wrongly. The addon's own check for that looks for "Safari" in the user agent, which
  WKWebView does not have
- `webgl-fixes.ts` patches the addon's private renderer for drawing bugs of 0.16 (rows missing after a resize that keeps
  the number of cells, cursor misplaced or lost while scrolled back, old backgrounds left after switching to an empty
  alternate buffer). The reasons are in its comments. Recheck them when moving to `@xterm/*`
- `.xterm-rows` exists only with the DOM renderer. Read text from `terminal.buffer`, not from the DOM

## Mouse integration ON / OFF (CYBERNEURA-DEV-1262)

When OFF, clicks, drags and the wheel are not sent to the pty even if vim / tmux and the like request mouse reports,
and dragging selects a range. Design premises:

- **xterm 5 has no public API, so the private `_core.coreMouseService` is used** (`mouse-gate.ts`).
  An `activeProtocol` accessor is put on the instance to shadow the prototype's, and every request from the app
  (DECSET 9 / 1000 / 1002 / 1003, DECRST, reset) is remembered. While OFF they are not passed to xterm and it stays NONE;
  when switched back ON the remembered protocol is reinstated. Recheck this when moving to `@xterm/*`.
  If the shape differs from what is expected, `MouseGate.attach` returns null and warns, and mouse reports can no longer be turned off (the toggle then only
  stops the wheel and Option+click, described below)
- **Do not switch to passing the mode to xterm first and then resetting it to NONE in `onProtocolChange`.** xterm's own
  listener runs first and `SelectionService.disable()` clears the selection, so with apps that resend the mode, like tmux,
  the selection disappears in the middle of selecting while OFF (pointed out in Codex's review)
- Swallowing DECSET in a CSI handler was not adopted either. For sequences mixed with other modes, like
  `\x1b[?1049;1000h`, there is no way to drop only the mouse part and have the rest processed in the same place
- **While OFF, the wheel is swallowed in a buffer without scrollback** (`attachWheelGuard` in `mouse-gate.ts`).
  When nobody requests wheel reports, xterm turns the wheel into Up / Down keys in such a buffer (the alternate
  buffer; `!this.buffer.hasScrollback` in xterm's `Terminal.ts`). Holding the protocol at NONE makes that always the case,
  so tmux / vim that would have received wheel reports got arrow keys instead (shell history moved inside tmux).
  xterm 5.3 has no `attachCustomWheelEventHandler`, so a capture-phase, non-passive listener stops the event before xterm.
  It is on the terminal's **parent**: xterm listens on `.xterm` itself, which has padding and can be the event target.
  Calling capture listeners first at the target is the current DOM standard; older engines call them in registration
  order there (xterm's first). On the parent it runs first either way. It uses only the public API, so it
  works even when `MouseGate.attach` returns null (wheel reports an app requested in the normal buffer are then
  not stopped). In the normal buffer the wheel still scrolls the scrollback.
  ON is unchanged: programs that do not request the mouse (less, man) still get Up / Down from the wheel.
  Replace it with `attachCustomWheelEventHandler` when moving to `@xterm/*`
- **While OFF, Option+click does not move the cursor** (`applyAltClick` in `mouse-integration.ts` sets xterm's
  `altClickMovesCursor` to the ON / OFF state on every attached terminal). xterm implements that move by sending
  arrow keys to the pty: Left / Right, and Up / Down as well in a buffer without scrollback (the alternate buffer;
  `moveToCellSequence` in xterm's `MoveToCell.ts`), so inside tmux an Option+click on another row moved the shell
  history. xterm reads the option on every mouseup, so the toggle takes effect at once. It is a public option, so
  like the wheel guard it works even when `MouseGate.attach` returns null. ON restores `true`, xterm's default;
  if `startSession` ever sets this option, make ON restore that value instead. Option+drag (column selection) is unaffected
- There is one state for the whole app, held in memory by Rust (ON after restart). The button, the tray and the View menu
  all go through `mouse_integration::set`, which keeps the check marks in sync and emits `mouse-integration-changed`
  to all windows. main and small both have the tab bar button
- The ids of the tray and View items are separate (the menu event handler receives events from both, so
  with the same id a single click would toggle twice). The menus have no accelerators
- `pnpm test:mouse` is a unit test with a fake CoreMouseService and fake elements (the wheel guard: where and how it
  listens, which events it stops; not DOM propagation itself). With the real xterm 5.3, in headless
  Chromium (it crashes in open() unless web fonts are loaded), we wrote 1002 / 1006 / 1049;1003 and
  dragged, and confirmed that OFF selects, ON produces SGR mouse reports, and the selection survives the mode being resent while selecting with OFF (2026-11-13).
  The wheel was measured in Chrome with the real xterm 5.3 and synthetic `WheelEvent`s (2026-11-30): in the alternate buffer
  OFF sends nothing (on the screen and on the padding) where it sent `ESC [ B` without the guard, ON sends SGR wheel reports
  or Up / Down as before, and OFF in the normal buffer scrolls the scrollback. Wait for a frame after `open()` before
  dispatching: until the viewport has measured the row height, a pixel-mode wheel divides by 0. The first one counts as
  Infinity lines (the key-conversion loop then never ends) and leaves `_wheelPartialScroll` NaN, after which every
  pixel-mode wheel sends nothing and the bug looks fixed. The wheel was then confirmed on a real machine
  (macOS, v1.4.2). Option+click was measured the same way in Chrome (2026-11-30): with the option `true` a click
  sends `ESC [ D` in the normal buffer and `ESC [ A` / `ESC [ B` (`ESC O A` with DECCKM) in the alternate buffer,
  and with `false` it sends nothing; not checked on a real machine

## Inline images (CYBERNEURA-DEV-976)

`xterm-addon-image` (0.5.0, the last version for the legacy `xterm` 5.x) draws iTerm2's Inline Image
Protocol (OSC 1337, emitted by imgcat) and SIXEL. This repository uses the unscoped
`xterm` / `xterm-addon-*` throughout, so `@xterm/addon-image` cannot be used (it requires the `Terminal`
from a different package). Switch it over together when migrating to `@xterm/*` in one go.

- The addon draws images on its own canvas overlaid on `.xterm-screen`, so it works with both the WebGL and the
  DOM renderer. It wraps xterm's `setRenderer` and puts its canvas back on top after the renderer changes
- `keepImageTiles` (`image-tiles.ts`, tested by `pnpm test:renderers`) patches the addon's private renderer: after the
  character width changes (renderer, display or font size) it could count one column too many and scramble every row of
  an image but the first
- **If `size=` does not match the actual byte count, the image is silently dropped** (the addon's base64 decoder
  decides by the declared size). imgcat sends the `wc -c` value, so it matches. Take care when trying it by hand
- The pty delivers 4096 bytes at a time (the reader thread in `lib.rs`), but xterm's parser assembles OSC across
  chunks, so the split is not a problem
- `storageLimit` is per tab. The addon keeps images as RGBA, so the default 128 MB is lowered to
  64 MB (`createImageAddon`)
- There is no real machine, but loading a harness of just `Terminal` + `ImageAddon` into the remote Chrome lets you
  measure everything up to drawing (on 2026-10-08 PNG over IIP and SIXEL were confirmed. That a mismatched size makes it drop
  was confirmed the same way)

## Drop to send with scp (CYBERNEURA-DEV-1177)

Only when the leader of the foreground process group of the active tab's pty is `ssh`, dropped
files are sent to that host with scp. Design premises:

- **Only Rust decides whether it is ssh and what the destination is.** It reads the argv of the PID from
  `MasterPty::process_group_leader` (tcgetpgrp) — via `sysctl(KERN_PROCARGS2)` on macOS and `/proc/<pid>/cmdline` on Linux — and
  `remote_drop::parse_ssh_argv` interprets it with the same getopt rules as ssh.c (it also rereads options after the
  destination, so `ssh host -p 2222` works). The front end passes only the tab id and the `key` from when the confirmation dialog was shown
  (`SshTarget::identity` = PID + the options to pass to scp + host). It is reread and compared right before sending, and if
  ssh exited or reconnected during the confirmation, the send is refused. The display `label` is not used for comparison (it does not reflect differences in `-o HostName` or `-F`)
- Only options that affect the connection are copied to scp. **Do not break ssh's precedence.** ssh fills user / port
  "only if not yet decided" (for `-l` / `-p` / `-o User` / `-o Port` / the value inside the destination, the first one wins), so
  they are all turned into `-o User=` / `-o Port=` and passed in argv order, letting the inner ssh choose (scp's `-P` is not used).
  `-S/-b/-B/-m/-I/-P` are overwritten later by ssh (last one wins), so only the last value is turned into `-o` and placed first.
  `-c/-F/-i/-J/-o` are passed as is. A relative `-F` is read relative to ssh's working directory, so it is excluded. Forwardings (`-L/-R/-D/-w`) are dropped. `-o RemoteCommand` / `RequestTTY` and the like are
  incompatible with scp and dropped. Launches that include `-G/-V/-Q/-O/-W/-f` (not interactive connections) and launches with unknown
  options are excluded. ssh through tmux / mosh / autossh does not qualify, since the foreground process is not ssh
- scp is launched with `-o BatchMode=yes` and with stdin closed. scp launched from the GUI has no terminal,
  so if it is asked for a password there is no way to answer (it stays stuck). Sending works only to destinations connected via keys, an agent or ssh's
  ControlMaster. The agent socket inherits `SSH_AUTH_SOCK` from the environment of the ssh process
  (if the shell rc points it at 1Password or similar, it differs from the app's environment)
- The destination is decided in the confirmation dialog (default `~` = home). A `/` is appended to the directory name, so
  specifying a nonexistent directory fails rather than creating a file with that name. If directories are included, `-r` is used.
  Sources are placed after `--` (dropped paths are absolute, so they are not treated as remote even if they contain `:`)
- ssh's cwd is not looked at. If ssh was given a relative path for `-i`, scp may not find the key (the destination does not change)
- Windows is out of scope (the ConPTY foreground process cannot be obtained. `remote_drop_target` is always `None`)
- macOS's `process_args` (sysctl) cannot be tested in this repository's Linux environment. `parse_procargs2` is
  made a pure function and tested. The look of the drag was checked with a harness that mocks the Tauri API in the remote
  Chrome (2026-10-30). Not yet checked on a real machine

## Command line (`astragal -e`)

`/usr/local/bin/astragal` is a symbolic link to the binary inside the .app (created by
Install 'astragal' Command in PATH in the tray menu). Design premises:

- **When launched directly from a terminal, relaunch with `open -n -a`** (`relaunch_from_terminal`).
  If it became the main instance as is when not yet running, it would remain a child of the terminal and die from
  SIGHUP when the tab is closed. The check is "the parent is not launchd (pid 1)" and "running inside the .app". Dev runs
  (`pnpm tauri dev`) are outside the bundle and are not relaunched
- The cwd of the relaunched process is `/`, so the starting location for `-e` is passed explicitly with
  `--working-directory=`. If already running, the relaunched process sends its argv to the main instance over the single-instance
  Unix socket and exits (the cwd is sent too, but it is `/` and cannot be used)
- The main instance queues tab-open requests in `AppState.launch_requests`, and main's front end passes the id to
  `create_terminal` to take them out. So that nothing is missed even before the front end starts, they are picked up from both the event
  (`launch-requested`) and `pending_launches`, and duplicates are removed on the front-end side.
  The event is sent before `present_window` (if sent after, the `window-shown` refill adds an empty tab)
- `-e` takes all remaining arguments, like xterm / Ghostty. iTerm2 has no equivalent CLI
- **On Windows, single-instance sends argv joined and split on `|`** (`platform_impl/windows.rs` in plugin 2.4.3).
  An `-e` containing a pipe would be split, so if an argument contains `|`, it wraps it in
  `--exec-base64=`, relaunches itself and then sends it (`forward_without_pipes`).
  Only the command is wrapped, so if a `|` remains in the working directory, it continues as is without
  relaunching (otherwise the relaunched process would find `|` too, and the relaunching would never end).
  On Windows `-e` does not take multiple arguments after it because cmd and PowerShell have different quoting rules
- The `--minimized` / `--help` checks also go through `cli::parse`. Searching the whole argv would react to the
  arguments of the `-e` command
- **The Windows release build uses the GUI subsystem** (`windows_subsystem` in `main.rs`), so
  stderr / stdout go nowhere. CLI output shown to users (`--help`, argument errors) is
  shown in a dialog after starting (`report_cli_help` / `report_cli_error`)
- When trying it on a real machine, quit the installed Astragal first. The single-instance socket
  (`/tmp/com_cyberneura_astragal_si.sock`) is determined only by the identifier, so the arguments of your build would be
  sent to the installed version

## Ask AI (CYBERNEURA-DEV-898)

The equivalent of Warp's natural-language command input. Design invariants:

- **Disabled by default** (`ai.enabled: false`). It sends text outside, so it is a switch, as instructed
  by the requester. When disabled the bar is not even created and Cmd+I does nothing
- **It does not execute.** The reply is first shown in the bar, and a second Enter only does `terminal.paste()`.
  No Enter is sent to the pty. The display step is there because there is no way to confirm that the paste target is a shell prompt
  (we can only tell whether the alternate buffer is active).
  Replies containing newlines or control characters are rejected by `parse_reply` in `ai.rs` (a newline is the same as Enter in a pty).
  Nothing is typed while the alternate buffer (vim etc.) is shown either
- **Only the request text, the OS name, the shell name and the text selected when the bar was opened are sent.** The scrollback is not
  sent silently. When the selection is sent, it is shown in the bar
- The target tab and the selection are fixed when the bar opens, and the bar closes if the tab changes (`syncAiWithActiveTab`).
  This prevents sending another tab's selection or pasting into a tab that is not visible
- The API key lives only on the Rust side; `FrontendConfig` receives only `ai_enabled`.
  The Debug impls of `ApiToolConfig` and `ProviderCall` mask the key
- HTTP uses reqwest (0.13, already pulled in by tauri) with `native-tls`. The default rustls
  pulls in aws-lc-rs, which needs cmake / nasm for the Windows build, so it was avoided
- The default model is `claude-opus-5` + `effort: low`. When changing models, models that do not accept effort, such as
  Haiku 4.5, need `effort: ""` (sending it returns 400)
- **Providers other than `anthropic`** (`ai.provider`: claude-code / codex / fm / openai) go through
  `tab_summary::ask_with`, so the CLIs keep the tab-summary invariants: all tools off, sandbox required, an empty
  temporary directory, user settings not read. The user's skills are therefore not loaded: skills need
  tools (Claude's Skill / Read, Codex's shell), and with tools the model could run commands itself, which breaks
  "it does not execute". The command, key and on/off come from Available AI Tools (`tab_summary::provider_call`)
- `ai.model` is empty by default and resolved per provider: the tool's `model`, then `ai::default_model`
  (`claude-opus-5` for anthropic, `tab_summary::default_model` for the rest). A fixed default would hand a Claude model
  name to Codex after switching providers
- Ask AI's CLI launches are not serialized (`ask_with(…, None)`). The shared `CLI_LOCK` would make the bar wait for a
  background tab summary, and any lock would make a resend after Esc wait for the cancelled request (each up to 120 seconds;
  the front end only stops showing a cancelled reply, the Rust side keeps running)
- With `fm`, request + selection over 2,000 characters is refused before sending (`fits_provider`)
- OpenCode is not a provider. `opencode run` has no OS sandbox, and the ACP support in `beckwell-ai-chat` is a chat
  engine whose tools are approved in the UI, which does not fit a one-shot call with every tool off

## Agent chat (main's right pane)

`src/chat/pane.ts` owns the UI and the per-tab conversations. The stream-json / app-server engine and Markdown
rendering come from the shared engine `vendor/beckwell-ai-chat` (git submodule, `cyberneura/beckwell-ai-chat`,
also used by Beckwell, Kayoiji and Queryfolio); `src/chat/agents.ts` picks the protocol and names the Codex client.
Run `git submodule update --init` after cloning. Change the engine in its own repository, push it first, then bump
the submodule here. How Astragal uses it is in `docs/beckwell-chat.md`. Rust's `agent_process.rs` relays the child process and JSON lines,
and `chat_window.rs` widens and restores the window. It is not created in small.

- `#terminal-pane` on the left of `#workspace` holds the tab bar, summary and terminal, and the chat on the right
  uses the window from its top edge. The chat header is a compact 3 lines: provider / path / context
- The chat has a width in points (`--chat-width`, `src/chat/resizer.ts`), not a ratio. `set_chat_open(open, width)`
  widens the window by that width on open (up to the screen) and, on close, narrows it by exactly what the open
  added (kept in `ChatWindowState`; 0 when opened maximized), not below 480 (tauri.conf.json `minWidth`). Narrowing by
  the chat's width at close time instead drifts: CSS can shrink the chat below the requested width, and a drag changes
  it. So opening keeps the terminal width (except at the screen edge), and closing restores the window Dragging `.chat-resizer` only moves the border inside
  the window and saves the width in `localStorage` (`astragal.chat.width`); the first open uses half the terminal width,
  the old 2:1 ratio
- Follow is OFF by default per tab. With Codex's `turn/start.cwd`, the local OSC 7 cwd is passed on the next send,
  and the thread is kept. It is not changed while running. When OFF, the cwd being shown is fixed.
  A remote OSC 7 resets the cwd to unknown, and if it is unknown while following, sending is stopped.
  Claude does not support changing the cwd while running, so the switch is disabled

- `agent_chat` is enabled by default, but just opening it does not send terminal output. On every send
  `TerminalContext.snapshot` picks the last N completed turns, and then whole turns are excluded by the blacklist.
  Excluded turns are not backfilled with older turns. The blacklist in the settings is only additions
- `shell_integration.rs` passes a temporary ZDOTDIR to the interactive zsh, which reads the user's dotfiles
  and then emits OSC 133 A/C/D and the OSC 7 cwd. The original dotfiles are not edited.
  In shells whose boundaries are unknown, history is not guessed and sent. `-e` is out of scope
- Raw output is read across split UTF-8 / OSC boundaries. Incomplete turns and turns exceeding 131,072 UTF-16 code units
  are not sent. At most 20 turns are kept. This is a limit on what Astragal attaches, not a sandbox
  for the agent's own independent file access
- Writing back takes exactly one `astragal-terminal` code block in the final reply, single-line only.
  Only `result.finalText` is used. For Claude it comes from the result body; for Codex from the last completed answer
  (excluding commentary / partial_answer, and invalidated by subsequent tool / reasoning).
  No Enter is sent. The tab at send time, the input revision, the normal buffer, an empty prompt and the visible
  pane are all checked. Nothing is written back from an interrupted reply
- Manual input is done from the icon on each code block of a completed answer. Unlike automatic writing back, it
  does not require the input revision or an empty prompt. It pastes into the normal buffer of the same visible tab and
  adds no Enter. Blocks containing newlines or tabs are allowed only when bracketed paste is enabled
- Do not loosen the CLI's approval policy. Approvals and questions are shown in the UI via Beckwell's protocol. Rebuilding a
  conversation changes the process ID, and even asynchronous callbacks from an old process must not modify state
  (check the generation after an await as well). The decision for an approval or question is set on the UI side before sending.
  The protocol only puts it back to pending on send failure, so the UI side must prevent double sends
- Closing the pane leaves the process running. It is terminated by closing the tab, New chat, quitting the app, or
  reinitializing the front end. After SIGTERM it proceeds to a time-limited SIGKILL
- Text sent while a reply is in progress (`busy`, or while starting) is queued in `Conversation.queue` (`src/chat/queue.ts`, a port of Beckwell's
  `src/lib/chat/queue.ts`) and listed above the input field. Until sent it can be edited in a textarea; ↑ joins it with the one above
  with a blank line in between, and × removes it. From the host's `setBusy(false)` / `setReady(true)`, `pump` runs via `setTimeout(0)`, and
  if `canDispatch` passes, exactly one item from the head is handed to `dispatch` (the same processing as sending directly). It is not a microtask because
  Claude calls `setBusy(false)` before pushing the result (with a microtask, the next send would rewrite `revision` before
  `complete` (writing back), and the previous turn's command could be pasted). The protocol reports write failures and Codex's
  rejection of `turn/start` not as a reject of `send()` but as "returning to idle without emitting a result", so `dispatch` sets
  `inFlight`, the result push clears it, and if it still remains in the macrotask after idle it is treated as a turn that
  never started. The queue is put on hold, and an item is returned to the queue only when the agent has not accepted it (`turnStarted` has not arrived)
  (a turn that ended with a Codex error notification after being accepted may already have run the command, and resending it on Resume would run it twice).
  `turnStarted` is a host callback added to the Beckwell copy (for Claude, a successful write to stdin; for Codex, the
  `turn/start` response). This holds for text sent directly from the input field too, and when the agent process exits
  (`agent_exit`) or is replaced (`restart`) before accepting it (CYBERNEURA-DEV-1777). It goes to the queue, not back to the input field, where the user
  may already be typing the next message. The terminal sharing scope is taken at the moment it is actually sent.
  Stop (`interrupt`) and New chat / restart (`restart`; recovery after Codex's Stop also goes through here) set `queueHeld`,
  which is cleared by Resume or a direct send from the input field. It is also cleared when queuing onto an empty queue. While items remain (and it is not on hold),
  direct sends are not sent but appended to the end (so they do not overtake earlier instructions). If an item could not be sent (e.g. the cwd is unknown with Follow), it is put back at the head and the queue is put on hold
  (it is not resent in a loop). Queue rows are reused per id and moved only when their position differs (so an edited textarea
  does not lose focus). The queue is screen state only and disappears when the tab is closed
- Log auto-scrolling is "stop when the user scrolls up, resume when back at the bottom (within 32px)" (`src/chat/scroll.ts`,
  a port of Beckwell's `src/lib/chat/scroll.ts` (CYBERNEURA-DEV-1116); CYBERNEURA-DEV-1308). Previously every render decided
  "scroll to the end if within 64px of the bottom", and during streaming a single wheel movement stayed within that range,
  so the next render pulled it back to the end and you could not scroll up. The position is recorded on every scroll event, and the position right after
  scrolling to the end is recorded as well (to catch upward movement in the same frame). Switching conversations and your own sends restore following
- Thinking items do not show their body; only while thinking (`streaming` and `busy`) do they show ✦ and a "Thinking…" that waves
  one character at a time, and the whole row is hidden when done (the same behaviour as Beckwell's activity row; CYBERNEURA-DEV-1308). Redrawing on every body
  delta would restart the animation from the beginning, so the signature of a thinking row is only its display state. `busy` is part of the condition
  so that the display does not linger for a stream that ended without being closed (the process exiting). It is further limited to items after the last user
  message (so that an unclosed thinking from the previous turn is not shown again when the next send returns to busy)
- `pnpm test:chat` tests the sharing scope and writing back. `tests/agent-smoke.mjs` is an optional test that sends only a synthetic
  connectivity check to the real CLI. It needs network access and access to the usual credentials

## Tab names and summaries (CYBERNEURA-DEV-1197)

The last 120 lines of a tab that had output are passed to an LLM, which produces a tab name (10 full-width / 20 half-width characters) and a 1–2 sentence
summary. Design premises:

- **Disabled by default** (`tab_summary.enabled: false`). Unlike Ask AI it sends the screen contents themselves, so
  the README describes the scope of what is sent. The webview receives only `enabled` / `display` / `interval_seconds`;
  the provider and API key stay on the Rust side
- **CLI providers are launched with all tools turned off.** Terminal output is arbitrary text, and
  injections like "read this file" can be written into it. Claude Code gets `--tools "" --strict-mcp-config
  --setting-sources ""` (user-configured hooks do not run either), and Codex gets `--disable shell_tool /
  unified_exec / code_mode_host / view_image / image_generation / apps / plugins / remote_plugin /
  browser_use / in_app_browser / computer_use / multi_agent` and `-c web_search=disabled`,
  plus `--ignore-user-config` (`mcp_servers` in `~/.codex/config.toml` is not removed by `--disable`).
  Files can be read even in the read-only sandbox, so do not rely on the sandbox alone.
  On 2026-11-05 on Linux we confirmed that codex with tools turned off cannot run a shell (without turning them off it goes to run one), and that
  claude-code ignores "print ~/.ssh/id_rsa" mixed into the output. `view_image` (reads a file when given an image path) and
  `code_mode_host` (JS via `functions.exec`) were initially forgotten (found in the Codex review of CYBERNEURA-DEV-1198).
  The model's self-report of "available tools" cannot be trusted, so when checking, actually have it read a file.
  If given an unknown feature name, codex refuses to start with `Unknown feature flag` (the summary just fails; it does not fall toward looser settings)
- **Claude Code / Codex summaries require the sandbox.** Codex gets `--sandbox read-only`, and
  Claude Code gets `sandbox.enabled: true` / `failIfUnavailable: true` /
  `allowUnsandboxedCommands: false` via `--settings`. Continuing when unavailable or retrying outside the sandbox is not allowed.
  Claude Code needs a version that supports these settings and an environment that supports the sandbox (native Windows is out of scope).
  Tools remain disabled as well.
- All text is passed via stdin (arguments are visible in `ps`). The working directory is a fresh empty temporary
  directory per generation (so the project's CLAUDE.md / AGENTS.md are not picked up). Codex's reply is read from the `-o` file
- `claude` / `codex` are written in node, so node cannot be found on the GUI's minimal PATH (asdf / nvm).
  If `shell.command` is zsh / bash / ksh, they are launched through a login shell with `exec "$@"` (the command name and
  arguments are not interpreted by the shell). fish and others are launched directly
- Name width and duplicates are normalized in Rust (`clean_title` / `make_unique`). Models exceed the limit even when told not to.
  Width is approximated with the main East Asian Wide ranges without adding unicode-width (`char_width`)
- When to send is decided by the front end (`tab-summary.ts`): once output (`onWriteParsed`) has stopped for 5 seconds, at most once per
  `interval_seconds` (default 120, minimum 15) per tab, one at a time per window (CLI launches across main and small
  are limited to one by Rust's `CLI_LOCK`). If output resumes after entering the wait queue, it is removed from the queue and
  waits again. The same text as last time is not sent (on failure it is not remembered and is resent after the next output).
  It reads the normal buffer (even while vim etc. is shown, it reads what was typed in the shell before that)
- The summary is always shown by our own speech-bubble tooltip on hover (`display: bar` adds the bar as well) (`src/tab-tooltip.ts`, placement in
  `src/tab-tooltip-position.ts`, tested by `pnpm test:tooltip`; CYBERNEURA-DEV-1467), not the `title` attribute.
  Tab buttons must not get a `title` as well (both would show). The bubble is one fixed element on `<body>` (the tab bar's
  `overflow-x: auto` would clip it), appears 400 ms after hovering, and closing a tab must call `detachTabTooltip`
  (a removed element gets no mouseleave). Without a summary it shows the full `-e` command, as the old `title` did.
  Checked in remote Chrome with a harness; not yet on a real machine
- The summary row (`display: bar`) is always present whether or not there is a summary. Adding and removing it would shift the terminal's row count
- On failure the name is not changed, and the reason is shown in the summary area (so you notice a missing CLI or not being logged in)
- **Not yet verified on a real machine.** For Rust, unit tests were run in an extracted crate, along with an integration check that
  actually called this host's claude / codex. The fm and API providers have not been called

## Next-command suggestions (CYBERNEURA-DEV-1393)

Down at an empty shell prompt sends the recent completed turns to a provider and pastes the one-line reply
(`command_suggest`, off by default). Design premises:

- **Down is taken only when `TerminalContext.atPrompt && !dirty`** (OSC 133 A seen and nothing typed since;
  `canSuggest`). That needs `shell_integration.rs`, so in practice only zsh. After typing or Up
  (`dirty`), Down goes to the shell as history navigation; it is also left alone in the alternate buffer.
  It is caught in the capture phase on `document`, only when the target is the active session's textarea
  (not the search bar, Ask AI or the chat input), and not while composing with an IME (`compositionstart` / keyCode 229).
  It is initialized from `main.ts` only (the popover has no suggestions).
  A line put into zsh's editor by `print -z` / `zle-line-init` is not seen (no xterm input), so it looks empty
- **It never executes.** The reply is pasted with `terminal.paste()` and no Enter. `parse_reply` in `command_suggest.rs`
  rejects multi-line replies and control characters (a newline is Enter in a pty). It is pasted only if the same tab
  is still active, still at the prompt, the `revision` is unchanged, the terminal textarea has focus and no IME
  composition is in progress (`canPaste`); otherwise it is dropped silently. Switching tabs cancels the request
  (`cancelCommandSuggest` from `activateTab`), so coming back does not paste the old reply
- **What is sent is `TerminalContext.snapshot(context_turns, agent_chat.blacklist)`** (whole turns with
  secret-looking words are excluded, as for agent chat), the OSC 7 cwd, and the OS / shell names.
  The cwd goes into the data (`<terminal>`), not the instructions, on one line. Rust trims each turn to 2,000
  characters keeping the first line (the command) and the tail, and the total to 8,000 (2,000 for fm); the newest
  turn always fits
- **Providers reuse `tab_summary::ask`** (extracted from `tab_summary::generate`): the CLIs run with all tools off,
  in an empty temporary directory, sandbox required, one at a time via `CLI_LOCK`. The provider's command, key and
  default model come from Available AI Tools (`tab_summary::provider_call`)
- The webview receives only `enabled` / `context_turns`
- `pnpm test:command-suggest` tests the two checks. **Not yet verified on a real machine**; the providers were not called
  from this feature (the same launcher as tab summaries)

## Commands

```shell
pnpm install
pnpm tauri dev
pnpm tauri build      # src-tauri/target/release/bundle/macos/Astragal.app

cd src-tauri && cargo test
cd src-tauri && cargo clippy --all-targets
pnpm exec tsc --noEmit
```

Checking the Windows target (`--target x86_64-pc-windows-msvc`) does not work on a mac without `llvm-rc`, because tauri-winres
requires it. Check it in the PR CI (the test job in `release.yml`, windows-latest).

## Version and release

The source of truth for the version is just two files, `src-tauri/tauri.conf.json` and `package.json`
(the same ones `scripts/release.sh` touches). The version in `Cargo.toml` is not referenced by the code,
so do not bump it. When the version is changed and lands on main, `release.yml` builds, signs and notarizes it and
publishes a GitHub Release, so **if a PR includes a version bump, merging it becomes a release**.
The procedure is in "Release" in `README.md`.

## Updates (src-tauri/src/update.rs)

Check for Updates… sits in the tray menu after About and Third-Party Licenses (macOS and Windows), and in the macOS
app menu after About and Third-Party Licenses. It is the only check: there is no automatic one. Everything runs in Rust,
so the webview has no updater permission and there is no npm package for it.

- Both menu items are kept in step (`UpdateMenu`): the label shows `Checking for Updates…`, `Downloading Update… NN%`
  and `Installing Update…`, and both stay disabled while a run is going and until its result dialog is closed. An
  `AtomicBool` stops a second run from clicks queued before the items were disabled. Both items share one id, and only
  the tray's `on_menu_event` handles it: that handler gets every menu event of the app, the app menu's included.
- Menu labels are queued to the main thread without waiting (`update::show`). `set_text` from another thread waits for
  the main thread, and while the tray menu is open `popup_tray_menu` holds the event loop's callback, so the download
  would stop until the menu closed.
- The check times out after 30 s and the download after 15 min (the plugin has no timeout of its own, and a stalled
  connection would leave the items disabled).
- Every dialog (up to date / "Install and Restart" or "Later" / error) is a sheet on main, the same way as the ⌘Q
  question: main is shown with `present_window` on the main thread *before* the dialog is made, and
  `follow_main_in_dock` runs again after it closes. `hide_on_blur` does not hide a window with a sheet.
- Nothing is downloaded or installed without "Install and Restart". The question says that every terminal session ends.
- Restart on macOS: `AppHandle::restart()` would start the app with its launch arguments, so a command given with `-e`
  would run again and a launch at login (`--minimized`) would come back hidden. Instead the bundle path is noted,
  the app exits through the event loop (agents stopped), and `RunEvent::Exit` releases the single-instance socket
  (the plugin would keep it until after that handler) and starts the bundle again with `open -n -a` and no arguments
  (`update::relaunch_after_exit`). A dev run outside a bundle
  refuses to install (the plugin would treat the executable's folder as the app and replace it).
- Windows: the plugin starts the NSIS installer and calls `process::exit` itself, so `on_before_exit` stops the agents.
  The installer starts Astragal again with the launch arguments (the plugin does not let them be replaced); when they
  carry a command (`-e`), `restart_after_install(false)` leaves it closed instead of running the command again, and the
  question offers "Install and Quit" instead of "Install and Restart".
- `tauri-plugin-updater` must stay at 2.13.2 or later: before that, a failed install on macOS could delete the installed
  app (the second rename had no rollback). It uses native TLS like `reqwest` in `Cargo.toml` (no rustls / ring) and no
  `zip` feature (only for the old zipped update format).

Release side (`.github/workflows/release.yml`):

- `plugins.updater` in `tauri.conf.json` holds the public key and the endpoint
  `releases/latest/download/latest.json`. The private key and its password are the `TAURI_SIGNING_PRIVATE_KEY` /
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` secrets (kept in 1Password). **Losing the private key, or replacing the key pair
  after a release, means installed apps can no longer be updated**: they verify against the public key built into them.
- Only release builds make the signed update files: `src-tauri/tauri.release.conf.json` (passed with `--config`) turns
  on `bundle.createUpdaterArtifacts`. It stays out of `tauri.conf.json` because the bundler then requires the private
  key, and local builds would fail. macOS builds `--bundles app,dmg` (the update file `Astragal.app.tar.gz` comes from
  the app bundle) and uploads it as `Astragal_<version>_universal.app.tar.gz` with its `.sig`; on Windows tauri-action
  uploads the `-setup.exe` and its `.sig` (`includeUpdaterJson: false`).
- The build job checks both secrets first, and refuses to upload when the draft's release id is no longer a draft (a
  re-run of an old failed job keeps that id after the Release was published).
- The publish job downloads both update files and `.sig`s from the draft and `scripts/make-latest-json.sh` verifies
  each signature against `plugins.updater.pubkey` before writing `latest.json` (a pubkey that does not match the
  private key is only a warning in the build).
- `requireSignedVersion` makes the app refuse a signature whose trusted comment has no `version:` (latest.json is not
  signed, so an older signed build could otherwise be offered as a newer version), and `make-latest-json.sh` refuses
  one too; the tauri-cli bundler writes it from 2.11.5 on, so `@tauri-apps/cli` must not go below that.
- Publishing marks the Release Latest only when no newer version is Latest already, since Check for Updates follows
  `releases/latest`.
- Users of a version without Check for Updates have to update by hand once (dmg / installer, or `brew upgrade --cask
  astragal`).

## winget

Submission is manual: after a release is published, `pnpm winget:submit [version]` (`scripts/winget-submit.sh`)
runs Komac's `update` on the local machine and opens a PR to microsoft/winget-pkgs. How it works and the initial
registration procedure are in `docs/winget.md`. Premises that matter when changing it:

- **Do not move it back into CI.** Opening a PR on microsoft/winget-pkgs (a repository we do not own) needs a classic PAT:
  fine-grained tokens cannot do it (Komac's README, russellbanks/Komac#310; wingetcreate has the same requirement), and
  the cyberneura org rejects classic PATs (`` `cyberneura` forbids access via a personal access token (classic) ``).
  The script passes `gh auth token` (an OAuth App token, which the org accepts) as `GITHUB_TOKEN`. It expires in hours and
  gh refreshes it, so it cannot be stored as a secret. The user chose manual submission over allowing classic PATs in the org
- `komac new` cannot fill in its interactive prompts (InstallModes / UpgradeBehavior) with flags.
  The initial registration is a hand-written manifest. `update` is only for existing packages
- The fork is under the org (`cyberneura/winget-pkgs`). By default Komac looks for a fork owned by the token's owner, so
  `KOMAC_FORK_OWNER` is required
- Before calling Komac, the script stops if the version is already in winget-pkgs or a PR for it is open
  (`CI=true` Komac skips its own check and opens a second PR)
- The NSIS stub is 32-bit, so `komac analyse` says x86. `update` prefers the `x64` in the URL,
  so there is no real harm, but when writing by hand set it to `x64` yourself

## macOS-specific caveats

### Coordinate units

**In calculations that span monitors, always convert to global logical points before comparing.**
Physical values have different scales applied depending on the API, and with mixed scales (Retina + external FHD etc.)
rectangles overlap and pick the wrong display.

| Value | Scale used for conversion |
|---|---|
| `cursor_position()` | The **primary** scale |
| `Monitor::position()` / `size()` | **That monitor's own** scale |
| `rect` / `position` of `TrayIconEvent` | The scale of **the display the tray is on** |

The scale cannot be determined from the tray event's physical values alone. Using the fact that the cursor is on
the icon when the event fires, it is taken from the monitor the cursor is on
(`tray_anchor`). This estimate has overlaps that cannot be fully eliminated; the doc of `cursor_is_stable`
describes the limits.

### Show in the Dock only while main is visible (CYBERNEURA-DEV-954)

At startup it is kept out of the Dock by both `ActivationPolicy::Accessory` and `LSUIElement` in `src-tauri/Info.plist`.
The former is for dev runs (a bare unbundled binary), and the latter prevents flicker right after the bundled build starts.
**While Accessory, the app menu is not drawn, but Cmd+C / Cmd+V work**
(`NSApp`'s main menu object remains and `performKeyEquivalent:` walks it).

Only while main is shown, it switches to `Regular` and appears in the Dock, and goes back to `Accessory` when hidden
(`dock_follows`). Opening only the popover or About does not put it in the Dock.

- **Every path that shows or hides main goes through `dock_follows`.** On the showing side, `present_window`
  (hotkeys, the tray menu, single-instance and the Dock's Reopen all go through here) and the initial display in setup.
  On the hiding side, `toggle_visibility` / `hide_window` / `hide_on_close` / `hide_on_blur`.
  Do not forget this when writing a new `win.hide()` (the Dock icon would remain)
- **Hide (Cmd+H) in the app menu is our own item** (`app_menu`). While Regular the app menu
  appears, but Tauri's default `PredefinedMenuItem::hide` calls AppKit's `hide:` directly, so it
  does not go through `dock_follows` and only the Dock icon remains. `app_menu` has the same structure as the default menu
  with only Hide replaced, going through `hide_all_windows` (hides all windows and calls `dock_follows`).
  "Hide" from the Dock icon's right-click is handled directly by AppKit, so it is not caught
  (it just remains in the Dock, and clicking it shows main via Reopen).
  **When adding items to the app menu, change `app_menu`** (the default menu is no longer used)
- When showing, switch to Regular first and then `show` / `set_focus`
- Clicking the Dock icon is received as `RunEvent::Reopen` and brings main to the front
  (this is why it does `.build()` and then `.run(|app, event| ...)`)

### Attach the tray menu only on right-click (macOS, CYBERNEURA-DEV-954)

On macOS, `TrayIconBuilder::menu()` is not used. If the NSStatusItem has a menu,
AppKit opens it on click. tray-icon 0.24 implements `show_menu_on_left_click(false)` by intercepting clicks
with a subview (`TaoTrayTarget`) overlaid on the button, but on a real machine the menu appeared even on left-click.
Where the interception fails has not been determined (candidates include the order of processing on the OS side, and that the subview's frame is
only fitted once at creation). Without a menu attached, there is no path for AppKit to open it.
Only on right-click (Down) it opens with `set_menu` → `show_menu` (`performClick:`, which does not return until closed) →
`set_menu(None)` (`popup_tray_menu`). Windows stays as before with `menu()` +
`show_menu_on_left_click(false)` (the OS tray opens it on right-click).

### Launching at login

Launch at Login in the tray menu uses the `auto-launch` crate and registers
`~/Library/LaunchAgents/Astragal.plist` on macOS and the Run registry key on Windows
(CYBERNEURA-DEV-894). The registration includes `--minimized`, and launching with it keeps the app resident
in the menu bar only, without showing main (`launched_minimized`).

- **macOS is fixed to the LaunchAgent method.** AppleScript login items cannot
  pass arguments, so `--minimized` would not arrive
- **tauri-plugin-autostart is not used.** Internally it is the same auto-launch, but the registered
  path cannot be adjusted. auto-launch 0.5 writes the path as is, so on Windows it is wrapped in quotes
  (a path with spaces gets cut off), and on macOS registration of paths containing `& < >` is refused
  (they are embedded into the plist without XML escaping, and a broken plist counts as "registered successfully").
  See `autostart_program` / `check_registrable`. Registration is refused only when enabling, and the check is not applied
  to checking or removing (if the app is moved after registration, the leftover registration could not be removed). When upgrading auto-launch, check whether these two points have been fixed
- Whether it is enabled is not stored in the app's settings; it is read from the OS side (whether the plist / registry entry exists) every time.
  The check mark is also reread and updated after toggling
- Toggle failures are shown in a dialog (`tauri-plugin-dialog`). `warn()` is a mechanism that shows messages together
  when a terminal is opened, so it cannot convey the result of an operation from the tray
- The registered path uses `current_exe()` without canonicalizing (registering the per-version real path behind a symbolic
  link would stop it launching once an update removes the old version)
- The plist / registry gets the executable path at that time. Enabling it on a dev build registers the
  dev binary, so turn it back OFF after checking

### Recording crash causes and Objective-C exceptions during event handling (CYBERNEURA-DEV-1204)

A crash with `abort() called` / "panic in a function that cannot unwind" whose top of stack is the landing pad of tao's
`extern "C"` `-[TaoApp sendEvent:]` is **an NSException thrown below it that aborted while trying to cross a Rust frame**.
release uses `panic = "abort"`, so a Rust panic would abort at the point of panicking, and tao's landing pad would not be at the top.
In an ordinary Cocoa app it is an exception that `-[NSApplication run]` would catch and merely report; what threw it is unknown
(it cannot be read from the crash report). It has happened while typing in the terminal and switching Japanese input with
Karabiner Elements. beckwell has the same mechanism.

- `crash_log::install` is called in `run()` before the settings are read. Logs go to `~/Library/Logs/Astragal/` on macOS
  and `dirs::data_local_dir()/Astragal/logs/` elsewhere. Rewritten once over 1MB
- Panic hook: writes the message, location, thread and backtrace to `panic.log` and then calls the default hook.
  The crash report does not keep the message, and release is stripped, so the location (`file:line`) can only be read here
  (the backtrace is addresses only)
- `-sendEvent:` of NSApplication and NSWindow themselves (where tao's `[super sendEvent:]` lands) is replaced with an implementation
  with `@try` in `exception_guard.m`, and caught exceptions are written to `NSLog` and `exceptions.log` and execution continues
  (`-reportException:` is not used because it crashes there when `NSApplicationCrashOnExceptions` is enabled).
  NSWindow is wrapped too because `-[TaoWindow sendEvent:]` (also `extern "C"`) and the path where TaoApp sends keyUp with Cmd
  directly with `[keyWindow sendEvent:]` do not go through NSApplication's `-sendEvent:`.
  Only exceptions that arrive without a Rust frame in between can be caught (an exception thrown by AppKit called from, say, an objc2
  method in the middle aborts at that frame. objc2's `define_class!` methods are `extern "C-unwind"`, but with
  `panic = "abort"` foreign exceptions abort there too). **The next time the same exception occurs, the callStackSymbols in
  this log will show where it was thrown**
- The log is appended with POSIX `open`. `NSFileManager`'s `createFileAtPath:` replaces via a temporary file, so
  there are environments where it cannot be placed (it failed inside the Claude Code sandbox)
- **Do not rewrite this with `objc2::exception::catch`.** It calls the closure through a Rust trampoline, so
  with `panic = "abort"` it aborts as soon as the exception passes that frame. It is written in Objective-C so that
  no Rust frame sits between the thrower and the catcher
- The `.m` is built with cc by build.rs only for macOS targets. **It cannot be checked on Linux**
  (it is first compiled in the macOS test job of the PR CI). Catching exceptions cannot be confirmed by Rust tests
  (it needs an NSApplication that dispatches events). To check, build a small program with clang together with the `.m` and call
  `[NSApp sendEvent:(NSEvent *)[NSObject new]]` and `[window sendEvent:...]`
  (it becomes an unrecognized selector exception). Without the guard the process exits; with it, one entry per call is left in the log
- Analysis procedure: extract the Release dmg and take out the arm64 slice (check that its UUID matches the report's
  `slice_uuid`); since it is stripped, the frames' functions and landing pads were found from LC_FUNCTION_STARTS and the
  LSDA in `__unwind_info`. Functions on the panic path can be identified by string references such as
  `"panic in a function that cannot unwind"`

### Quitting with Cmd+Q (src-tauri/src/quit.rs)

Cmd+Q does not quit at once: it shows a "Quit Astragal?" sheet on the main window, and Quit or a second Cmd+Q
quits (ported from cyberneura/dagscape by way of cyberneura/flashcap). Clicking Quit Astragal in the app menu
quits without asking.

- An `NSEvent` local monitor registered in `setup` sees Cmd+Q before the menu and the WebView and swallows it.
  The app menu's Quit is our own `MenuItem` (`quit::MENU_ID`) **without a shortcut** instead of
  `PredefinedMenuItem::quit` (that one sends `terminate:` and cannot tell a click from Cmd+Q). A Cmd+Q the monitor
  does not see (a menu being tracked) then does nothing rather than quitting without asking.
- Judged by the character Cmd produces (the menu's layer), by position for layouts whose Cmd layer is not ASCII;
  Shift / Option / Control pass through; key repeat is ignored. Nothing is shown while main already has a sheet.
- **The sheet always goes on main, also for a Cmd+Q in the popover.** main is shown first with `present_window`
  (so it is in the Dock) *before* the dialog is made: rfd notes the activation policy when it makes the sheet and
  puts that policy back when the sheet closes. After Cancel, `dock_follows` runs again in case main was hidden
  meanwhile.
- The second Cmd+Q quits only while the sheet is still on main and only when it was sent to main or its sheet
  (`sent_to`): after Cancel the answer reaches the callback on another thread, and a Cmd+Q in that gap, or one in
  the popover that has not seen the question, must not count as agreement.
- `hide_on_blur` does not hide a window that has a sheet: the sheet takes the focus from it, and hiding the window
  would take the question away with it.
- The Dock's Quit, the tray's Quit, logging out and shutting down are not affected. Not verified on a real Mac.

### Do not wait for requestAnimationFrame in a hidden window

The webview's initial background is white, so new windows are created with `visible(false)` and shown via a command
after the front end has filled in the DOM (`about` / `licenses`). If this "please show me" signal is sent inside
`requestAnimationFrame`, it never appears, because WebKit stops frames for pages that are not visible.
Invoke it directly right after updating the DOM.

### macOS app icon

Run `bash scripts/generate-macos-icons.sh` with Xcode on macOS. Fixed artwork,
layout measurements, size-specific sources and the verification command are in
`resources/app-icons/README.md`. Small @1x backgrounds reach the canvas edges;
the glyph fits inside the central 80%. Larger backgrounds have 10% outer margins.
Do not replace the generated ICNS with `tauri icon` / `iconutil`: preserve the
ARGB small entries and the matching Assets.car / CFBundleIconName registration.
Native rendering is verified by `.github/workflows/macos-icons.yml`.

Windows and menu-bar assets keep their independent generators.

## When investigating the behaviour of dependencies

Tauri / tao / tray-icon have places that work with units and assumptions not written in their documentation.
Do not guess; read the sources in `~/.cargo/registry/src/*/<crate>-<version>/`.
The coordinate system problems this time were all settled there.

The Tauri API can also be checked with the context7 MCP.

## Local deployment

`pnpm deploy:local` notarizes a `.app` signed with Developer ID, Hardened Runtime and a timestamp with Apple using `cyberneura-notary` in the Keychain (changeable with `NOTARY_PROFILE`), and after stapling and Gatekeeper verification places it in `/Applications`. If notarization fails, the existing app is not replaced and running terminal sessions are not terminated. Re-signing with `--timestamp=none` is not done, because it invalidates the notarization ticket.
