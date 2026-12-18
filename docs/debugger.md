# Source Debugger

1. Open **Editor → Source** and select a call frame or source file from **Stack**.
2. Turn off **Raw source** to see the [patched code](extensions.md#raw-and-in-memory-source) the VM executes. Apply or undo any unsaved edits.
3. Click a line number to toggle a breakpoint. Open **Editor → Debugger** to control execution and inspect variables.

## Controls

| Action | Where execution stops |
|---|---|
| Pause | Before the next bytecode instruction, once the VM can pause |
| Continue | At input, halt, a fault or the next breakpoint |
| Into | At the next distinct source span, including one inside a called function |
| Over | At the next distinct span at the current or a shallower call depth |
| Out | After the current frame returns |

## Breakpoints

A line breakpoint applies to every executable instruction emitted for that line. An open marker means the breakpoint has not resolved. Existing breakpoints stay active against the running code while you edit a draft.

For large files, the virtualized source editor also supports **F9** to toggle a breakpoint and **Ctrl+F** or **Cmd+F** to search.

Enter an erabasic expression to make a breakpoint conditional. The active condition remains visible beside your draft. Press Enter or leave the field to apply it. Brera evaluates conditions without modifying the game. A condition error pauses execution and displays the fault.

## Inspecting a pause

Add expressions under **Watches** to evaluate them while paused. **Changed variables** compares the current state with the previous pause. See [Variables](getting-started.md#variables) for editing values.

Continue before applying a hot reload. After the reload, check that breakpoints resolve against the updated source. Stop a [manual replay recording](replay.md#record-a-replay) before changing breakpoints or using debugger controls.

Source locations, watches, breakpoints and stepping state last only for the current session. Brera leaves them out of game saves, quick saves and project files.
