# Keyboard Macros

Enable **Settings → Keyboard macros** to submit a sequence from the input bar. The project's `UseKeyMacro` setting can disable this feature.

## Sequences

Type `\n` or paste line breaks to separate inputs. Use `(text)*N` to repeat a group. Brera expands the group before splitting it into inputs, so a trailing separator adds an empty input.

| Input bar | Inputs in order |
|---|---|
| `1\n2\n3` | `1`, `2`, `3` |
| `(ab)*3` | `ababab` |
| `(1\n)*2` | `1`, `1`, then an empty input |
| `(1\n0\n)*3` | `1`, `0`, `1`, `0`, `1`, `0`, then an empty input |

Turn off **Keyboard macros** to enter macro syntax literally. Clicking a choice or typing at a single-value `ONEINPUT` or `ONEINPUTS` prompt bypasses expansion. [System commands](#system-commands) work independently of the macro setting.

Brera checks macro syntax and limits before submitting the first input. If parsing fails, the text stays in the input bar for correction. Macros cannot execute ERB commands or evaluate debugger expressions.

- The original and expanded sequences are each limited to 65,536 UTF-16 code units.
- A sequence can produce up to 1,024 inputs, including empty inputs.
- Groups can nest up to 16 levels. Each repeat count and the total number of group expansions are limited to 1,024.

## Execution and cancellation

Brera submits one step at each input prompt. The game validates each step when it receives it. [Replays](replay.md) record each submission separately with its input generation and message-skip state.

Press **Escape** to cancel the remaining steps. Brera also cancels on invalid input, a debugger pause, a timed or primitive input prompt, a project change, a restart or a game exit. Disabling macros stops the sequence. Completed steps stay in effect.

## Message skipping

`\e` enables message skipping for that step. Brera advances ordinary message waits until the game requests a value, forces a wait or starts timed input. Skipping does not suppress console output.

## System commands

Enter a command by itself at an ordinary input prompt. Brera checks commands before expanding macros, even when **Keyboard macros** is off. Commands are case-insensitive and do not consume a game input. Brera reports unknown commands and blocks system commands during timed input or manual replay recording.

| Command | Effect |
|---|---|
| `@CONFIG` | Opens Settings. |
| `@DEBUG` | Opens the editor's [Debugger](debugger.md) tab. The project must have been compiled with debug mode enabled. |
| `@REBOOT` | Reloads the current project from its source and discards the running VM state. Save first to keep your progress. |
| `@OUTPUT`, `@OUTPUTLOG` | Exports the console log as `emuera.log` using the project's write settings. |
| `@QUIT`, `@EXIT` | Closes the native app or player. In a browser, stops the game and returns to project selection or **Retry**, leaving the tab open. |
| `@HELP` | Lists the main commands and macro shortcuts. |

With memory-only writes enabled, the log stays in memory. Otherwise, a read-only browser project downloads the log. For a read-only native project, use **Copy Console**.

## Game hotkeys

Press **Ctrl+D** at an ordinary input prompt to toggle the game's `HOTKEY.ERB` mode, even when the input bar has focus. Other keys retain their normal editing behavior in the input bar. Focus the console to send game hotkeys. Browser and operating-system shortcuts may intercept function keys.

Primitive input waits pass keyboard events directly to the game. They bypass `HOTKEY.ERB` and its **Ctrl+D** toggle.
