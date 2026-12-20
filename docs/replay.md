# Replay Diagnostics

Use **Editor → Diagnostics** to reproduce a problem or export a report.

| Goal | Action |
|---|---|
| Reproduce a known sequence | **Record replay**, then **Stop & export** |
| Save the inputs leading up to an unexpected problem | Enable [rolling replay](#rolling-replay) in advance, then choose **Export recent** |
| Run a saved sequence | **Import replay** |
| Share technical details without game text or typed input | **Export diagnostics** |

## Record a replay

1. Wait for the game to ask for input. Open **Editor → Diagnostics** and select **Record replay**.
2. Wait for recording to start, then reproduce the problem. Brera records inputs as the game receives them, including each step of a macro.
3. Return to **Diagnostics** and select **Stop & export**. Keep the editor open until the `.brera-replay` download starts.

Resize the console or change fonts between prompts. A change to the line width during an input can stop recording. At each recorded prompt, async tasks must have finished and shared buffers must be free.

Changing projects, applying variable edits or successfully loading a quick save discards the current recording. A failed Quick Load leaves it intact. Stop recording before editing breakpoints or using debugger controls.

If capture fails or the next step would exceed the size limit, gameplay continues and you can export the steps completed so far. Diagnostics shows where recording stopped. If the download fails or you cancel the export, try **Stop & export** again.

## Play a recording

1. Open the same game with the same configuration, extensions and resources.
2. Choose **Editor → Diagnostics → Import replay** and select the `.brera-replay` file.
3. Leave the editor open and avoid entering new input while Brera checks the file. A change of input or project during loading cancels the import.

Brera checks the project fingerprint and the saved execution state before playback. A different Brera build can work if it can restore that state and reproduce the recorded steps. For the most predictable results, use the build that made the recording.

Playback redirects writes and deletions to memory. A successful replay leaves the game at the end of the recorded sequence. Closing the editor cancels playback. If playback fails or you cancel it while the same game is open, Brera restores your previous session, including the console, graphics, input draft and debugger state.

### If playback stops

- **Project mismatch** — Check the game files, settings, selected extensions and memory-only resource changes. Reload the project if files changed on disk.
- **Incompatible starting state** — Retry with the original game and Brera versions.
- **Different result during playback** — Check the first mismatch in Diagnostics. The recording omits the initial graphics scene and memory-only file contents. Changes to those or to files read during play can affect the result.

Brera checks input, host interactions, output, retained console text and VM state. A successful replay does not guarantee identical pixels. For a display issue, include screenshots. See [Runtime architecture](runtime.md#replay) for the checks, timeouts and file format.

## Rolling Replay

Enable **Settings → Rolling replay diagnostics** to keep recent inputs in memory. It is off by default. **Editor → Diagnostics → Export recent** saves the current history and keeps recording.

Brera retains up to 64 input boundaries and targets 256 MiB, dropping the oldest entries first. Large snapshots can leave little or no history. An oversized step starts a new history at the next available prompt.

A successful Quick Load, variable edit or debugger change starts a new recording at the next stable prompt. Resource changes can also reset the history if they affect the loaded game. Export recent inputs before making changes you want to investigate.

## Redacted Diagnostics

**Export diagnostics** creates a JSON report with build and protocol IDs, hashed frame identities, counts, console structure, exercised builtins, capabilities and approximation reasons. It excludes source text and paths, console text, variable values, typed input, host payloads and snapshots.

A full `.brera-replay` file contains game state, typed input, output state and host responses. Treat it as private game data. Review any export before sharing it.

The starting prompt includes its draft and position. A replay also stores text the game reads through `GETTEXTBOX`, even if you never submit it.
