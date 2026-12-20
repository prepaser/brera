# Brera Extension API

A Brera extension is an overlay package. It can add or replace ERB, ERH, CSV, and resource files and can patch source text before parsing.

> `PATCH*`, `ASYNC*`, and `ASYNCMEM*` are Brera-specific APIs. Keep them in an extension layer and use feature detection when the base project must also run on other erabasic runtimes.

## 1. Source Selection

### Game packages

Put each package in a direct subfolder of the game's `extensions/` directory. Brera discovers the packages when the game opens, including in the standalone player.

```text
game/
  ERB/
  CSV/
  extensions/
    translation/
      extension.json
      ERB/
    interface/
      extension.json
      resources/
```

A package needs its own `extension.json`. Brera ignores loose files and a manifest directly under `extensions/`. Package defaults come from `enabled` and `priority`. Place unpacked packages here. Use the installed library for ZIP files.

### Extensions panel

The panel shows **Selected** packages before launch and **Loaded** packages during play. Each entry shows the package name, version and description when available, ID and priority. Loaded entries also show their source. Select an entry to edit it, or use **Edit** to see all packages, including disabled ones.

The standalone player lets you manage the game's own packages. In the browser and desktop app, you can also add external sources.

### External sources

- **Folder** and **URL** add a package or collection. A root manifest selects a single package. Without one, Brera checks direct child folders. You can mix local and remote sources.
- **ZIP** opens the installed library in the panel. Install an archive, enable the packages you want and apply the selection.
- **Edit** groups packages by source. Use the checkboxes and priorities to change the combined load order. **Defaults** restores manifest values in the draft.
- **Remove source** detaches one external source. **Clear external** detaches all external sources. Both keep the files and installed ZIPs. Disable game packages individually.

Apply saves all source preferences together on this device. If saving fails, previous preferences remain in effect. If Brera cannot read the preferences, retry after restoring storage access. Cancel discards unapplied choices. ZIP installation and **Uninstall** take effect immediately. Uninstalling a package keeps game saves.

During play, **Next launch** previews the new selection while **Loaded** continues to show the running game’s packages. Save first and choose **Restart to apply** to restart the current game with the new selection. Cancelling the restart keeps the current session running.

A restart requested by the game uses the packages and priorities shown under **Loaded**. A successful restart clears memory-only writes.

**Recent extensions** lets you add a previously selected source with its current settings. Selecting a project from **Recent projects** leaves external sources unchanged. Folder handles may require permission again.

**Recent launches** starts the game with the external packages and priorities recorded at launch. Brera reads current files and discovers the game’s own packages again. Older records that only identify sources use the current settings for those sources. If a package is missing, select the project and adjust the extensions before starting it again.

### ZIP installation

Use a UTF-8 ZIP containing one package at the root or inside a single enclosing folder. Every package, including a disabled one, needs a valid `extension.json`. IDs are unique regardless of case.

- Use stored or deflated entries. The importer rejects encrypted, multi-disk and ZIP64 archives.
- The limits are 128 MiB per archive or file, 256 MiB expanded and 4,096 entries.
- Installation checks paths, duplicate entries, lengths and file CRCs.

To replace a package, keep the original ZIP, remove the package, install the new archive and reapply the selection.

The browser library uses IndexedDB for the current origin. The desktop app stores ZIPs in the user configuration directory under `brera/extensions`. Installed source files are read-only. Use a local folder or WebDAV for source editing. Extensions execute within the game's VM and share its project access, so use packages you trust.

### Review and saves

Enable **Review patches before launch** to see load order, per-rule match counts, affected paths and potential conflicts. **Last report** reopens the most recent report in the selector. Unmatched legacy rules and possible collisions prompt for review automatically. Back or Escape returns to selection without replacing the running game. Continue rechecks the files before starting. A required count mismatch, missing dependency, declared conflict or incompatible game blocks loading.

Extensions use the game's existing save slots and global data. Changes to the selected packages can affect save compatibility. Quick Save tracks the extension selection because it restores a running program.

## 2. Package Layout

Minimal package:

```text
my-mod/
  extension.json
  ERB/
    MOD.ERB
```

Complete example:

```text
my-mod/
  extension.json
  ERB/
    VARIABLES.ERH
    MOD.ERB
  CSV/
  resources/
```

Package collection:

```text
mods/
  mod-a/extension.json
  mod-b/extension.json
```

## 3. Manifest

`extension.json`:

```json
{
  "apiVersion": 1,
  "id": "my-mod",
  "name": "My Mod",
  "description": "Adds shortcuts for frequently used game commands.",
  "targets": ["demo-game", "sample-game"],
  "priority": 100,
  "enabled": true
}
```

| Field | Required | Default | Meaning |
|-------|:--------:|---------|---------|
| `apiVersion` | Yes | none | Number exactly `1` |
| `id` | Yes | none | Non-empty, well-formed Unicode string; stable package identifier and overlay namespace |
| `name` | No | `id` | Well-formed Unicode string shown in the selector and load log |
| `description` | No | omitted | Non-empty plain text shown below the package name in the extension manager |
| `targets` | No | `["*"]` | Case-insensitive substring match on GameBase title, code or folder name |
| `targetCodes` | No | unrestricted | Array of integer strings matching the declared GameBase code exactly after integer normalization |
| `gameVersion` | No | unrestricted | Comparison against the integer `バージョン` in GameBase.csv |
| `version` | No | unspecified | Package version as a numeric string such as `"1.4.2"` |
| `dependencies` | No | none | Package IDs mapped to required version ranges |
| `conflicts` | No | none | Array of incompatible package IDs |
| `priority` | No | `100` | Signed 32-bit integer merge priority; higher values are applied later |
| `enabled` | No | `true` | Boolean; disabled packages are discovered but not applied |

Keep `id` short, stable, well-formed Unicode, and free of path separators. Saves or other extensions may refer to it. Enabled IDs must be unique across all sources. Lone UTF-16 surrogates and malformed UTF-8 manifests are rejected so the documented UTF-8 order is unambiguous.

Manifest fields are type-checked. Brera does not coerce strings, objects, or other values into an ID, name, priority, or enabled flag; an invalid enabled manifest rejects the selected package or collection. A disabled package needs only a valid string `id` and `enabled: false`; its other manifest fields are ignored because it is not loaded.

All supplied game filters must pass. For example, `"targetCodes": ["1234"]` and `"gameVersion": ">=68 <70"` require a matching declared code and version. A missing game code cannot match `"0"`. The original substring filter remains available for older manifests.

A dependency such as `"dependencies": {"base": ">=1.2 <2"}` requires an enabled package named `base` to load earlier. IDs are compared case-insensitively.

Numeric segments compare as integers, with omitted trailing zeros treated as zero. Supported comparisons are exact, `=`, `<`, `<=`, `>` and `>=`. Separate multiple constraints with whitespace. Use `"*"` to accept a dependency without a declared version.

Cyclic dependencies and conflicts declared by either side block the selection. Brera preserves explicit load order. Adjust priorities to satisfy the requirements.

### Collection Validation and Order

Brera checks dependencies, conflicts and duplicate IDs across all enabled packages, including game packages. A dependency can come from another source. An unreadable package, invalid manifest or incompatible target blocks launch. Disabled packages do not participate in duplicate-ID checks.

Enabled packages are applied in this deterministic order:

1. `priority`, low to high;
2. manifest `id`, UTF-8 ascending;
3. direct-child folder name, UTF-8 ascending.

Later packages therefore win ordinary source, data, and resource conflicts at the same or higher priority.

The base project has priority 0. An extension with negative priority supplies resources missing from the base, while an extension with priority 0 or greater can replace them. Project writes and deletions still target the base project.

## 4. Overlay Semantics

Application order:

1. scan the base game;
2. scan enabled packages across all sources;
3. merge CSV and ERH from low to high priority;
4. collect source-patch declarations;
5. apply patches to raw base and extension ERB;
6. apply `_Rename.csv`;
7. parse ERB and build function/event indices.

`SearchSubdirectory` is resolved separately for the base project and each extension before their source files are scanned. The final merged configuration controls the value returned by `GETCONFIG`; changing it in one package does not change which sources were discovered in another package.

### Ordinary Functions

When several layers define the same ordinary `@FUNCTION`, the definition with the highest priority wins. At the same priority, the later manifest ID and then the later direct-child folder name wins.

### Event Functions

`@EVENT*` definitions are not reduced to one winner. Base and extension definitions form an event chain while preserving `#PRI`, `#LATER`, `#SINGLE`, and `#ONLY`.

### CSV and ERH

Files merge from low to high priority; later values replace duplicate keys. ERH declarations and macros affect all subsequent ERB parsing, so changing them requires a full reload.

Alias tables (`.als`) preserve first-definition precedence instead: canonical CSV names win over aliases, and the first definition of each alias wins across layers.

### Hot Reload

Hot reload rebuilds the files of the already selected package set. It does not silently add, remove, rename, enable, disable, or reorder collection members. If package membership or its selection signature changes, including a package version change, Brera keeps the current running program and asks you to reselect the project. This prevents a file change from switching the active extension selection mid-session.

## 5. In-game Editor

**Editor → Source** separates raw provider files from the effective source compiled by Brera. Project and extension sources retain their own providers even when they share a virtual path.

### Raw and In-memory Source

| View | Editor mode | Save target |
|------|-------------|-------------|
| Raw source | Raw source enabled | Verified local/WebDAV provider write |
| In-memory patched source | Raw source disabled | Transactional Worker reload |

**Apply temporarily** changes the in-memory source. **Save to source** writes the raw file through its local or WebDAV provider. HTTP sources and installed ZIPs are read-only.

Both modes compile the candidate and check compatibility with the suspended VM before committing. Incompatible edits leave the running VM and source unchanged. Provider writes are read back and verified. If a write or rollback cannot be verified, the editor warns and retains the attempt for reconciliation.

## 6. Source Patches

Source patches run after all files are loaded and before the ERB parser. They are intended for small compatibility fixes, translations, or adaptations that should not fork the original project.

Write each patch declaration on one top-level extension ERB line. Preprocessing conditions and enabled comment prefixes determine whether a declaration or function header is active. Conditional declarations are evaluated against the selected project's unpatched headers, configuration, and debug mode.

```erb
PATCH("old text", "new text")
PATCH("pattern", "replacement", "gi")

PATCHWITHFILENAME("ERB/TARGET\\.ERB$", "old", "new")
PATCHWITHFILENAME("TARGET\\.ERB$", "pattern", "replacement", "g")

PATCHBYFILENAME("ERB/TARGET\\.ERB$", "@TARGET\nPRINTL patched\nRETURN\n")
```

| Declaration | Effect |
|-------------|--------|
| `PATCH(pattern, replacement[, flags[, expected]])` | Regex replacement in every ERB source |
| `PATCHWITHFILENAME(filePattern, pattern, replacement[, flags[, expected]])` | Replacement only in matching paths |
| `PATCHBYFILENAME(filePattern, source[, expected])` | Replace the complete source of matching files |

Rules:

- trailing `;` comments are allowed; semicolons inside quoted arguments are preserved;
- omitted regex flags default to `g`;
- file patterns are case-insensitive;
- virtual paths use `/`;
- patches run by extension priority and declaration order;
- replacements use JavaScript regular-expression replacement syntax.

The optional last argument is a non-negative integer giving the exact number of matches across the combined sources. For example, `PATCH("old text", "new text", "g", 1)` requires exactly one match. Counts include identical replacements. Non-global replacements count the first match per file. Whole-file replacements count matched files. Without an expected count, a zero-match rule produces a warning and can be reviewed.

The report flags shared source and data paths, overlapping patch edits, potential ordinary function name conflicts and resource paths provided by more than one layer. Function names are estimated from patched source text. Conditional code and dynamic calls can make this estimate incomplete. A warning can describe an intentional override. Regular event handlers are excluded from function conflict warnings.

### Authoring Guidelines

- Use the narrowest practical file pattern and context.
- Include a function header or surrounding lines to avoid accidental matches in another game version.
- Replace a complete file only as a last resort.
- Add a smoke test that fails when a required patch no longer matches.

## 7. Async Task API

The primary VM already runs in a Web Worker. Use `ASYNC*` to submit a task-safe function to a separate worker pool.

Suitable workloads:

- path finding;
- large array searches and filters;
- map or table precomputation;
- string and data transformation.

Unsuitable workloads:

- console output or user input;
- save/load;
- file or UI mutation;
- event processing whose result depends on call order.

### Core API

```erb
@SYSTEM_TITLE
LOCAL = ASYNC("HEAVY_CALC", 100)
LOCAL:1 = ASYNCWAIT(LOCAL)
IF RESULT:2 == 2
  PRINTVL LOCAL:1
ELSE
  PRINTSL RESULTS
ENDIF
ASYNCRELEASE LOCAL
RETURN

@HEAVY_CALC(ARG)
#FUNCTION
#DIM SUM
FOR LOCAL, 0, ARG
  SUM += LOCAL
NEXT
RETURNF SUM
```

The example prints `4950`, the sum of 0 through 99. Use `ASYNCWAIT` for a numeric result and `ASYNCWAITS` for a `#FUNCTIONS` task returning a string. Both waits accept a timeout in milliseconds.

| API | Result or effect |
|-----|------------------|
| `ASYNC(name, args...)` | Submit a task and return its handle |
| `ASYNCSTART name, args...` | Command form; handle is stored in `RESULT` |
| `ASYNCREADY(handle)` | Return `1` for a terminal state |
| `ASYNCSTATUS(handle)` | Return the status code |
| `ASYNCWAIT(handle[, timeoutMs])` | Wait for a numeric result |
| `ASYNCWAITS(handle[, timeoutMs])` | Wait for a string result |
| `ASYNCCANCEL(handle)` | Return whether a cancellation request was accepted |
| `ASYNCRELEASE(handle)` | Release a completed handle and its retained result, returning `1`; return `0` while the task is active |
| `ASYNCERROR(handle)` | Return the error string and store it in `RESULTS` |

Status codes:

| Value | State |
|------:|-------|
| `0` | pending worker start acknowledgement |
| `1` | started and nonterminal, including an internal reload pause |
| `2` | done |
| `3` | error |
| `4` | cancelled |

Queued cancellation can complete immediately. Assigned tasks become terminal after the in-flight request ends and cancellation is acknowledged.

After `ASYNCWAIT` or `ASYNCWAITS`:

- `RESULT:1` is `1` on timeout;
- `RESULT:2` contains the current/final status;
- `RESULTS` contains an error message.

### Task Functions

A task receives an independent snapshot of the project and variables. Ordinary variables are not automatically shared with the main VM.

Each queued task snapshot is limited to 64 MiB. The pool's total retained snapshot budget is 64 MiB per available worker; admission happens before copying or queueing a snapshot. Snapshot storage is released after worker restore or task cancellation, independently of the smaller retained-task metadata budget.

Completed task handles retain their results for repeated reads. Use `ASYNCRELEASE` after the last read to return their storage to the 8 MiB retained-task budget. A released handle is unavailable to subsequent task operations.

Task parameter binding follows ordinary calls, including `CompatiFuncArgOptional` and callee-scoped defaults in formal order. A default may call a script function, but its evaluation cannot suspend for input or host effects; violations produce `E_EXPR_SUSPEND`. Reference parameters remain unsupported for tasks.

Forbidden operations include:

- `INPUT*`, `TINPUT*`, and `WAIT*`;
- `PRINT*`, `HTML_PRINT`, and `DRAWLINE`;
- `SAVE*`, `LOAD*`, and `PUTFORM`;
- file writes and UI operations;
- nested `ASYNC`.

The restriction also applies to functions called by the task. A violation finishes the task with the error state.

## 8. Shared Memory

Shared memory is a numeric buffer separate from erabasic variables. It is available only when the browser permits `SharedArrayBuffer`.

This normally requires an HTTP origin with `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp`. A standalone `file://` launch can therefore return `0` from `ASYNCMEMAVAILABLE()` even though ordinary worker execution remains available.

```erb
@SYSTEM_TITLE
IF ASYNCMEMAVAILABLE()
  LOCAL = ASYNCMEM(1024, "i32")
  LOCAL:1 = ASYNC("BUILD_TABLE", LOCAL)
  LOCAL:2 = ASYNCWAIT(LOCAL:1)
  IF RESULT:2 == 2
    PRINTVL ASYNCMEMGET(LOCAL, 10)
  ELSE
    PRINTSL RESULTS
  ENDIF
  ASYNCRELEASE LOCAL:1
  ASYNCMEMFREE LOCAL
ENDIF
RETURN

@BUILD_TABLE(ARG)
#FUNCTION
RETURNF ASYNCMEMSET(ARG, 10, 42)
```

With shared memory available, the task stores `42` at index 10 and the main VM prints it. Otherwise the example skips the task.

### Allocation and Inspection

| API | Meaning |
|-----|---------|
| `ASYNCMEMAVAILABLE()` | Return `1` if shared memory is available, otherwise `0` |
| `ASYNCMEM(size[, type])` | Allocate `i32`, `u32`, or `f64` elements |
| `ASYNCMEMSIZE(handle)` | Return element count |
| `ASYNCMEMFREE(handle)` | Release the current VM's handle |

The main runtime owns allocation and release. A task may inspect or mutate a handle passed as an argument, but attempting to allocate or free shared memory inside a task faults. One runtime may allocate at most 256 MiB across all buffers. Wait for tasks using a buffer to finish before freeing its handle.

### Atomic Operations

Atomic access is the default:

| API | Meaning |
|-----|---------|
| `ASYNCMEMGET(handle, index)` | Atomic read |
| `ASYNCMEMSET(handle, index, value)` | Atomic write; returns the value stored after element type conversion |
| `ASYNCMEMADD(handle, index, value)` | Atomic add; return the new value |
| `ASYNCMEMCAS(handle, index, expected, value)` | Compare-and-swap; return the old value |

`i32` and `u32` support Atomics. JavaScript Atomics do not support `f64`, so `f64` get/set uses direct access and add/CAS faults. Erabasic exposes only integer values, so values read from `f64` buffers are truncated to signed `i64`; NaN becomes zero, while infinities and out-of-range values saturate at the signed `i64` limits.

### Raw Operations

| API | Meaning |
|-----|---------|
| `ASYNCRAWGET(handle, index)` | Non-atomic read |
| `ASYNCRAWSET(handle, index, value)` | Non-atomic write |

Raw operations permit data races. Use them only with explicit ownership, such as one worker writing while the main VM waits for completion.

## 9. Saves and Task Lifetime

- Game saves and quick saves do not serialize running tasks.
- Quick save/load are rejected while tasks are pending or running; cancel them first.
- Shared-memory handles are not restored from saves.
- When the game halts or faults, Brera cancels its remaining tasks before releasing their shared memory. Tasks started independently by the host keep their buffers until they finish.
- Reloading the page invalidates all handles.
- Copy a completed result into an ordinary variable before saving it.
