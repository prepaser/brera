# Getting Started

Brera runs games you provide. Start with a [local folder](#2-open-a-local-project), a [ZIP game](#zip-games) or a [project URL](#3-open-a-remote-project). Brera loads [game extensions](#4-select-extensions) automatically.

## 1. Requirements

Open `brera.html` directly in a current Chromium-based browser, or serve it over HTTPS or loopback HTTP so the browser exposes WebCrypto. For other browsers, try the URL workflow if the folder picker is unavailable.

### Desktop app and standalone player

The desktop app opens the same project selector in a native window. The standalone player (`brera-player`) runs the game beside the executable and exits when you close the window. It starts its own local server and needs no separate HTML file. The player loads packages in the game’s `extensions/` folder. Use the desktop app or browser to add external sources.

## 2. Open a Local Project

1. Under **Project**, select **Folder**.
2. Choose the game's root folder, typically the one containing `ERB/` and `CSV/`, or a parent folder containing several games.
3. Approve the browser's request for read and write access.
4. If several games match, select one. Add any [external extensions](#4-select-extensions), then choose **Start game**.

Brera checks the selected folder first, then looks up to two folders deep, so you can organize games as `Games/Title` or `Games/Group/Title`. Brera selects a single match automatically.

If several games match, click a title or filter by folder path and use **↑**, **↓** and **Enter**. **Escape** or **Cancel** returns to the previous game or the project selector. Saves, source edits and recent projects use the chosen game's folder.

### ZIP Games

1. Choose **Project → ZIP**. By default, saves and edits stay in browser storage. To keep them on disk, use **Choose save folder** before adding a new game and select a dedicated folder for that game.
2. Choose **Open ZIP** and select your archive. If it contains several games, choose one.
3. Check **Current setup** and choose **Start game**.

Brera copies the compressed archive into browser storage once and leaves the original ZIP untouched. The archive can contain a game at the root or up to two folders deep. The usual `extensions/` directory works inside the game. Use **Extensions → ZIP** for separate extension packages.

Use **Select** to reopen an installed game. **Update** replaces its archive while keeping its save location, saved files and edits. Local changes take precedence over files in the replacement archive. Opening a different ZIP with **Open ZIP** creates a separate game.

**Remove** deletes the installed archive and its recent entries. Reopening the identical archive and choosing the same game restores the most recently removed copy’s saved files. Clearing site data can remove both the library and browser saves. [Export a backup](#import-and-export) before clearing storage or changing browsers.

For older ZIPs, Brera reads Unicode path metadata when available and estimates whether legacy names use Shift_JIS or Korean CP949. If filenames look wrong or resources are missing, repack the game with UTF-8 filenames and use **Update**.

### Permissions and History

Each panel keeps its own ten most recent entries. Reusing an entry moves it to the top. Adding the same extensions in a different order reuses the same launch entry. Changing the enabled packages or their priorities creates a separate entry.

- **Recent projects** selects a project and keeps your external extensions.
- **Recent extensions** adds a folder, URL or installed library to the selection.
- **Recent launches** immediately starts a saved combination of a project and its external packages. Save your progress before switching games.

For a new combination, check **Current setup** in the **Launch** panel and choose **Start game**.

Browsers can remember folder handles in IndexedDB and may ask for permission again. The desktop app records approved paths in `brera/directories.json` under the user configuration directory. Select a moved folder again. Use **×** to forget an entry or **Clear** to empty that list. This leaves files, saves and folder permissions intact.

**Cancel loading** or **Cancel extension loading** returns you to the previous game if it is still active. Otherwise, Brera returns to project selection.

## 3. Open a Remote Project

Under **Project**, choose **URL**, enter the URL of the game's root directory and choose **Select**. Check the selected project and extensions, then choose **Start game**. Server detection times out after 30 seconds. You can retry the connection.

Static HTTP provides read-only access through directory listings. For large projects, publish a [source pack](development.md#project-source-indexes) to read and validate sources as a group. An index speeds up discovery but still requires individual file reads. Both modes check resources separately. Remote writes require WebDAV. Brera reads WebDAV sources directly so edits take effect even when an older pack or index exists. Cross-origin servers must allow CORS.

### Try a local server

Place `brera.html` and a game folder named `game/` side by side. From their parent directory, run the following command.

```sh
python -m http.server 8000 --bind 127.0.0.1
```

Visit `http://127.0.0.1:8000/brera.html` and open `http://127.0.0.1:8000/game/` under **Project → URL**. Serving both from the same origin avoids extra CORS configuration.

## 4. Select Extensions

Brera looks for `extensions/<package>/extension.json` inside the game you open. Each game supplies its own packages. You can also add external packages in the browser or desktop app.

1. In the **Extensions** panel, choose **Folder**, **URL** or **ZIP** to add packages.
2. Select a package or choose **Edit** to change priorities, enable or disable packages, or remove a source. Higher priorities load later.
3. Choose **Start game**. The **Loaded** list shows the active packages in load order, including those from the game folder.

During play, use **Extensions** on the toolbar to show or hide the panel. Changes appear under **Next launch**. Save your progress before choosing **Restart to apply**. You can also keep playing with the current packages until you reopen the game.

**Remove source** and **Clear external** leave the files intact. **Uninstall** deletes an installed ZIP package. If Brera cannot read a package, the list shows its error and lets you uninstall it independently. See [Extensions](extensions.md#1-source-selection) for the folder layout, load order and patch review.

## 5. Console and Input

The INPUT bar shows whether the game is running or waiting. Type a value and press Enter, or click a choice from the current prompt.

| Toolbar control | Action |
|---|---|
| **Home** | Pause the game and its input timer while choosing a project. **Back to game** resumes play. |
| **Hot Reload** | Watch for project changes. |
| **Copy Console** | Copy console output to the clipboard. |
| **Quick Save / Quick Load** | Save or resume the current execution state. |
| **Extensions** | Show loaded packages and edit the selection for the next launch. |
| **Settings** | Configure input, saves, runtime behavior, fonts and shortcuts. |
| **Editor** | Inspect variables and source, evaluate expressions, debug or record a replay. |

After loading, the toolbar reports source size and count, function and instruction counts, cache use and load time. The next status change or input clears the report.

If compilation skipped functions, hover over the count for their names and the first error. **Editor → Diagnostics** lists all skipped functions. A game may reach its title screen and fail later when it calls one of them.

### Quick Save / Load Shortcuts

**F8** saves and **F9** loads by default. In **Settings → Shortcuts**, focus a field and press F1–F24 with optional modifiers, or a key combined with Ctrl, Alt or Meta. Each action needs a distinct binding. Escape cancels the edit. Backspace or Delete clears the binding. Brera remembers your choices across restarts.

Shortcuts work during play, including in the command input, whenever the toolbar action is available. They are inactive in Settings, the editor, project selection and other text fields. Held keys and IME composition do not repeatedly trigger actions. Browser and OS shortcuts may take precedence.

### Game-requested exit and restart

`QUIT` and `QUIT_AND_RESTART` wait for Enter or the toolbar's **Exit** or **Restart** button. Their `FORCE_` variants act immediately. A repeated automatic restart without intervening input requires confirmation.

Exit returns to project selection in the browser and closes the window in the native app or player. Restart reopens the same game and active extensions. The desktop app starts a new process except for ZIP games, which restart in the current window. Save first. These commands do not save progress, and restarting clears memory-only writes.

## 6. Settings

### Input and saves

Under **Input**, **Click blank space to submit an empty string** is on by default. At a text prompt, click empty space in the console to submit a blank line, just like pressing Enter with an empty input field. The game can supply a default name or other value. This setting leaves numeric prompts and clickable choices unchanged.

**Input** also controls [keyboard macros](macros.md). Under **Save**, choose [Quick save storage](#quick-saves) and decide whether [Memory-only writes](#memory-only-writes) should keep changes in the current session.

### Runtime

| Setting | Effect |
|---|---|
| Hot Reload | Watch for changes using **Hot reload poll** for sources and **Local resource poll** for local resources. |
| Debug mode | Enable `[IF_DEBUG]` blocks and debug output when compiling the project. Restart to recompile. |
| JIT compilation | Compile frequently used code during play. Enabled by default. The player remembers your choice. Changes take effect on the next execution slice. Turning it off clears compiled code and keeps the current game state. |
| Rolling replay diagnostics | Keep recent inputs available for [replay export](replay.md#rolling-replay). |
| VM yield interval | Lower the interval to keep input responsive during heavy loops. The default is 8 ms. |
| Console line limit | Keep up to the selected number of lines. Select `0` to use the safety limits alone. |
| Maximize console height | Use the available vertical space. |
| Show console size | Display the configured and measured dimensions. Use **Reset Size** to undo manual resizing. |

Brera trims console history at 20,000 lines, 100,000 nodes or 8,388,608 UTF-16 code units, whichever limit it reaches first.

### Font

**Settings → Font** controls the default console font.

| Console font | Source |
|---|---|
| Game default | The game's own font settings |
| Brera Era Mono | Brera's bundled CJK monospace font |
| Font name | A family installed on your system or loaded by the project |
| Font file | A TTF, OTF, WOFF or WOFF2 file up to 16 MiB |

Explicit game fonts take priority by default. **Force console font** overrides them too, including icon fonts. Turn it off if icons disappear. Font selection leaves bitmap text drawn by the game, font sizes and line spacing unchanged.

Select **Game default** to restore the game's choices. **Remove** deletes the locally saved font file.

### About Brera

**Settings → About Brera** shows the version, license texts and third-party notices for the current build.

## 7. Persistence

### Game Saves

Use the game's save menu for regular progress. Slot and global saves normally go in the project root. Games with `UseSaveFolder` enabled use `sav/`. Character and variable files go in `dat/`. **Quick save storage** applies only to toolbar saves.

### Import and Export

While a game is open, go to **Settings → Save → Import / Export**.

- Choose a listed file to download it, or **Export ZIP** to back up all listed files with their relative paths. The list includes root slot, global and numbered text saves, files in `sav/` and character and variable saves in `dat/`. Custom files written elsewhere are outside this backup.
- **Import file / ZIP** accepts individual save files or a backup archive. Keep the original filename for individual saves. Brera places slots according to the game configuration and preserves the paths in a Brera ZIP backup. Confirm replacements before writing. Load the slot through the game's menu or restart to reread global data.
- **Export .brq** downloads the quick save from the selected storage. Use **Quick Save** first to capture your current session. **Load .brq** restores a compatible session immediately and leaves your stored slot intact.

If a file would replace a folder or a folder would replace a file, import stops before writing. For older ZIP games with conflicting paths, download each listed version separately. The label identifies where it came from.

With **Memory-only writes**, ordinary imports stay in the current session. Exports include temporary changes. Enable this setting to import into a read-only project. If an import stops after writing some files, the completed writes remain in place.

### Quick Saves

Quick Save captures the VM, call stack, pending input, console history and memory-only files. It also saves the text in the input box, including any unsent draft, and the position set by the game. Saving again replaces the slot for that project and extension selection. Quick Load resumes execution with the currently loaded resources. It does not rewind graphics buffers, sprites or audio playback.

| Quick save storage | Normal destination | With Memory-only writes |
|---|---|---|
| Auto | Project file when writable, otherwise browser storage | Current tab |
| Project folder | Project file | Current tab |
| Session memory | Current tab | Current tab |
| Browser storage | Browser storage | Browser storage |

Without extensions the project file is `sav/brera_quick.brq`. With extensions it is `sav/brera_quick_<extension-selection-fingerprint>.brq`. Browser and session storage also keep separate slots for each selection.

Quick Load checks the project and extension scope, executable program and continuation ABI. A compiler update or source edit can still be compatible. A failed load leaves the saved file intact. See [Quick Save validation](runtime.md#quick-saves) for details.

If the browser cannot identify the folder in persistent storage, you can still use **Session memory** and load a **Project folder** save directly. Retry Auto, Browser storage and persistent writes once storage is available again.

### Memory-only Writes

Game writes and deletions stay in memory. Reads use those changes first, then fall back to the project. Restarting the game clears its temporary files. The editor's explicit **Save to source** action still writes to disk or WebDAV.

With **Auto** or **Project folder**, Quick Load looks for a temporary save first and then follows the usual lookup order. Auto can prefer an existing browser save over the project file. Choose **Browser storage** to keep a quick save across reloads while leaving the project untouched.

Each project can hold up to 512 MiB and 20,000 file or deletion entries in memory. Together, projects in one tab can hold up to 1 GiB and 100,000 entries. Individual file limits still apply. A write or restore over these limits fails without evicting existing data.

Quick Save has a separate **64 MiB** limit for the combined VM state, console history and memory-only files. A large temporary save can fit in memory but exceed the Quick Save limit. In that case the previous quick save remains available.

## 8. Hot Reload

Hot Reload watches ERB, ERH, CSV, configuration files and resources. Local checks verify file content. Remote checks use directory listings and HTTP metadata such as `ETag` and `Last-Modified`. The default 30-second resource interval applies to folders chosen in the browser or desktop player, including their local extensions.

Brera pauses input and timed prompts while compiling changes. Compatible edits preserve the running scene. Changes to ERH macros, `_Rename.csv` or extension patches can trigger a full reload.

Adding or removing source files or changing declarations, constants, event chains, configuration or extension layout requires a restart. If Brera rejects a change, the previous program keeps running.

## 9. In-game Editor

Resize the editor as needed. Use [Debugger](debugger.md) to step through code or [Diagnostics](replay.md) to record and reproduce a problem.

### Variables

Use **Previous** and **Next** to browse 100 variables at a time. The filter searches across pages. Separate terms with spaces to match any of them. Browsing shows a sample of up to 32 entries per array. Enter a full numeric index such as `SCORE:33` or `TABLE:500,0` to look up a specific cell, including one that still has its default value.

For character arrays, include the character slot first, as in `TALENT:2,15`. Character shorthand targets the slot selected when editing began. You can select and copy read-only values. Strings containing carriage returns use JSON string notation to preserve line endings.

Drafts survive page changes, filtering, refreshes and debugger pauses. Use **Apply** to update the runtime across all pages while the game is waiting for input, paused in the debugger or halted. If the game changes a value, the editor marks the conflict and keeps your draft. When its target disappears, **Discard draft** remains available even if the current filter hides the target.

### Source

Use **Stack** to select a call frame or source file. [Extension patches](extensions.md#raw-and-in-memory-source) can change what the VM executes.

- With **Raw source** off, **Apply temporarily** changes the patched source in memory.
- With **Raw source** on, **Save to source** writes to a writable local or WebDAV file, even with **Memory-only writes** enabled. Static HTTP sources are read-only.

Brera checks for external changes and compiles the edit for hot-reload compatibility before writing. It verifies the saved bytes and attempts to roll back the file and VM if saving fails. UTF-8 files keep their BOM choice and newline style. Shift_JIS files are saved as UTF-8 with a BOM.

Drafts survive source switches, refreshes and external hot reloads. The editor marks conflicting drafts when the underlying source changes. Opening another project discards the previous project's drafts.

### REPL

Evaluate one erabasic expression at a time against a snapshot of the current game.

```erb
MONEY
MONEY + 1000
GETCHARA(10)
```

You can use variables, named indices, pure builtins and expression functions that run without suspending. Evaluation leaves the game unchanged. Expressions that need input, filesystem access, graphics state or other host I/O fail.

## 10. Keyboard Macros

With **Keyboard macros** enabled, type `1\n2` to submit `1` and `2` at successive prompts. See [Keyboard macros](macros.md) for repetition, cancellation and [system commands](macros.md#system-commands).

## 11. Troubleshooting

### Starting a game takes a long time

The toolbar shows the current scan phase. During **listing**, Brera counts entries as the browser returns them. **Reading** shows completed files out of the total selected for this pass. **Pending** counts active requests. **Idle** shows how long the scan has gone without an update. A folder can take time to open before its first entry appears. **Cancel loading** stops the launch.

If a local scan takes more than five seconds, **reading** also shows the average time to open a file (**open**) and get its contents (**data**). These times overlap across files. Brera automatically switches to individual parallel reads when small files take too long to open or read.

Brera caches local game and extension sources in browser storage. It still opens each file to check its size and modification time. Unchanged files can skip the second read during launch and the content read on later launches. If you need to stop, use **Cancel loading** so Brera can keep the files it has finished reading. Closing the tab may lose progress since the last cache update.

If you replace files while preserving both size and modification time, use **Settings → Runtime → Local source cache → Clear** and start the game again. This clears cached sources for all local folders and leaves your saves and original files intact.

Enable **Settings → Runtime → Launch timings** before starting the game for more detail. Open Settings during the scan or after the first prompt to see the [timing report](runtime.md#load-reporting). The final toolbar time covers the runtime load phase only.

Try launching again through **Home** without reloading the page. For a cache comparison, leave an untimed prompt open for a few seconds to allow the compiled program to be saved. Check for **Cache hit** on the next launch.

### Folder selection does not open

Use a Chromium-based browser with `showDirectoryPicker()` support or try the [URL workflow](#3-open-a-remote-project).

### A URL project cannot be read

- Verify the game root URL and check that the server exposes the project files.
- For static HTTP, check the directory listings or [generated source index](development.md#project-source-indexes).
- Check the browser console for CORS errors. For WebDAV, verify that the server allows `OPTIONS` and `PROPFIND`.

### A save disappears after reload

Temporary saves disappear when you reload the page. If the session is still open, save again before reloading. Changing a setting alone does not copy a temporary save.

- **Game save** — Turn off **Memory-only writes** and save through the game on a writable project.
- **Quick save** — Choose **Browser storage**, or turn off **Memory-only writes** and choose **Auto** or **Project folder**. Press **Quick Save** and check that it succeeded.

### Quick Load rejects a saved continuation

Try the Brera build, game version and extensions you used when saving. If Quick Load still fails, try loading a regular save from the game’s menu. Quick Load leaves the file intact, but saving a new session into the same slot replaces it.

### The screen differs from Emuera

Check `emuera.config`, [font settings](#font) and the displayed console size. Graphics, HTML, backgrounds and timer-driven redraws may differ by game.

### The game appears frozen

**WAITING INPUT** means the game expects a value or an Enter press. If **RUNNING** persists, restore the default VM yield interval and reduce the console history limit before reproducing the problem.

### The desktop window is blank on Linux

On NVIDIA with X11, Brera disables WebKit's DMABUF renderer. Mixed `GDK_BACKEND` preferences or stale display variables can interfere with backend detection. An explicit `WEBKIT_DISABLE_DMABUF_RENDERER` takes precedence, including `0` to leave the renderer enabled.
