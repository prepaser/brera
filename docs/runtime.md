# Runtime Architecture

Follow a project through [discovery](#project-discovery), [compilation](#loading-pipeline), [execution](#vm-boundary), [rendering](#console-rendering) and [input](#input-model). For state changes, see [saves](#save-model), [replay](#replay) and [hot reload](#hot-reload).

## Distribution

[Building Brera](development.md#builds) produces a self-contained `brera.html`. The user supplies the game through the [project selector](getting-started.md).

## Execution Topology

Brera executes erabasic exclusively through the Rust/Wasm workspace.

The Rust runtime model is shared by the compiler, VM, codecs, and Worker through `brera-model`. `brera-string` owns lossless ERA text serialization and `brera-regex` owns the UTF-16/.NET regex engine. `brera-core` remains the compatibility facade and owns parsing, lowering, linking, and runtime expression/form compilation; the VM still uses those compiler entry points for dynamic expressions.

```text
Browser main thread
  UI, directory picker, DOM console, audio, canvas, editor
       |
       | structured messages and RPC
       v
Persistent runtime worker
  project parser, program, VM, save codecs, virtual file system
       |
       +---- adaptive async worker pool
              extension ASYNC tasks
```

### Main Thread

The main thread owns browser-only facilities:

- project and extension selection;
- File System Access handles;
- DOM console and clickable choices;
- keyboard, pointer, clipboard, audio, and canvas;
- settings and editor windows;
- status display and INPUT bar animation.

Browser settings are stored in localStorage and IndexedDB with a monotonic `savedAt` value. Changes merge individual fields with the current record so other tabs retain unrelated edits. Either store can restore and persist settings while the other is unavailable. Pending localStorage changes reconcile with IndexedDB when it returns, including after a backward clock step. Edits made during restore are applied in order. Native settings compare against the current record when advancing `savedAt`. The settings panel reports restoration or persistence failures.

### Module Ownership

The public facades coordinate domain owners; mutable state stays with the component responsible for its lifetime.

| Owner | Responsibility |
|-------|----------------|
| `active-game.ts` / `launch-session.ts` / `runtime-host-adapter.ts` | Active runtime publication, session ownership, browser resources, and retryable teardown |
| `selection-operation.ts` / `launch-transaction.ts` | Selection cancellation, pause ownership, and pending launch commit/abort |
| `desktop-page.ts` | Desktop page identity, readiness, heartbeat and session rotation. The App clears its selections on rotation. |
| `reload-watch.ts` | Compares source receipts, extension membership, inventories and resources for initial launch and reload. Releases rejected workspaces. |
| `hot-reload-transaction.ts` | Coordinates VM suspension, host synchronization, resource commit and rollback |
| `session-operations.ts` | Orders source saves, reload, Quick Save/Load, replay import, and project publication by runtime owner |
| `replay-session.ts` | Owns recording preparation, capture, export, import, playback and cancellation. Validates each replay step. |
| `extension-manifest.ts`, `extension.ts`, `extension-patch.ts` | Package constraints, layer ordering and patch evaluation |
| `extension-panel.ts`, `extension-manager.ts`, `extension-library.ts`, `extension-zip.ts` | Loaded and pending packages, selection preferences, installed packages and ZIP import |
| `extension-runtime.ts`, `extension-report.ts` | Source ownership, overlay construction and launch review |
| `runtime-host-bridge.ts` | Host capability dispatch, cancellation, and host-side mutations |
| `runtime-async-state.ts` | Async task handles, budgets, snapshots, and cancellation |
| `project-file.ts` | Project file resolution, write overlays, and conditional writes |
| `provider-local.ts`, `provider-webdav.ts`, `provider-overlay.ts` | Provider-specific I/O and ownership behind the provider facade |
| `provider-webdav-state.ts` | WebDAV cleanup records, persistent storage and serialized updates |
| `idb.ts` | Database opening, late connection cleanup, and transaction completion; callers retain schema and failure policy |
| `compile-source-store.ts`, `compile-source-transfer.ts` | Immutable compile sessions, bounded source chunks, and ownership-aware cache cleanup |
| `editor-source-reader.ts` / `editor-source-session.ts` | Lazy raw-source access, reader ownership, and cancellable source/draft reads |
| `editor-source-types.ts` / `editor-source-helpers.ts` | Shared source contracts and source/bundle copying; reader and operation workspaces retain distinct requirements |
| `console-image-geometry.ts` | Frame placement and mirroring within the full logical image |
| `console-model-core.ts`, `console-snapshot.ts`, `console-html.ts`, `console-renderer.ts` | Console state, snapshots, HTML interpretation, and DOM rendering |
| `editor-state.ts` / `editor-source-operation.ts` | Debugger and draft state, plus source validation, reload, persistence, and rollback |

Async completion must verify its session or operation owner before applying state. An old operation must not clear a newer operation's busy flag. Failed persistent source writes roll the current VM back even when the write was canceled; detached sessions must never roll back the replacement session.

The host bridge classifies each request's effects and replacement policy. An unfinished display-line or sprite-state read or an `ASYNCWAIT` does not block project replacement. Creating a graphics buffer from a file can be canceled on replacement while remaining an ordered mutation of that session. Durable writes drain before replacement. Quick Load rejects an outstanding host request before restoring its snapshot.

Compilation-cache work shares the controller's operation cancellation signal. Superseding a load or reload stops its cache waits without deleting healthy cache data or running quota recovery. WebCrypto digests already in progress may finish internally, but their cancelled callers stop waiting and cannot publish the result. Shared database connections remain usable by other operations.

Editor identity and path indexes are cached by source-list identity. Source text edits reuse those indexes; replacing sources or metadata creates a new list. Renderer context is shared within a render, while invalidation retains separate scroll-pinning, resource-release, and rerender policies. Graphics and client-background caches share file decoding but keep their existing limits, eviction, and bitmap ownership rules.

Home holds a pause for the active game until the player returns or starts another project. A folder picker takes its own pause before Home releases its hold. Cancelling the picker or preparing a selection cannot start the timer while Home remains open.

A new picker epoch cancels pending launch work and preserves the established runtime. Launch continuation checks and runtime event ownership are separate. Quick restore rollback checks runtime ownership even when opening a picker has invalidated the captured session used for normal UI and save commits.

The Rust compiler uses explicit source, link, body, and assembly phases in `compiler_phases.rs`. Phase boundaries move ownership rather than retaining additional project-wide source or IR copies. The Wasm ABI separates wire types, compile orchestration, codec conversion, and runtime dispatch. Native and Wasm save conversion share codec logic while keeping owned decoding paths owned.

Sparse array storage distinguishes explicit cells from saved default extents and current declaration defaults. Array growth does not extend a saved default into newly added cells. Character operations and call-frame transitions move this state together with explicit cells. Binary-save encoding traverses the effective values without allocating a dense intermediate array.

### Persistent Runtime Worker

One worker owns the active project and VM. It receives source descriptors from the host, loads and parses the project, executes entry points, and emits batched console operations.

Graphics pixel reads can transfer one bounded 256×256 RGBA tile to the Worker. Subsequent buffer-existence and pixel checks use that tile until another host operation or lifecycle transition invalidates it. The Worker limits each batch by the execution budget and elapsed time, and forwards every cached host exchange to recording hooks in order. Replay and custom hooks can disable the cache.

Compilation proceeds through preprocessed source, parsed AST, typed HIR, linking, bytecode lowering, and verification. HIR fixes numeric function and builtin IDs, declarations, event metadata, source provenance, command argument boundaries, and typed print, graphics, and input command families before the linker constructs dispatch chains. Calls, local jumps, and returns also carry typed dynamic-target, missing-target, tail-call, and return-kind semantics. The same layer classifies `TRY*LIST` blocks, catch boundaries, and `BEGIN` system phases, plus `PRINTDATA` and `STRDATA` block tokens. The bytecode compiler consumes that lowered representation instead of reparsing source lines.

The host and mandatory Worker communicate using protocol version 1. Failure to create the Worker is a startup error because running the VM on the UI thread would change responsiveness and input timing.

Packets transfer the final buffer from a fresh, never-reused MessagePack encoder. This follows the [encodeSharedRef ownership contract](https://github.com/msgpack/msgpack-javascript/blob/main/_autodocs/api-reference/Encoder.md). Large projects stream fingerprint input in bounded chunks through [incremental SHA-256](https://github.com/paulmillr/noble-hashes/blob/main/README.md), without assembling a project-sized packet. Small inputs use WebCrypto; both paths produce the same digest for the same fingerprint input.

The optional `jitEnabled` field on `run` and `taskRun` selects JIT execution for that slice. Omitting it selects the interpreter. The controller reads `RuntimeOptions.jitEnabled` before dispatch so the setting follows a session through a restore or a worker replacement. See [JIT profiling and comparison](development.md#experimental-wasm-jit).

### Async Worker Pool

Brera extension tasks run in a separate adaptive pool. Pool size is selected from available parallelism and workload; it is not a user setting. Tasks communicate through serialized snapshots and explicitly declared shared memory, never through the live VM object.

Idle and compiling Workers receive the current shared-memory registry before starting a task. Executing Workers receive revisioned additions and removals. A revision mismatch triggers a full synchronization. Freeing a buffer clears outdated descriptors from idle Workers so they release their references.

The public runtime object is a frozen facade containing `load`, `start`, `submitInput`, `inspect`, `stop`, and `dispose`. Worker transport, compiler state, snapshots, and mutable VM stores are not reachable through the public API.

`inspect()` returns all variable names and a sample of up to 32 indexed entries per array. The editor requests pages with `inspect(targets, { offset, limit, filters })`. A zero limit skips variable enumeration. A fully indexed numeric key reads the cell directly. Other terms filter sampled names and indices. The VM emits direct matches first, removes duplicate matches and then applies the offset. The response identifies read-only rows in `readOnlyVariables`. Paged results include `hasMoreVariables`, and explicit draft targets remain available independently of the page. Debugger pauses capture full snapshots for the changed-variable view.

`inspect()` also returns compatibility approximations accumulated by the VM. Each entry contains the builtin name, stable reason, source span, and invocation count. Equal events are aggregated, are not part of game save state, and are never printed to the game console. The editor Diagnostics tab presents these events beside compiler diagnostics.

### Worker Bootstrap

The default worker requests the embedded `#brera-wasm` asset once during startup. The UI transport base64-decodes and transfers the opaque bytes unchanged; the Worker recognizes the gzip signature and uses `DecompressionStream("gzip")` to expand the module incrementally, stopping if output exceeds 64 MiB before instantiation. Raw Wasm bootstrap bytes remain accepted for compatibility. This does not change the MessagePack protocol. Custom self-contained `workerSource` implementations may still report readiness without requesting this asset.

## Virtual File System

Every backend exposes normalized project-relative paths:

```text
ERB/SYSTEM.ERB
CSV/VariableSize.csv
sav/save00.sav
resources/title.png
```

Paths use `/`, reject traversal outside the root, and are matched case-insensitively where ERA projects require it.

Source receipts use deterministic physical-path ordering, including for distinct Unicode spellings that compare equally in a locale. Path traversal prefers exact spelling at each directory level. Multiple case-insensitive matches without an exact match are ambiguous. Persisted path identity uses the existing non-expanding lowercase key, preserving U+0130. Unambiguous lookup additionally recognizes sigma-equivalent spellings without merging their persisted or destructive-cleanup identities. An extension replaces a lower-layer entry with the same case-folded path; distinct spellings within the selected provider remain addressable. An empty extension must not change the physical file selected by an exact-case resource request.

Extension-overlay recovery uses conditional or ownership-aware provider mutations. Initial recovery shares the 30-second initialization deadline and can retry after a transient failure. A failed equal-content mutation preserves the previous layer's authority; an uncertain mutation retains its reservation for reconciliation. Directory lookups and listings use indexed or batched state reads. A custom provider with only unconditional writes cannot guarantee rollback after overlay-state persistence fails.

Writes remove physical case aliases. Save import and `OUTPUTLOG` check the original contents and the set of aliases before replacing a file. An unchanged single file can be renamed by case. If another spelling appears or an alias changes, the operation stops. Removing aliases requires conditional deletion on the backing provider. A conflict during cleanup leaves the primary write in place and reports the incomplete cleanup. Memory-only writes leave physical files untouched.

### Local Folder

`FileSystemDirectoryHandle` provides reads, writes, enumeration, and metadata. The handle may be retained in IndexedDB, but permission must be checked again before use.

### ZIP Games

IndexedDB stores the compressed archive in `brera-game-library`. A content digest and the selected root identify repeat imports. A separate game ID survives explicit updates and scopes writes in `brera-zip-writes`. Removing the archive keeps the ID and saved changes. When a dedicated external directory is selected, file contents are written there and the browser remembers the directory handle and deletions.

The ZIP provider combines the archive directory with overrides and deletion markers. Launch reads share bounded ranges for adjacent sources. Sparse entries and large files use individual reads. The reader yields between batches so loading progress and cancellation remain responsive. It verifies entry size and CRC when reading stored or deflated entries. Source verification can reuse a digest for an unchanged immutable entry. Resource inventory uses the archive digest and entry path, allowing unused images and audio to stay compressed. Replacing the archive can change a replay fingerprint even when a particular resource is unchanged.

Game archives support single-disk ZIP files up to 1 GiB compressed and 2 GiB expanded, subject to browser storage and project limits. ZIP64 and encrypted entries are unsupported. Use UTF-8 filenames for reliable results. For unmarked legacy filenames, Brera tries UTF-8, then Shift JIS, then EUC-KR.

### HTTP Directory Listing

Brera parses common directory-index formats and resolves discovered links against the selected root. HTTP is read-only unless the endpoint also exposes WebDAV.

Large static projects can provide `.brera-project.msgpack` and `.brera-project.json` at the project root. The MessagePack source pack avoids both recursive enumeration and one HTTP request per source file. The JSON index avoids recursive enumeration when the pack is unavailable. See [Project source indexes](development.md#project-source-indexes) for generation and publication.

The JSON version 1 format is a UTF-8 object with normalized project-relative paths. The MessagePack version 1 format contains the same paths paired with their binary source data as `{version: 1, files: [{path, data}]}`. The pack contains only ERB, ERH, CSV, ALS, ERD, and runtime configuration inputs, including the supported `default.config` and `fixed.config` fallbacks. Graphics, audio, fonts, and saves remain separate HTTP resources. Version 1 artifact paths use forward slashes and valid UTF-8. Duplicate, non-normalized, or invalid paths reject the artifact. If a physical source filename contains a backslash, rename it and regenerate the artifacts.

```json
{"version":1,"files":["CSV/GAMEBASE.CSV","ERB/SYSTEM.ERB"]}
```

Brera tries the source pack, then the JSON index, then ordinary directory listings. When an artifact supplies the source inventory, startup and reload verify that artifact and any indexed source files without enumerating unrelated directories. Resource discovery still checks the resource roots. Loose sources, indexes and packs choose configuration files by exact full path first, then an unambiguous case-insensitive match. Invalid manifests reject the project instead of silently loading a different source set.

Hot reload uses strong HTTP validators for unchanged child packs in extension collections. The validator cache covers a project's full admitted source and resource inventories, with room for artifact and manifest lookups.

Resource revision reads through an extension overlay use the winning provider's receipts and retain verified sizes across HTTP 304 responses. Independent resource reads share the overlay's read authority. Writes wait for that authority to drain and retain exclusive reconciliation of written entries and tombstones. Folders selected in the browser or desktop player use **Local resource poll** for resources, including those in local extensions. The default is 30 seconds. Other HTTP and WebDAV locations use the source polling interval. Reload publication and replay identity checks still verify resource content without the polling cache.

### WebDAV

`PROPFIND` enumerates files and directories. `GET` reads and `PUT` writes. Servers must permit the required methods and CORS headers.

### Memory Overlay

The overlay is a write layer above any backend:

```text
read(path):
  overlay[path] if present
  otherwise backend.read(path)

write(path, data):
  overlay[path] when memory-only writes are enabled
  otherwise backend.write(path, data)
```

Deleting an overlay entry reveals the backing file again. A page reload clears session memory unless the relevant data was separately stored in browser storage. Overlay rollback depends on the provider’s conditional or ownership-aware mutation support; unconditional custom providers cannot guarantee it.

### Native File Maintenance

Native launchers stage uploads before acquiring a cross-process lock and then a per-root lock. This serializes publication and recovery across overlapping roots and unrelated roots in the same namespace. Unix locks the filesystem root directory. Windows uses a global mutex with synchronization and mutex-state access. External programs can still modify files independently.

New destinations require atomic no-replace support. Atomic replacement preserves basic mode bits where supported. Extended ACLs and attributes may change.

HEAD, 304 and short single-range responses avoid buffering the whole file. Other reads capture an immutable snapshot after identity checks, outside the server-wide lock. Reads check for cancellation between chunks.

DELETE scans at most 64 parent entries within a soft 20 ms budget. The background runner resumes unfinished scans and combines overlapping work. Recovery checks for the mutation itself run synchronously.

Maintenance starts after 500 ms and yields between 20 ms batches. It reads up to 64 entries at a time outside the server-wide mutex and closes pending descriptors on shutdown.

Mutations validate the full parent path before cleanup or replacement and verify file identity immediately before unlinking. An incomplete scan for aliases to private files returns a retryable HTTP 503 after two seconds or 100,000 entries.

On macOS, local APFS capture can verify the file change time. On Windows, local NTFS capture can hold a read handle that excludes new writers during the copy. It releases that handle before sending the response. The launcher verifies the content digest again when those platform checks are unavailable, including when a Windows writer already holds the file.

The native launcher limits each WebDAV directory listing to 100,000 entries and 4 MiB of XML. The browser also limits a single listing to 4 MiB. Encoded paths can reach the byte limit well before the project scan limit of 20,000 files. If a native listing is too large, split that directory where the game permits it.

WebDAV listings reuse a verified parent directory handle across children and revalidate parent and private-alias identity before returning the result. Conditional GET retains a bounded set of size and byte samples from successful full snapshots. When a known validator's sample differs, the launcher can capture the response body in one pass. Other conditional requests verify a small window first. Any full response uses the hash of its captured bytes.

## Project Discovery

The local folder picker checks the selected directory first, then its children and grandchildren. Discovery stops at each game root. A single match is selected automatically. Multiple matches appear as relative paths in the game picker. The browser uses the chosen directory handle and the desktop app mounts the chosen game separately. Recent projects, restarts, URLs and the standalone player already identify one project and bypass library discovery. Manual selection waits for **Start game** before replacing the active runtime. **Recent launches** starts a recorded combination directly.

The scanner tries a source pack, then an index, then directory enumeration. For loose files it reads runtime configuration before applying `SearchSubdirectory` and `SortWithFilename`. When `ERB/` or `CSV/` exists, those are the standard source roots. The scan skips save, cache, and version-control directories and uses bounded concurrency and stable ordering across providers.

The loading status and scenario watchdog use directory, file and transfer progress during discovery and revision checks. Provider callbacks report transferred byte deltas. A zero-byte update marks a completed revision unit. HTTP revision checks use at most eight concurrent reads and hash content when no strong ETag is available.

Selection leases cover URL detection through launch. The initial WebDAV probe has a 30-second deadline. Compilation has a separate lifetime. Cancelling a selection aborts pending I/O and ignores late results. Brera resumes the previous runtime and input timer if they are still available, or returns to selection.

Only successful startup commits a new session. Launch cleanup checks session ownership. A prepared replacement can interrupt an ordinary `AWAIT` timer but waits for persistent host mutations to reach a safe boundary.

## Loading Pipeline

The order is compatibility-sensitive:

1. enumerate and normalize project files;
2. decode text, including Shift_JIS fallback;
3. read `GameBase.csv` and configuration;
4. load ERH declarations and macros;
5. load CSV tables, rename tables, and character templates;
6. construct the extension overlay;
7. apply `PATCHBYFILENAME`;
8. apply `PATCHWITHFILENAME` and `PATCH`;
9. parse the resulting in-memory ERB source;
10. build function/event indices and optimization metadata;
11. create the VM and enter the title process.

Native and Worker compilers share one compile-session model. Discovery records ordered source descriptors as path/layer records; parallel arrays are constructed only when assembling a `Program`. The header pass rereads each source to retain only global declarations and function signatures, and the body pass rereads and compiles one source at a time. Source text, parsed bodies, and HIR bodies are released after their bytecode is linked. The editor workspace, rather than the Wasm program, owns raw and patched source text.

The native checker applies the remaining decoded-source byte budget as it reads each source. UTF-16 and UTF-32 sources are decoded in blocks. The retained strings provide the same input to both compiler passes.

Wasm forwards sampled `discovery`, `headers`, `bodies`, `link`, and `verify` progress through the Worker. Large projects therefore keep the loading UI and scenario watchdog active without running compiler work on the main thread. In-memory providers transfer each source's ownership on its final body read, avoiding a second retained project-wide source copy.

`IgnoreCase` controls script identifiers, not CSV/ERD name keys or translation keys. Those keys retain their original spelling and use exact matching. ERD index-file stems are matched to declarations with non-expanding case-insensitive casing; their declaration-and-dimension dictionary keys remain exact. The compiled Program retains separate CSV-primary and ERD provenance for `GETNUMB`; it participates in artifact identity and hot-reload layout compatibility. Dynamic expressions and Editor REPL evaluation use the same project binding settings as compiled code. `SearchSubdirectory` and `SortWithFilename` are resolved before source discovery and ordering; ERD definitions and `VarExt.csv` follow their separate recursive discovery rules.

Parameters targeting `ARG`, `ARGS`, or non-reference private variables have implicit type defaults (`0` or `""`) unless an explicit parameter default is supplied. Other global variables and the implicit `LOCAL`/`LOCALS` arrays remain subject to `CompatiFuncArgOptional`; reference parameters remain required. Dynamic private header declarations initialize before argument binding and can suspend for host builtins, but cannot call script functions. Each initializer value is written before evaluating the next, with progress preserved across suspension and snapshots. Body `VARI` expressions retain resumable evaluation; `VARS` initializers remain string literals.

Formal parameter targets must be writable; constants and computed variables are rejected. A non-character array passed to a `REF` formal binds the entire array, even when written with an element index; that index expression is not evaluated. Explicit argument expressions run in the caller before binding. Brera's runtime-expression defaults run in the callee after explicit arguments are bound, in formal parameter order, so a later default can read an earlier supplied or defaulted parameter. This extends the source runtime's constant-default syntax.

`LOCAL@function`, `LOCALS@function`, `ARG@function`, and `ARGS@function` refer to the named function's standard arrays, including before that function is called. Unqualified references inside that function use the same storage. Standard arrays persist across calls; private `DYNAMIC` declarations retain their separate frame-scoped behavior. Variable and function name case policies apply independently to qualified references. Editor source locations use the compiled runtime's source IDs rather than assuming that its source order matches the workspace.

Literal output, `DATA`, and custom rule patterns preserve macro names as text. Formatted output and background-image arguments expand macros only in embedded expressions and conditional predicates, including nested forms; literal branches remain unchanged. Dynamic call/jump targets, `FUNC` targets, and non-timed string-input defaults use the same form rules, while their remaining arguments retain expression expansion. Formatted argument boundaries exclude separators inside embedded expressions or conditional branches. Assignment right-hand sides defer expansion until the target type is resolved: plain string assignments use form rules, while numeric, compound, and explicit string-expression assignments use expression rules.

The fixed English Anchor `*_TR.csv` tables and `TRChara*.csv` files enable translation without a separate compatibility profile. Character overrides apply while templates load; name translation, formatted output, and string-length evaluation use the source runtime's translation context. Translation history belongs to the VM, survives snapshots, and is copied into isolated async tasks without merging task changes back into the parent.

The browser uses the same resumable compiler as the native CLI. Wasm requests the next source; the main thread supplies immutable, checksummed UTF-16 chunks of at most 4 MiB. Up to 32 small files share one 4 MiB read-ahead batch; at most one batch is in flight and at most 4 MiB is prefetched beside the active chunk. Compilation progress reports completed work rather than a synthetic heartbeat. Older worker protocols are rejected while public `RuntimeController.load()` remains unchanged.

The final source supply reports body completion before assembly, then emits linking and verification progress directly as those phases run. Verifier error isolation resolves diagnostic spans in one instruction traversal while preserving the first callable owner and diagnostic order.

Launch diagnostics are buffered until the editor attaches. A prepared replacement releases its pending diagnostics after publication. The editor replaces its diagnostics only after a reload succeeds.

Initial loading compares the scan's receipts, inventory, extension manifests, and resources with one verification pass. Unchanged sources reuse the scanned bundle. Concurrent changes trigger at most three stable rebuild attempts. Effective pack/index/loose-file precedence is preserved during verification.

### Resource Inventory and Limits

Raw project input is limited to 256 MiB; decoded source transport and compiler preprocessing are limited to 512 MiB. Resource revision hashing is limited to 1 GiB across discovered resource files, while individual resource read limits remain unchanged.

The current revision inventories files of every suffix under `resources`, `sound`, and `font`, excluding directories named `.git`, `.svn`, `node_modules`, `sav`, `save`, `private`, `cache`, or `temp`. It allows at most 256 directories and 4,096 files and uses deterministic ordinal UTF-16 path order. Sprite declarations and project fonts use the same exclusions during discovery.

Project fonts register OpenType localized and legacy family names as additional aliases. Additional aliases have a budget of 512 faces and 256 MiB of weighted source bytes. Each accepted file retains its primary family when the extra alias budget is exhausted. Regular files named like a skipped directory remain eligible. Verified per-path sizes count against the total even on HTTP 304 responses.

Compiler limits are 200,000 functions, 1,000,000 variables, and 8,000,000 instructions.

HTTP packs retain their 64 MiB limit: oversized packs fall back to index or loose files, while malformed packs remain errors. These limits apply by default in browser and desktop builds.

### Runtime Configuration

Runtime configuration is layered in Emuera order: `_default.config`, `emuera.config`, then `_fixed.config`. Later values override earlier values.

The resulting typed configuration controls `_Rename.csv`, `_Replace.csv`, ERD, SP characters, VARSIZE dimension numbering, and the CP932/949/936/950 byte semantics used by non-Unicode string operations. `SystemSaveInBinary` selects binary or Emuera 1808 text saves. `SystemSaveInUTF8` selects UTF-8 BOM rather than Shift_JIS for legacy Emuera-compatible text output; the active EmuEE profile always writes UTF-8 BOM text saves. With text saves selected, global character `SAVEDATA` and multidimensional string `SAVEDATA` declarations are compile errors. Diagnostics point to the declaration instead of deferring failure until a save command runs. VarExt MAP, XML, and DataTable objects are binary-only and are omitted from text saves.

Numeric configuration booleans and Int32 settings reject values outside signed 32-bit range. `LastKey`, `pbandDef`, and `RelationDef` retain their signed 64-bit range. BAR character settings require one UTF-16 code unit; invalid supplementary characters leave the prior value unchanged.

String configuration values retain everything after the first `:`, including later colons. GameBase rows follow the engine's comma-separated field rule: only the second field is consumed, without CSV quote decoding, and later fields are ignored.

Brera currently exposes only the `emuee` compatibility profile. The wire name is `emuEe`; other profile names are rejected during bundle decoding. `spec/compatibility.json` is the canonical profile and feature-fault registry. Unknown, unavailable, or unfinished global language features halt compilation with a stable diagnostic code and source span. Function-local errors use the isolation policy below. Deterministic fork syntax accepted by the compiler is listed in `spec/compatibility.json`; every rule is project-independent and records its source fixture and approximation reason.

Malformed function headers are project-level parse errors, including disallowed whitespace in a header. They must not be attributed to the preceding function's body.

Source patches are textual and apply before parsing, so they affect parser input, line maps, and hot-reload hashes.

### Title Process

`SYSTEM_TITLE` is the only user-defined title entry point. When it is absent, the VM runs the EmuEE default title process instead of treating `START` as an implicit entry point:

1. reset console style and render GameBase title metadata;
2. offer the configured new-game and load-game choices;
3. for a new game, reset runtime data, add CSV character 0 and a positive `DEFAULTCHARA`, then dispatch the required `EVENTFIRST` event;
4. for loading, call `TITLE_LOADGAME` when defined or open the default save menu;
5. return to the title after a custom load function returns or the default load menu is cancelled.

This system process is part of snapshots, including an outstanding title or load-menu input generation. `@START` remains an ordinary function and is never executed merely because `SYSTEM_TITLE` is absent.

### Load Reporting

The worker resolves the console settings and loading label together before compilation. Brera sizes the console and shows the disabled input bar before drawing the label. The Emuera loading label occupies one game-visible line. Brera sends compilation statistics through `RuntimeOptions.onLoadReport` to the toolbar. They do not affect `CLEARLINE`, `LINECOUNT` or console snapshots, even when a snapshot precedes the first run.

The report includes source size and count, callable and total functions, instruction count, cache hits and runtime load time. Timing covers cache lookup, transfer and compilation or artifact decoding. It excludes folder discovery and asset loading.

The toolbar clears the report at the next status change. A successful hot reload updates the stored report. A rejected reload keeps the previous data.

During a local scan, Brera uses the handles returned by folder enumeration for nested listings and source reads. It reads up to eight small files (128 KiB each or less) together. A slow open or slow small-file read disables grouping for the rest of that pass so individual reads can proceed in parallel. Verification lists the folders again and opens each file through the fresh handles. Counts refer to the scan in progress and restart for extensions and retries.

For slow local launches with at least 128 files, Brera compares throughput at different levels of concurrency using files already needed for the scan. It starts with up to 16 concurrent reads and tries four, then one if four improved throughput. It lowers the limit only when time per completed file falls by at least 20%. The comparison skips batches dominated by cache hits and preserves source order.

**Launch timings** is off by default. When enabled, Settings shows a local report for the latest launch. Only the preference is saved. The report contains timings, counts, sizes, provider type and cache status. It omits project paths, URLs and game text.

The first number on each stage line is elapsed time in milliseconds since launch began. Durations follow the stage name. Stages overlap, so their durations do not add up to the total. A project switch validates the new program before disposing the current one. On a fresh launch, compilation or cache restoration can run alongside the replay fingerprint and console font preparation.

For local folders, **Mean per file** shows the average time spent opening a file (**open**) and waiting for its bytes, including time waiting for a group to fill (**data**). Cache hits contribute zero to the data wait. These averages cover the source scan and exclude decoding, hashing, loading the cache and the separate verification pass. **Local sources** summarizes that scan. **Local resources** covers resource checks across launch scans. Both show file checks, cache hits, bytes read and cumulative open and data waits. Concurrent waits can overlap.

**Worker send** shows the request packet size. Streamed sources travel separately. Cached loads break down the Worker time into request decoding, program decoding, verification and installation. The round trip also includes scheduling and transfer. **First input** marks the first VM input request. **Rendered** samples a subsequent animation frame after font readiness. A hidden tab can delay that frame.

### Partial Compilation

Global declarations, ERH syntax, and preprocessor failures remain load-fatal. With `CompatiErrorLine` disabled, an error confined to a function body excludes that complete function and emits `W_FUNCTION_SKIPPED`. When enabled, supported invalid statements remain as execution-time faults; invalid declarations and structural errors still isolate the function. Excluded event handlers do not enter dispatch chains, and direct or formed calls to an excluded function follow ordinary missing-target semantics. Diagnostics and `inspect()` retain the original errors and source spans.

Expression calls also reject excluded functions with `E_CALL_SKIPPED`, before evaluating their arguments. Target validation is shared with statement calls; expression return-type checks remain specific to expression calls.

## Local Source Cache

During launch, Brera reuses local source and configuration bytes when the folder, relative path, byte length and positive modification timestamp match. This applies to the initial scan and its verification. Hot Reload, Editor reads and save checks still read the original files. Resources and saves stay outside the source cache.

Within one launch, local resource verification reopens each file and can reuse its digest if the size and positive modification time match. A replacement preserving both values during launch can escape detection. The next launch starts with fresh resource digests. Replay verification and Hot Reload do not reuse this launch cache.

IndexedDB stores up to four folder snapshots with up to 64 MiB of source bytes each. Multiple packages under a shared root use the same snapshot. The cache favors smaller files to reduce file opens that require a body read. Files beyond the limit and files without a usable timestamp are read directly. Launch verification can reuse a digest when it receives the same cached bytes from the scan. Without durable folder identity or browser storage, reuse is limited to the current launch.

Long scans save completed reads in the background. The first update is eligible after 15 seconds. Further updates require another 15 seconds and twice as many new files as at the previous update. Cancelling also queues any outstanding changes. Partial updates preserve previously cached files the scan has yet to reach, within the same storage budget. The next launch still checks file metadata and folder membership.

An external edit that preserves both size and modification time can leave cached content stale. **Settings → Runtime → Local source cache → Clear** removes the stored snapshots. Start the game again to read the original files.

## Compiled Program Cache

Compiled programs are cached in IndexedDB. The cache key combines the optimized Wasm hash with a SHA-256 digest of the complete program bundle and project data files. Wasm decodes and verifies cached bytecode before execution. Corrupt or incompatible entries trigger recompilation.

Brera starts writing the program cache after one second at an untimed input prompt or after the VM halts. At timed prompts it can use part of the wait, leaving at least 100 ms of headroom before starting each request. Very short waits skip cache work. Opening Home pauses new requests. Returning to the game resumes the pending entry. Hot Reload switches to the new program after the transaction finalizes. Rejected candidates never enter the cache.

The worker splits metadata into field groups and large arrays into batches. Each code block holds up to 4,096 instructions. Input can run between requests. The browser commits the completed artifact in one transaction. Entries that exceed the initial estimate can still qualify if the live Wasm memory and the actual encoded entry fit within 512 MiB together. The entire cache holds at most 512 MiB. Async workers read their generation’s immutable Blob on demand, even if the cache entry has since been evicted.

The program cache is independent of game saves and quick continuations. During an idle, untimed input wait, the worker prepares the compatibility fingerprint for Quick Save in short batches. Saving before this finishes computes the remaining portion synchronously.

Artifact verification requires callable entry and dispatch functions while preserving isolation of skipped functions. Loads that reuse compiled bytecode refresh project data warnings from the current files and retain compiler diagnostics.

Each load or reload owns its cache cancellation signal. Superseding operations stop pending hash and cache waits, prevent stale writes from committing, and leave an already runnable VM intact when cache persistence fails. A rejected reload resumes deferred artifact storage for the unchanged program. Source text must contain valid Unicode before cache lookup, so UTF-8 replacement cannot alias an invalid source to a cached program.

## Raw and Executed Source

Brera keeps two source views:

- **raw source** is the project or extension file that can be written back;
- **in-memory source** is the raw source after overlays and source patches.

The Editor also exposes raw files omitted by lazy loading, including shadowed `_T.ERB` companions.

The parser consumes in-memory source. The editor labels which view it shows. Large-source drafts retain the editor document until a source operation needs its text. Saving raw source rebuilds overlays, reapplies extension patches, validates hot reload compatibility, writes through the source's owning provider, and verifies the readback. Saving a temporary in-memory edit never overwrites provider files. Project and extension providers remain independent.

When a project has no extensions and the program retains the original text, the editor reuses those strings across saves. Patched or temporarily edited text can differ from the original, so the editor keeps an independent source reader for those cases. Reads preserve file order and run in batches of up to eight files and 16 MiB of UTF-16 text. Larger files are read individually.

Hot reload hashes raw inputs and patched sources and watches the file inventory for additions and removals. The editor reads raw text lazily from an immutable session. Compilation and unpatched editor views share the accepted bundle's source strings.

Separate raw or overlaid sessions use the following storage.

| Condition | Storage |
|---|---|
| Up to 64 MiB | Memory |
| Larger session with IndexedDB and Web Locks | IndexedDB, with session locks protecting live tabs during orphan cleanup |
| IndexedDB or session locking unavailable for a large session | Document-owned UTF-16 Blob chunks |

Cancelling a read stops further chunks for that reader. Closing the session releases its Blob references. Unmarked IndexedDB sessions are retained.

## VM Boundary

The VM owns:

- global, local, character, and private variables;
- function frames, labels, loops, and event dispatch;
- input requests and continuations;
- random state;
- DATA/PRINTDATA state;
- XML/DataTable logical state;
- game-facing file operations.

The VM separates forkable game data in `VmDataState` from execution control and local caches. Async tasks clone that data, including sparse defaults, but start with independent input, output, continuations, and debugger state. Snapshot and save wire types remain separate from these internal structures.

Pool-owned async snapshots transfer their data into the task VM instead of retaining a second full source VM. Public task forks still isolate their source. Shared-memory host responses yield after bounded batches so cancellation and reload pause can reach a request boundary.

Host effects cross the typed Worker protocol as explicit RPCs. The VM does not access the DOM, browser pickers, or clipboard directly.

Function-name lookup and array-search caches retain at most 4096 entries, with key budgets of 1 MiB and 4 MiB respectively. Keys larger than 64 KiB are not cached. Reaching a budget clears the cache and continues the lookup; it does not fault script execution.

Regex, dynamic-expression, and dynamic-FORM caches also retain at most 4096 entries and replace entries when full. Pattern and source length limits still apply. Dynamic compilation keeps its interned IDs stable for cached and suspended expressions and rolls back interner changes on failed compilation. The separate 65,536 runtime-string limit still applies. When no expression is pending, version 1 snapshots can omit an oversized unused dynamic-string suffix without changing the live VM or cache IDs. The explicit Quick Save size limit still applies. Plain variable watches do not clone the complete VM merely to read their current value.

Creation and data reset share the engine defaults: `ASSI[0] = -1`, `TARGET[0] = 1`, `EJAC[0] = 10000`, and `LASTLOAD_NO`/`LASTLOAD_VERSION = -1`. Other array elements retain their declared defaults. Function introspection and enumeration return the source spelling, independently of lookup case policy. `RAND` is a pseudo-variable and has no `VARSIZE`.

Graphics buffers, sprite positions and animation clocks, client backgrounds, and audio playback belong to the host, not the VM continuation.

erabasic integers are signed 64-bit values. JavaScript `number` is used only when the value is safely representable or when Emuera itself defines floating-point intermediate behavior. Larger integers use exact internal representation and must not pass through `Number`.

`COUNT` is shared across function calls, including expression functions and `CALLFORM`. A helper reads the caller's current repeat index, and writes or nested `REPEAT` loops change that same counter. It is not a call-local variable.

Brera evaluates XPath in `brera-vm/src/xpath` over the `sxd-document` DOM. Named XML objects can resolve simple paths directly against arena IDs. General queries preserve axis order through positional predicates, then merge results in document order. XPath runs against coalesced text nodes, while XML projection and mutation retain the original CDATA boundaries.

Named XML reads and mutations reuse up to 16 nonserialized arenas within a shared 64 MiB budget. A small mutation copies only the affected node chunks. Validated scalar attribute changes reuse structural validation before producing the updated XML. Replacing document data invalidates its arena. XML depth includes retained leaf nodes and attributes. Browser/Wasm execution admits up to 512 levels. Native execution retains the 8192-level limit. Deeper input reports an XML budget error before recursive parsing.

### Training Callbacks

`BEGIN TRAIN` invokes `EVENTTRAIN` once. Subsequent command completions return to `NEXTCOM` routing or menu display without repeating initialization. A successful `COMxx` runs `SOURCE_CHECK` and `EVENTCOMEND`; a failed `COMxx` or an auxiliary `USERCOM` input skips both callbacks. `DOTRAIN` still enters the real command path. Temporary completion output retries input without rebuilding the menu, and a completed `CALLTRAIN` batch invokes `CALLTRAINEND` before returning to normal routing.

Automatic `CALLTRAIN` commands emit the source runtime's default progress and unavailable-command messages as single-line output. Display suppression still applies, and ordinary manual input does not emit automatic-command messages.

### Host-managed Termination

The Worker protocol carries the terminal `quit` event with `restart` and `confirm` flags. The VM flushes preceding output, becomes halted, and never resumes instructions following the exit command. The controller exposes an `exiting` lifecycle state and rejects input, snapshots, restores, reloads, and debugger mutations until disposal. Raw API consumers receive the event and own the host action; the VM does not close windows or spawn processes.

The browser UI defers exit handling until the project launch transaction commits. Restart captures the active project's provider and loaded extension, not a pending selector choice. Native hosts validate remembered directory identities or HTTP(S) URLs and pass this bounded selection context to a new instance of the same executable. Selected local directories are passed privately to the child so concurrent history changes cannot evict them during restart. The child removes the path values from its environment before opening the UI. Game memory is not transferred. Replays never execute host exit actions; their private, ownership-checked rollback can restore the pre-replay checkpoint even after a terminal quit.

The native restart context is limited to 16 KiB of JSON, checked on receipt and after native encoding. Each selected package contributes its path, ID and priority. Display names come from the reopened manifests. An explicit empty selection disables all packages in that source. An omitted selection uses the source defaults.

The native restart prompt stays available if host mutation draining, settings persistence, or process launch fails. A retry flushes any pending settings again. The old session is disposed after the native bridge accepts the restart.

### Host Measurements

`GETMEMORYUSAGE` reports the sum of resident working-set bytes for the native application and its owned WebView descendants. Shared resident pages count once per process. Linux verifies process identities across two `/proc` snapshots; Windows verifies creation times and requires an owned WebView2 tree without another application instance sharing its profile. Ambiguous ownership, unsupported platforms, and ordinary browser hosts return an explicit error. The host never substitutes its Go heap, JavaScript heap, or application-only memory. Requests are bound to the active desktop page session and are cancelled when that ownership changes.

`GETSECOND` and `GETMILLISECOND` use local calendar ticks, matching Emuera rather than reporting UTC ticks.

## Console Rendering

The worker emits logical operations rather than arbitrary DOM:

- append text with style;
- append or replace a line;
- clear a specified current-output region;
- add a button or image;
- change alignment, foreground, background, or font;
- commit a redraw batch.

The main thread batches DOM mutations. Ordinary appended rows update the mounted tail, including any prefix that rolls out of the display limit. Layout and interaction changes reconcile the affected scene. Resizing or refreshing fonts preserves keyboard focus on an active choice that remains in the same input generation. `REDRAW 0`, single-line replacement, maps, and timer-driven screens depend on replacing the current scene without deleting unrelated history.

`HTML_SUBSTRING` decodes entities before splitting, as EmuEE does. `HTML_STRINGLINES` rejects a remainder that cannot consume input instead of repeating indefinitely; for example, `A&lt;B` decodes to `A<B` and leaves an incomplete `<B` tag after its first split.

### Brera Era Mono

The bundled font normalizes advances for CJK, Latin, box-drawing, and block glyphs. ERA layouts assume a fixed cell grid, so substituting a proportional font is a compatibility change.

### Console Size

The configured width is the logical content width and includes the scrollbar area expected by Emuera-compatible layouts. The UI displays both configured and measured dimensions. Height uses available viewport space by default and can be resized by the user.

## Input Model

Each wait creates an input generation. Only choices from the current generation are active.

```text
VM requests input
  -> worker publishes mode and constraints
  -> host enables input UI
  -> keyboard, pointer, macro, or blank-click submits a value
  -> worker validates and resumes the VM
```

Input received while the VM is running is not guessed to belong to a future wait. The UI may remain responsive during redraw, but delivery occurs only through an explicit pending input request. This avoids stale map choices and cross-scene input leakage. Accepted game keyboard events track physical modifier sides independently, so releasing one Shift, Control, or Alt key does not clear the generic key while its other side remains held.

## Save Model

### Game Saves

The Worker carries the binary-save compression policy. `ZipSaveData` is not replaced by a host-side compression default.

Decoded save documents retain a legacy-text origin marker. Legacy text loads overlay recorded user-array prefixes and integer row prefixes; for arrays present in a binary save, binary loads clear the destination's unsaved suffix. The marker belongs to the internal document contract, not the game-save file formats.

Failed game-save initialization restores the prior data, RNG, host wait, animation interval, and dynamic compilation state, including runtime-string interners and caches. Successful initialization retains its dynamic results. Resettable dense arrays move into the rollback backup and use lazy defaults during loading; globals and string arrays with preserved suffixes retain their existing copy semantics. This rollback does not change the snapshot format or continuation ABI.

Save codecs handle Emuera-compatible binary `.sav`, Emuera 1808 UTF-8 and Shift_JIS text slots, global saves, character data, and Brera rsav/esav formats. Persistence uses the virtual file system, so local, WebDAV, and memory-overlay semantics remain consistent.

The JavaScript RSAV codec accepts canonical EraRS tuples or object records with `variables` and `local_variables`, plus `character_len` and `rand_seed` for game saves. It rejects arbitrary root fields and JavaScript `Map` values, including nested maps.

Codec rules:

- preserve signed 64-bit integers;
- distinguish absent, empty, and zero values;
- reject malformed lengths before allocation;
- keep unknown but safely skippable fields when the format permits;
- never replace a failed load with partially decoded state.

Game-save RPCs pass VM `SaveDocument` payloads through typed codec conversion. Sparse values and nonzero default ranges survive conversion. Large sparse binary arrays remain sparse throughout decoding.

- Binary conversion supports `SAVECHARA` data and requires a VM base for partial documents. Partial row and value lists travel in chunks of 4,096 items.
- ESAV preserves zero-sized axes, including disabled arrays. These remain distinct from one-element arrays.
- Legacy text preserves represented trailing zeros, empty values and recorded extents of partial records. Multidimensional integer rows retain explicit zeros and leave omitted cells unchanged. Unsupported multidimensional string payloads fail explicitly.

| Save limit | Maximum |
|---|---|
| Logical cells | 10 million per array, 100 million total |
| Stored values | 10 million |
| Cumulative array allocation | 256 MiB |
| Compressed / inflated size | 64 MiB / 256 MiB |

Registered map payloads reject duplicate UTF-16 keys before modifying VM state, including direct document and global-entry loads.

Sparse save arrays retain ordered default regions and explicit exceptions without expanding the logical array. Native binary save encoding streams their effective values and enforces its output budget before allocating oversized strings. Row/plane skips close a populated current axis before skipping empty structure.

Browser-stored ZIP saves and saves in external ZIP folders support the same header reads as local files. A save inside the archive itself still requires a complete read to check its CRC.

The built-in save and load menus read headers for the displayed page of up to 20 slots. Load also checks the autosave. Selecting another page by number reads its headers before a slot can be selected. The host shares a directory listing for the duration of a page scan. Standalone `CHKDATA` requests are independent.

Local files can supply a prefix for ESAV and UTF-8 BOM headers. A long description or uncertain encoding falls back to the whole file. Selecting a load slot always reads and validates the complete document. The menu reports incompatible documents and lets the player choose again. An unreadable slot cannot bypass overwrite confirmation.

Character save arrays start sparse, aggregate array/entry limits are checked before document construction, and host save requests share immutable document ownership.

### Quick Saves

#### Continuation Validation

VM snapshots use format version 1 and include a continuation compatibility descriptor. They preserve active call frames, captured DataTable rows, XML identities and writeback, staged operands, and loop state.

The descriptor's SHA-256 digest covers the executable program, including instruction positions, expression code, variable/function/string IDs, function temporary-variable ownership, configuration, and builtin ID contracts. The descriptor omits the compiler's program ID, compilation statistics, and diagnostics.

The digest is streamed once before host initialization. A matching descriptor permits a different compiler program ID without relocating execution state. Pending-state and collection validations apply during restore.

`COMPILER_SEMANTIC_VERSION` participates in program identity and artifact validation. Version 3 rejects artifacts compiled before the shared-memory query was renamed to `ASYNCMEMAVAILABLE`. Compile-cache keys also include the Wasm content hash.

The compatibility digest includes the names and IDs of all builtins. Renaming a builtin invalidates earlier quick saves and replays even if the game never calls it. Rejected restores leave the active VM and saved file unchanged. Ordinary game saves remain available.

Console snapshot validation uses the same retained history/open accounting as the producer, including the separate HTML island and pending-choice copies. Worker snapshot serialization shares restore admission for call frames, output, dense and sparse values, pending state, collections and retained runtime strings, without copying the full snapshot just to check it. Quick Save rejects an over-budget snapshot before publishing a replacement file; the existing 64 MiB envelope limit still applies.

Quick Save captures the following state.

- VM variables and random state
- Console history, memory-only files, input text (including an unsent draft) and textbox placement
- Project and extension identity, scope, content fingerprint and executable compatibility
- Call frames, loops, program counters, pending input and the TimePoint generator state

Older version 1 continuations without textbox state resume with a blank field at the default position. Quick Load validates the executable program and continuation ABI. Project and Auto modes with Memory-only writes enabled use an explicit session save first, then follow the selected backend's normal read order. Session mode can also load the page's latest cached save.

Quick Load reports a busy runtime if a host request is in progress. Retry after the request finishes.

Continuation ABI 1 defines the suspended-evaluation contract, including invocation-owned reference arrays, live compound-assignment targets, static TIMES factors, terminal runtime faults, lossless UTF-16 FORM values, staged save and DataTable argument validation, short-circuit state, suspended frame initializers, captured Map targets, and engine-owned input/save callbacks.

Quick Save does not capture host graphics buffers, sprite positions, client backgrounds, animation clocks, or audio playback. Quick Load leaves those host effects in their current state; it is not a complete audiovisual scene rollback.

Quick continuations use version 1 and include a project/extension scope derived from the profile, source/data/hotkey paths and layers, and extension IDs, declared versions, priorities, and package paths. The scope excludes file contents, resource revisions, compiler versions, and Wasm hashes.

A matching scope delegates execution compatibility to the VM and uses the active project's loaded resource generation. It does not scan external resource changes or restore image, font, or audio files. The stored content fingerprint is informational for this format. Native fallback records use a private BRQ1 manifest with a content-addressed payload.

Session, browser, and native fallback Quick Save slots use the project and extension selection as the lookup key. Source paths remain part of continuation scope validation. Saving again replaces that slot, and an incompatible source inventory can report a scope mismatch for an existing save. Earlier development slots keyed by source paths remain stored under their original keys.

Raw VM snapshots do not contain the console model and are rejected by toolbar Quick Load. The toolbar uses the quick-continuation envelope and validates VM compatibility before restoring.

#### Storage and Recovery

Auto Quick Load resolves per-key authoritative fallback records before the shared project file, including retained directory aliases. A pending first project save that leaves an empty placeholder retains the browser fallback for Auto recovery when one exists. If a pending replacement has identical previous and desired bytes, recovery keeps the existing authority because the bytes cannot prove the write completed; verified finalization publishes Project authority. Conflicting aliases require resolution when no primary authoritative record exists. A confirmed save rechecks the observed aliases and clears only unchanged authority markers.

Browser Auto loads and Project saves need IndexedDB access for authority records and the write journal. Project loads read the project file directly with a default 120-second deadline and remain available during an IndexedDB outage.

Native Quick Save writes and Auto or Browser reads acquire page-owned locks for the canonical save key and physical project file independently of the browser lock backend. With a verified canonical key, historical records are reconciled under one alias lock at a time. When only path identities are available, transactions acquire the known live alias keys together in a stable order. Direct Project-mode reads use the provider snapshot.

Native settings and Quick records also use per-key file locks with separate settings writer-sequence bookkeeping. Initial lock acquisition has a 30-second deadline, followed by a separate 120-second default operation deadline. The internal QuickStore instance can override the latter.

A timed-out dispatched write reports an uncertain result, retains any pending project journal for reconciliation, and keeps the transaction lock while the provider operation is still settling.

On a page transition, native locks remain held until mounted servers finish and already-running Player root mutations settle. The Player root server remains available for the next page. Process exit releases the locks. Concurrent operations have no request-arrival ordering guarantee.

Page transition also waits for that page's mounts whose release has already begun. The next fallback payload write to a key recovers that key's interrupted staging file while holding its native lock. Older temporary files with unknown ownership are preserved.

Native App and Player use the same canonical Quick Save key for a verified base project on supported Linux filesystems, including bind aliases and provable renames. The desktop profile keeps these mappings in `directory-aliases.json` separately from recent-directory history.

When canonical and historical path records coexist, the selected mode applies its normal precedence with the canonical key as primary. Historical path records remain eligible for the first project verified at that path. If the directory is later replaced, Quick Load reports an alias conflict when it finds only the previous project's record. The replacement can save to its canonical key.

After upgrading, opening a project through its original path establishes the proof needed to find its legacy records from a bind alias. Separate extension roots continue to determine their own Quick Save scope.

#### Restore Transaction

Quick Load holds the active input timer while reading and validating the save. It restores the console into a detached model, prepares a candidate VM and reserves the memory overlay's budget before a provisional commit.

When the worker finalizes the transaction, the UI switches to the prepared model and overlay. The old VM remains available for abort until finalization.

Transaction IDs and lifecycle epochs reject stale completions. Failure before finalization resumes the previous input timer and releases the candidate's reservation. A publication failure after finalization faults the new runtime. The restored console's active choices are rebound to the new input generation, and historical choices are disabled.

Starting a new load aborts an outstanding restore and rolls back a provisional commit before compilation. Raw reload requests are rejected while a restore transaction is pending.

## Replay

Replay captures a quick continuation, inputs, nondeterministic host responses, and SHA-256 digests for host exchanges, output, retained console text, and VM state. Steps that draw rules also record each expanded line length in UTF-16 code units. Playback repeats the original pattern to that length so moving or opening the editor cannot change the retained rule text.

Input remains available during recording preparation and file import. Advancing the game cancels that work. Snapshot capture, export and playback block player input. Cancelling playback keeps the session busy until rollback finishes. Switching projects releases ownership immediately so a late completion cannot clear the next operation.

Import validates the project fingerprint and continuation before playback, then checks each boundary for input generation, outcome, or digest divergence.

### Project identity

The project fingerprint covers the versioned bundle, resources, and extension selection. Runtime and Wasm hashes are not part of that fingerprint, so runtime changes can instead fail continuation validation or cause divergence during playback. Canonicalized project record keys and versioned host fields avoid changes from unrelated packet fields while preserving source and output order.

Large project fingerprints use a dedicated worker to hash the encoded chunks. The main thread limits outstanding data and can compute the same fingerprint locally if the worker is unavailable.

Recording and import verify a fresh effective resource scan against the committed load or hot reload. A `resources/` memory overlay can mask an underlying file change. `sound/` and `font/` remain tied to their loaded baseline even when shadowed, because the active host can still use it. The inventory covers those three trees, but not arbitrary project-relative files or an atomic snapshot of external changes. A resource-only reload can preserve a recording when the effective identity remains unchanged.

### Host effects and rollback

Replay redirects writes and deletes to the memory overlay. Filesystem and graphics requests run against the current host and their exchanges are checked, but the resulting pixels are not. Clock, timer, input-device, viewport, and update responses use recorded values. The console digest covers retained text rather than visual styles or button state.

A replay does not capture the starting graphics scene or memory-only files, so later changes can affect playback. On failure or cancellation, the same-project rollback restores the prior VM, console, graphics, debugger state, and input timer. A successful replay keeps its resulting scene.

### Input and task boundaries

Input delivery waits for the preceding boundary snapshot. Timer delivery is deferred during capture without extending its deadline. Buffered keyboard and mouse events are recorded when delivered to `INPUTMOUSEKEY`, not when received. A pointer gesture cannot submit both primitive input and a subsequent ordinary wait. Each input records the `DRAWLINESTR` value and `GETLINESTR` responses for playback. A line-width change while an input is executing stops recording.

Async task and shared-memory responses are recorded along with completed task state. Playback uses those responses without running tasks or allocating shared buffers, then restores completed handles before validation. Each captured boundary requires tasks to finish and shared buffers to be freed. Snapshots retain the TimePoint generator state, and playback advances it through recorded responses. Earlier snapshots without that state use the current runtime's starting value.

### Budgets and timeouts

Replay format version 1 uses gzip-compressed MessagePack. Compressed and inflated data each have a 256 MiB limit. Output and host digests are incremental and independent of Worker batch boundaries.

Manual recording keeps completed steps if capture fails or another step would exceed the file budget. Pending inputs and nondeterministic responses have a separate 256 MiB budget. Rolling recording retains up to 64 boundaries and targets 256 MiB including snapshots and pending data. Older boundaries are evicted first. An oversized starting snapshot may remain alone.

During playback, the inactivity timeout is 30 seconds for ordinary execution and five minutes for a pending host request. A step can run for up to 30 minutes, extended for longer recorded input timeouts. See [Replay diagnostics](replay.md) for recording, playback and sharing.

## Hot Reload

Hot reload is a Worker-side transaction:

1. compile the candidate patched source without modifying the active VM;
2. compare compatibility profile, source IDs, variable layouts, function IDs, signatures, and local-frame layouts;
3. map current and caller program counters using compatible typed anchors, enclosing loop ownership, and unique instruction context, including call targets and string-pool-aware formed names;
4. replace the program only if the VM is halted or waiting for input and every check succeeds.

The browser serializes reload with input submission and retains its pause lease until application acceptance or rollback. Timed inputs accrue elapsed time during snapshot preparation, freeze during candidate compilation, and resume accruing time at the observed Worker commit response, including later artifact persistence and host synchronization; delivery waits for the transaction to finish. Nested project-selection pauses retain their freeze semantics.

Reload pauses async workers at request boundaries and retains their tasks, queued work, and shared buffers while the old VM remains available for rollback. A provisional Worker commit retains the old VM; application acceptance finalizes the transaction and waits for old task cancellation before input resumes. Quick Save keeps its restriction on live tasks and shared memory. A failed resource or VM rollback is exposed as E_HOT_RELOAD_ROLLBACK and faults the active session rather than leaving an unreported source/VM mismatch. Breakpoint configuration is migrated in the same VM transaction.

Initial source validation runs before the runtime pause and has a 30-second bound. The write revalidates under the pause with its own bound and detects intervening changes before committing.

Local writes commit through `FileSystemWritableFileStream`; the comparison and commit are not atomic with respect to independent external writers. Conditional WebDAV source saves use a direct `PUT` guarded by a strong `If-Match` validator; weak or missing validators are reported as unsupported. Other atomic WebDAV writes use temporary `PUT` plus `MOVE` and fail without replacing the source when the server lacks `MOVE`.

Source-write attempts, post-write verification, owned rollback, and waiting behind a previous source mutation each have a 30-second bound and propagate cancellation.

A timed-out or cancelled mutation that continues in its provider retains its per-provider/path barrier until it settles; later writes cannot overtake it.

If persistence cannot be verified after a possible commit, a visible warning preserves the pending attempt for retry or source reload; it does not claim that the stored file was rolled back.

Automatic reload polls the selected project and extension providers. Local providers hash file contents; HTTP and WebDAV use strong `ETag` values with a content-digest fallback. Timestamp and size alone do not prove equality. Polling is serialized. Compile, layout, and extension-membership rejections wait for another source change; continuation rejections can also retry after the VM moves to another input wait or halts.

A verified Editor source save advances the watch baseline only when its recorded bytes account for the source change and the remaining source receipts, inventory, manifests, and resources are unchanged. Temporary edits do not advance that baseline; concurrent external edits remain visible to the watcher.

Compile failures return structured diagnostics. Layout, unstable-state, and continuation failures request a restart and leave the previous VM untouched. There is no state-only fallback.

### When a restart is required

Changes to source layers, declarations, constants, event dispatch chains, configuration, character templates, named indices, extension data or hotkey layout require a restart. Initializer comparisons resolve literals against each program's string pool and include imported read-only CSV values and the presence of a GAMEBASE version.

Function-body edits can move lines if the suspended instruction still has a unique compatible context. Active or initialized loops must map to their corresponding loops. A matching source span alone is insufficient. Ambiguous continuations and unsupported complex formed-name remaps require a restart.

### Resource reload

During one resource reload, retained and candidate generated-image generations each have the normal 128-URL, 64 MiB blob-byte, and pixel budgets. Static sprite images remain cached for their resource generation until invalidated or disposed; clearing console lines does not itself release those URLs. Shared images are reused; commit promotes the candidate generation and rollback releases it and repaints the restored background.

Resource-only reload keeps explicit runtime sprite-position overrides and animation clocks while refreshing resource definitions and images. CSV positions apply to sprites without a runtime override; removed declarations discard their runtime state. Reload leaves currently playing audio running, and subsequent playback uses the refreshed resource files.

If a committed animated background frame has been evicted and its source changed, Brera keeps the last displayed background and retries after one second. Committing the new resource generation makes the new frame available.

Finite repeated sounds use decoded audio buffers, with at most 16,777,216 retained samples across active sounds. Decoding precedes that limit check and can temporarily allocate more. If decoding is unavailable, the retained limit is exceeded, or the audio context does not start within 1.5 seconds, playback uses a media element and may pause briefly between repeats.

Missing sprite lookups are removed from the metadata cache after completion. Disposing dynamic sprites does not retain names introduced only by those sprites or restore previously disposed static sprites.

## Extensions

The project scanner excludes the root `extensions/` tree from game sources, including HTTP indexes and packs. The runtime opens the directory as a separate collection scoped to the game. Remote hosts must expose the collection and package directories for discovery.

The loader orders enabled packages across game, folder, URL and installed sources by priority and package ID. Each source keeps its own manifest and inventory checks for hot reload. The editor retains the owning provider of each source file. Project, extension and launch histories are independent. Each successful launch records the project and the enabled external packages with their priorities. The loader rediscovers game packages on every launch.

See [Extensions](extensions.md) for package layout, patch builtins, async tasks, and shared memory.

## Error Handling

Errors cross the worker boundary as structured records containing a message, source path, line, function, and stack when available.

- Parser errors identify the raw and effective source locations.
- Runtime errors keep the VM stopped at the failing instruction.
- Terminal faults prevent later runs from executing more instructions. Host-response type mismatches preserve the pending request for a correctly typed retry.
- File errors include backend and virtual path.
- Optional compatibility paths may warn and continue only when doing so cannot corrupt state.
- A worker crash is fatal to the active session and must be visible in the UI.
