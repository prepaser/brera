# Brera Runtime Compatibility

- **Language** — [Compiler and VM](#compiler-and-vm), [strings and encodings](#strings-and-source-encodings), [regular expressions and collation](#regular-expressions-collation-and-approximations)
- **Game interaction** — [Console and choices](#console-output-and-choices), [input and timers](#input-timers-and-system-flow), [graphics and host capabilities](#graphics-and-host-capabilities)
- **Data** — [Saves](#saves-and-snapshots), [project access](#providers-and-project-access), [XML and DataTable](#xml-and-datatable)
- **Limitations** — [Host capabilities](#host-capabilities), [unavailable builtins](#unavailable-builtins)

## Profile and diagnostics

Brera exposes one profile, `emuee`, with wire name `emuEe`. The profile is defined in [`spec/compatibility.json`](../spec/compatibility.json), and builtin signatures and capability metadata are defined in [`spec/builtins.json`](../spec/builtins.json).

Unknown commands, unavailable builtins, and unfinished global features fail with a stable diagnostic code and a source span. With `CompatiErrorLine` disabled, a body-level compile error excludes that complete function and emits `W_FUNCTION_SKIPPED`. Enabling the option retains recoverable invalid statements as execution-time faults, as described below.

The compiler and verifier validate builtin argument kinds, array rank, references, optional arguments, and command/expression form before execution. Runtime faults halt the current execution with their source span.

## Compiler and VM

### Source processing and declarations

The Rust compiler processes project sources in a header pass and a body pass. It preprocesses ERH/ERB, parses syntax, builds typed HIR, links declarations and event chains, lowers bytecode, and verifies instruction boundaries before the VM starts.

Function headers allow spaces and tabs after `@` and a trailing comma after their final parameter, including an empty comma-style parameter list. Parameter defaults split at the outer `=`, preserving comparisons and quoted text inside target indices. Ternary branches must have the same value type. Binary operators and expression assignments validate operand and destination types before execution. Division and remainder evaluate the right operand and check it for zero before evaluating the left operand.

Function header attributes after executable code are ignored with a warning. Unused lexically valid tokens after `#FUNCTION` or `#FUNCTIONS` warn without excluding the function; invalid tokens remain errors. Function-scoped DIM/DIMS declarations and body VARI/VARS retain their existing behavior.

Macro names use the same non-expanding case policy as other script identifiers. Assignment parsing recognizes both quote delimiters accepted by expressions, including equals signs inside quoted named indices. `STRJOIN` accepts integer and string array rows; integer elements are rendered as decimal strings.

Constant dimensions resolve through the winning declarations and their element dependencies. Constant folding preserves translation context, index evaluation, and raw UTF-16 units. A dimension that depends on unresolved runtime translation history, or whose initializer effects cannot be preserved, reports a declaration diagnostic instead of guessing an array size.

Continuation blocks assemble logical statements before macro expansion and directive recognition. Physical-line comments outside quoted text retain the translated-game accommodation; quoted semicolons and directive-shaped literal text remain part of the statement.

Source planning preserves layer and header precedence. `SortWithFilename` sorts the files in each directory before its child directories within those groups. When disabled, loose discovery uses UTF-16 ordinal order for each directory, with root files first and nested directories before their files. Existing indexes and packs retain their recorded order. Filename sorting uses lowercase path components in lexical order, independent of the host's culture. These rules determine which duplicate definition wins and can differ from Emuera's invariant-culture filename sort.

`SystemIgnoreTripleSymbol` applies to compiled and dynamic FORM strings. `ReplaceContinuationBR` supplies the separator after each physical line in a standard continuation block, including the last line. The legacy `CompatiDRAWLINE` setting resolves to `CompatiLinefeedAs1739` with the existing configuration precedence.

The triple-symbol setting also applies to expression FORM literals (`@"..."`) and their dynamic compilation.

`SystemAllowFullSpace` controls U+3000 syntax whitespace, including declarations, function headers, and expressions. Literal string content is not normalized by this setting. Both `;!;` and `;^;` enable a source line, but neither bypasses an inactive or `SKIPSTART` block. ERH macro collection and source preprocessing share the same conditional state; inactive definitions neither expand in the body nor conflict with active definitions.

Argument-less conditional, loop, wait, fixed font-style, and color-reset commands accept trailing spaces and tabs, including U+3000, after an ASCII command separator when no other payload follows. With `SystemAllowFullSpace` disabled, `ENDIF <U+3000>` and `WAIT <U+3000>` therefore do not exclude a function, while `ENDIF<U+3000>` and U+3000 inside an expression or assignment remain invalid syntax. `WAIT`, `FORCEWAIT`, `WAITANYKEY`, `RESETCOLOR`, `RESETBGCOLOR`, `FONTBOLD`, `FONTITALIC`, and `FONTREGULAR` warn about unnecessary arguments without evaluating them.

### CSV and character templates

CSV name lookup uses the final value at each index after layer overrides, and duplicate names resolve to the lowest index. Replaced names are not retained as implicit aliases. `CompatiCALLNAME` fills only missing or empty CALLNAME values after character templates have been merged.

`GETNUMB` evaluates its variable name, then its key, then the variable name again. It first checks the first variable's CSV-primary dictionary and applicable character-template aliases; if those miss, it checks the ERD dictionary selected by the second name. ERD index-file stems match declarations case-insensitively, while the resulting declaration-and-dimension dictionary keys and index names retain exact spelling.

Character-template NAME, CALLNAME, NICKNAME, and MASTERNAME values provide exact, nonempty aliases for `GETNUM`/`GETNUMB` on NAME, CALLNAME, and RELATION. NAME and CALLNAME remain lookup-only tables; RELATION also permits named array indices. Explicitly empty TRAIN and ITEM names remain defined forward entries for training command discovery and shop display, without adding empty reverse-lookup keys.

Character CSV prefix selection uses the first matching source entry when multiple entries match, and the `NO` header follows `IgnoreCase` while other character field headers remain case-insensitive. Character-template numeric fields accept trimmed ERA numeric prefixes followed by annotations, and indices accept ERA radix and exponent notation; character numbers retain their separate decimal syntax. Explicit zero and empty values override defaults, duplicate fields use their final value, and special-character allocation preserves the supplied `CFLAG:0`. With special characters disabled, ordinary `ADDCHARA`, CSV getters, and `EXISTCSV` resolve templates by character number alone.

CSV string values retain significant leading and trailing whitespace, including names, character strings, and game metadata. Sprite declaration names are trimmed before case normalization; sprite lookup arguments themselves retain their whitespace.

### Functions and expressions

Function calls use typed frames with explicit argument binding and reference aliases. `CALL`, `CALLFORM`, `CALLF`, their formed variants, and async tasks validate the target kind and argument count before entering the callee. A parameterless function accepts no arguments. `JUMP` is a tail frame replacement, while `RESTART` moves the program counter to the active function entry without clearing its frame, arguments, locals, or references.

Standard variables remain available to GETVAR, SETVAR, EXISTVAR and dynamic FORM even when no source line references them statically; configured forbidden sizes still apply to reads, writes, and size queries. SETVAR validates its target type, evaluates the value, then evaluates destination indices, including the implicit TARGET operand.

Reference arguments retain the caller's array storage across recursive calls. A callee's DYNAMIC local array is separate from the caller's array passed by reference, even when both invocations use the same declaration. Sparse recursive-frame restoration replaces the captured default scope. Forwarded REF `ARRAYCOPY` preserves backing order, budgets, and snapshot semantics.

Array initializers commit each element before evaluating the next. This order also applies to Brera's suspension-capable dynamic local initializers, including when initialization resumes from a Quick continuation.

An identifier without parentheses resolves to a variable before a zero-argument expression function. `STRCOUNT` evaluates its pattern before its source, `CONVERT` validates its radix before evaluating its number, and `ALLSAMES` stops at the first unequal value. These rules also apply when an argument suspends execution.

An explicitly empty `ARG` or `ARGS` default supplies zero or an empty string. `CASE` alternatives stop at the first match, and a range evaluates its upper endpoint only after its lower bound passes. Compound indexed assignment validates and reads its live destination as part of the binary expression and evaluates the destination indices again when writing. Division and remainder evaluate and zero-check the right operand before that read. Constant integer `+=` and `-=` use the source runtime's single-index-evaluation optimization. Multiple assignment stages all right-hand sides before resolving and writing the destination.

Case-insensitive variable and function lookup uses non-expanding ordinal-style casing: `Straße` and `STRASSE` remain distinct. A tail `JUMP` preserves the originating event handler's `#SINGLE` flag until that handler finishes; the next handler uses its own flag.

`EXISTFUNCTION` uses the project case policy when its second argument is omitted or zero; a nonzero argument explicitly requests case-insensitive lookup. Expression functions reject `RETURNFORM`, and declaration initializer validation traverses specialized expression operands rather than deferring unsupported calls to execution.

Computed function and label targets retain interpolated leading and trailing whitespace; `EXISTFUNCTION`, `GETMETH`, and `GETMETHS` do likewise. `RETURN` rejects omitted interior arguments while allowing a trailing comma. `RETURNFORM` accepts one trailing comma and requires integer expressions rather than coercing string results to integers.

Conditions, unary and logical operands, and ternary conditions require integers. Compilation, constant evaluation, dynamic expressions and the editor REPL check operands in short-circuited branches. Dynamic expressions validate known builtin target shapes and defer unresolved runtime identifiers until evaluation. The REPL also supports concatenating an integer and a string with `+`.

Expression nesting is limited to 96 in source and executable expressions. The source parser also limits recursive terms such as nested calls to 24. Excess nesting produces `E_EXPR_DEPTH`.

### Control flow

Omitted required integer operands on supported commands and conditional tests default to zero, including REPEAT and LOOP. FOR and PRINTDATA destinations evaluate user-function indices through resumable expressions; PRINTDATA selects its data before evaluating the destination and retains that selection across suspension. Recursive SELECTCASE and loop temporaries belong to their active calls and are preserved in snapshots.

A zero-step FOR ends before reevaluating its indexed counter. Entering a FOR body by GOTO before the header has run leaves its private step uninitialized, so NEXT exits without evaluating the counter; an initialized zero step remains distinct. Nonzero loop tests use the same checked counter reads as ordinary expressions. PRINTDATA evaluates and emits each selected line before evaluating the next, preserving output, color changes and faults in that order.

`COUNT` is shared across the active call chain rather than being call-local. Nested `REPEAT` operations and helper calls observe and update the caller's current repeat index.

`CALLEVENT` uses the same non-expanding case policy as function lookup and the exact supplied label; it does not add an EVENT prefix. A missing label has no effect, while an ordinary-function target faults only if execution reaches the call.

`BEGIN`, `FORCE_BEGIN`, `BEGIN TRAIN`, and event transitions are scheduled through the frame and event system. A pending transition is applied after the current caller/event chain reaches its boundary, so a caller's completion and `CALLTRAINEND` can still run in the documented order. A newer pending transition supersedes an older one before dispatch. The pending transition is part of the VM snapshot.

An ordinary `BEGIN` inside `EVENTSHOP` is ignored without abandoning the remaining instructions or event handlers; `FORCE_BEGIN` can leave that callback. Shop entry retains its originating state, so returning to the shop from `USERSHOP` does not trigger another automatic save. Disabled commands in a `CALLTRAIN` batch route through `USERCOM` rather than aborting the batch.

The title process is explicit. `SYSTEM_TITLE` is the user entry point; when absent, Brera runs the EmuEE default title flow rather than treating `START` as an implicit title entry. New-game and load-game choices, character-zero initialization, `DEFAULTCHARA`, and `EVENTFIRST` are dispatched by that process.

### Arrays and characters

SUMCARRAY, MAXCARRAY, MINCARRAY and CMATCH obtain their omitted end after evaluating start and validate against the character count after fixed indices. FINDCHARA and FINDLASTCHARA obtain their omitted end before evaluating start. Character searches fault if a comparison operand removes a slot that the scan subsequently reads.

Supported character-array shorthand and dynamic CSV index names use the same target resolution as ordinary variable access. Ordinary two- and three-dimensional array accesses require all array indices; a two-dimensional character array also requires its explicit character index. Whole-array and slice arguments follow their command or reference-parameter contract. `VARSET` still writes the selected array range rather than a single indexed cell, and `SORTCHARA` uses the resolved array field as its sort key.

Rank-one character shorthand evaluates its implicit TARGET before the supplied array index. A later index expression that changes TARGET does not redirect that access to another character. `SystemNoTarget` continues to require the explicit character axis.

`ARRAYSORT` and `SORTCHARA` order keywords follow `IgnoreCase`: `FORWARD` and `BACK` are case-sensitive when it is disabled.

`ARRAYSHIFT` shift/start/count, `ARRAYSORT` and `ARRAYREMOVE` start/count, and `VARSET`/`CVARSET` range endpoints use the active unchecked int32 conversion before range checks and early returns. Omitted endpoints retain their command-specific defaults. String `ARRAYREMOVE` accepts a start equal to the array length as a no-op; integer arrays still reject that boundary.

`PICKUPCHARA` preserves the requested character order and remaps tracked roles by identity. Integer `ARRAYMSORT` and `ARRAYMSORTEX` compare keys without subtraction overflow and validate all target lengths before changing any array. These are deliberate differences from the active implementation's mutated pickup list, overflowing comparison, and partial mutation on sort failure.

`ARRAYSORT`, `ARRAYREMOVE`, and `SWAP` fix implicit character targets before evaluating later operands. `ARRAYSORT` and `ARRAYSHIFT` reject a negative start before evaluating count; `ARRAYSHIFT` evaluates fill before its final upper-bound check.

`ARRAYSORT` recognizes direction keywords as identifiers; a quoted direction retains the reference default ascending order and full range.

Large `VARSETEX` writes yield between bounded chunks, with their progress preserved in snapshots. Default-value resets use sparse clearing when the selected range and saved defaults allow it.

### Partial compilation

Function-local body failures are isolated, but an excluded function is absent from event chains and direct calls receive ordinary missing-target behavior. Expression calls reject excluded functions before evaluating their arguments, preventing side effects from an invalid target.

Partial compilation is not a startup guarantee. The load report identifies skipped functions and exposes their reasons; the editor retains the complete diagnostics. `brera-cli check <project> --require-startup` additionally fails for excluded known startup roots or statically reachable functions. The JSON field `definitelyReachable` describes conservative function-graph reachability. It includes calls in branches, after returns and in parameter defaults that may not execute. Literal GETMETH and GETMETHS names are resolved with the runtime name rules. Unresolved dynamic calls still require execution-based validation. The check command rejects unknown options and requires a name after each `--variable` option.

Use `npm run check:project -- <project> --target browser-loose` for browser source admission. `http-index` and `http-pack` validate the same project's prepared artifacts. See [Project source indexes](development.md#project-source-indexes) for the three targets.

With `CompatiErrorLine` enabled, valid branches remain callable. Executing an invalid statement reports a fault at its source line.

- Recoverable errors include unknown commands, invalid output and assignment expressions, malformed `CALLFORM` and `BEGIN`, disallowed full-width syntax spaces, out-of-loop `BREAK` or `CONTINUE`, malformed `RETURN` and ordinary `CALL` arguments, stray `CASE` and recoverable body type errors.
- Conditional dispatch skips recoverable errors in `ELSEIF` and `CASE` expressions to find a valid branch or fallback.
- Invalid local declarations and structural errors can still exclude the function. Block terminators must match the innermost open block. An `ELSE` or `ELSEIF` after `ELSE` warns and leaves the function callable.

## Strings and source encodings

FORM ternaries retain literal question text after a closing marker and distinguish it from a valid nested condition. Existing directly nested FORM branches remain supported; percent/brace expressions and quoted FORM strings retain their own delimiter rules.

FORM delimiter scanning memoizes delimiter decisions, limits recursive nesting to 128, and shares a work budget across macro-expansion passes. Excessive scanning fails compilation instead of repeatedly reparsing ambiguous delimiters. Literal macro names inside valid FORM branches remain literal.

ERA strings are stored as UTF-16 code units, including isolated surrogates, for indexing, length, slicing, and regex operations. Quick continuations and binary Map payloads preserve raw units; ordinary game-save variable strings reject isolated surrogates when the selected save format cannot represent them. `HTML_TOPLAINTEXT` preserves those units while removing tags and decoding character references, and `HTML_TAGSPLIT` preserves them in its result array. FORM string-field padding uses the configured Windows code-page byte count. Host transport encodes string units explicitly instead of converting them through JavaScript Unicode scalar strings.

REGEXPMATCH validates and counts the pattern before evaluating a dynamic output flag; invalid patterns do not execute that later operand. REPLACE likewise validates a regex before evaluating its replacement, while literal mode retains its separate semantics.

Custom number-format literals and system string-input defaults retain raw UTF-16 units. Dynamic variable and function names containing isolated surrogates cannot alias replacement-character identifiers. Non-Unicode string lengths, positions, and slices use Windows code-page byte counts, including their best-fit mappings; constant evaluation uses the same measurement as the VM.

Kana and column print modifiers preserve raw UTF-16 units. `ENUMFILES` matches each `?` against one UTF-16 code unit, so a supplementary character requires two question marks.

### Text encodings and saves

Project text readers detect UTF-8, UTF-16 and UTF-32 byte-order marks. Without a marker they try UTF-8 and then CP932. Malformed or truncated sequences produce an input error. The configured CP932, CP949, CP936 or CP950 code page controls non-Unicode string operations.

Legacy text saves reject array framing markers in string-array cells before writing. Automatic legacy decoding honors UTF-8 BOM, then tries strict UTF-8 and falls back to CP932, including the Windows private-use mappings. An explicit per-read codec option handles exceptional files without a game-wide encoding setting.

`SystemSaveInUTF8` selects UTF-8 with BOM for legacy text saves, while the active EmuEE profile writes UTF-8 BOM text. Binary saves are used when configured. Text saves reject unsupported global-character and multidimensional string `SAVEDATA` declarations at compile time.

### Translation tables

Translation tables and character-specific translation files are loaded into the VM's translation context. Name translation, formatted output, and string-length operations use that context, and translation state is included in snapshots and copied into isolated async tasks.

Extension translation tables override a table at the same normalized path in a lower layer. Duplicate tables within one layer remain an error.

## Console, output, and choices

The console model stores output operations with text units, style, color, alignment, line ownership, and logical row boundaries. The renderer uses the configured logical width and line height, retains UTF-16 text without splitting surrogate pairs, and keeps selection backgrounds inside their rows.

`PRINT`, `PRINTL`, `PRINTC`, `PRINTFORM`, `PRINTDATA`, `CLEAR`, and `CLEARLINE` operate on the same output model. `STRDATA` builds string data without writing to the console. HTML islands, sprites, images, and block glyphs retain their operation boundaries and row ownership during later output and redraws.

`REDRAW 0` defers ordinary console, CBG, and background-image publication. Forced redraws publish a checkpoint before later graphics mutations. An input wait refreshes the visible scene and updates CBG hover feedback. Input-wait CBG animation follows the `SETANIMETIMER` interval.

Images, rectangles, and spacing segments make the pending printing buffer nonempty for `LINEISEMPTY`. Graphic-only buttons in normal HTML output participate in `BINPUT` and `BINPUTS`; HTML-island buttons remain outside that display-list scan.

`OUTPUTLOG` and `GETDISPLAYLINE` use committed physical rows within the configured history limit, not the unfinished printing buffer. Copy Console includes the visible unfinished buffer. `HTML_GETPRINTEDSTR` indexes logical lines but preserves their physical wrapping with `<br>`; `HTML_POPPRINTINGSTR` consumes the complete wrapped printing buffer independently of the history row limit. If its bounded HTML output cannot be produced, the open buffer remains available. Empty `REUSELASTLINE` leaves the current output unchanged, and a blank committed line contains a space.

Accepted typed, choice and hotkey submissions consume their current command draft before the game resumes, preserving a following SETTEXTBOX value. Invalid macro syntax leaves the entry available for correction. A project that disables keyboard macros does not overwrite the stored user preference.

`PRINTC` columns use the width of the configured number of spaces in the active default console font. The browser measures each column in its actual font before wrapping and adjusts only generated padding. A label wider than its column keeps its full text. The VM retains logical padding for snapshots and text-only output. Halfwidth kana voicing marks occupy a half cell in this calculation. Changing fonts does not change `STRLEN` or the configured code page.

The visible input echo is an accepted input operation, not an implementation detail of the input widget. Numeric input retains the accepted spelling while the VM receives the parsed value. An empty submission that selects a default echoes that default. Rejected submissions do not enter the replay or input history.

### Choices

Choice parsing uses output operations and input generations rather than a second text-only rendering pass. Choices from the active generation can submit input. Choices from older generations cannot activate or receive choice hover and keyboard focus, but their visible text remains drag-selectable and copyable.

Automatic choice detection is deliberately conservative around prefixes, padding, block glyphs, color changes, and wrapped rows. A choice's label and command are kept as one logical selection even when the renderer uses several styled text runs. Keyboard navigation skips disabled choices and Enter submits the selected active choice.

Numeric choice labels use checked signed 64-bit integer parsing in both the VM and browser, including supported radix and exponent forms. Exponents outside 0–63 and overflowing results are not numeric choices. Divisions may contain buttons, but starting a division inside a button or nonbutton tag is rejected. Console islands inherit the configured console typography while retaining their own style overrides.

Console divisions and CBG layers are painted from larger depths to smaller depths across rows; at equal depth, CBG is painted first. Ordinary console output is at depth zero, and the independent HTML island is painted afterward. Absolute divisions are clipped to the console viewport.

Signed HTML shape-space widths advance or retreat the output cursor. Negative space can overlap earlier text and participates in physical wrapping with the same signed advance.

Rectangle shapes retain signed vertical offsets and can extend above or below their text row without increasing its height. Their horizontal extent still advances the output cursor.

The runtime loading report is host UI state. It is displayed beside the toolbar and is not inserted into game output, so `CLEARLINE`, `LINECOUNT`, console snapshots, and saved console state do not see it. The report may include source count and size, function and instruction counts, cache use, and client-side compilation time. It remains visible during continuous startup and clears on a later status update.

## Input, timers, and system flow

Input waits are owned by the VM and surfaced as worker requests. Numeric, string, timed, one-value, mouse-coordinate, and macro input retain distinct validation and deadline behavior. Countdown updates are transient output owned by the input state and do not change replay results.

Integer INPUT trims only the invariant numeric whitespace U+0009 through U+000D and U+0020. Other Unicode spaces remain part of the submitted text and do not become valid decimal input through browser preprocessing.

Opening project selection pauses the active input deadline. Cancelling selection resumes its remaining time and expiry watcher without waiting for an outstanding game host request or cancelling that request; reload and restore transitions do not themselves expire the pending input.

At a string prompt, a primary click on blank console space submits an empty string by default. The VM applies the same defaults and validation as for keyboard input. Games that explicitly request mouse input still receive mouse events. Numeric prompts and value-less waits keep their own click rules. Automatic choices are tied to the current input generation, preventing a late click from selecting a menu that the game has already replaced.

`QUIT` and `QUIT_AND_RESTART` terminate script execution at a host-controlled boundary. The VM emits a terminal event and never continues instructions after it; browser and native hosts decide whether to return to selection, restart, or close a window. `FORCE_` variants skip the confirmation wait.

## Saves and snapshots

Game-managed saves and toolbar quick saves are separate. Game commands write through the project's provider and obey the configured binary/text format. Quick saves contain the VM, call stack, pending input, console model, input generation, timers, memory overlay, project/extension scope, and execution compatibility needed for continuation.

The current declarations determine what a game-managed load restores. Slot loads read only slot registrations for Map, XML and DataTable objects. Global loads read only global registrations and require both `GLOBAL` and `SAVEDATA` for user variables. An object registered in both scopes can be restored by either load.

A successful game-managed load abandons any active save menu and clears prior training and ability-upgrade tasks, runs `SYSTEM_LOADEND` and `EVENTLOAD`, then resumes `SHOW_SHOP` unless a load callback requests another system transition. `LOADDATA` inside `SAVEINFO` does not write the abandoned menu's selected slot. Toolbar Quick Load instead restores the saved continuation.

Character-file loads use zero defaults for omitted saved fields rather than applying a new-character template's `RELATION` defaults. Restored private `DYNAMIC` arrays retain their frame-reset behavior.

`CHKDATA` reads the slot header and returns the summary in `RESULTS`. A slot with a valid header can still fail to load if the save body is damaged.

GAMEBASE distinguishes an undefined version from an explicitly defined zero. Both CHKDATA and ordinary loads accept saves other than version 1000 when the version is undefined. Other cases use the configured minimum or current version.

Sparse arrays preserve saved defaults within the saved extents without allocating every cell. Cells outside those extents use the current declaration's defaults, and explicit values can override either baseline. Ordinary binary and text saves stream these values using their existing formats; compact in-memory storage does not remove output-size limits. Save payloads limit the product of logical cells and default-region count to 100 million. Character counts are limited to 100,000, and restored input waits must contain values of the appropriate type.

Clearing system variables removes both stored cells and sparse saved defaults. Overlay mutations that commit before their provider reports an error reconcile the durable overlay state against the base contents; an unknown outcome retains its reservation rather than exposing an older extension file.

### Quick continuations

Quick Load checks the executable program, continuation ABI, extension selection, snapshot version and pending dispatch state. A matching execution digest permits a compiler-version change without remapping instruction, function, variable or string IDs. The restored continuation retains the saved program ID.

Resource-only changes within the same project and extension scope use the current resources. [Replay](runtime.md#replay) requires a matching content fingerprint.

Rejection before finalization restores the prior VM, console, timer and overlay. A publication failure after finalization faults the new runtime. Only active choices are rebound to the restored input generation. See the [restore transaction](runtime.md#restore-transaction).

Snapshot and compile-cache formats are independently versioned. A rejected quick save is never treated as a successful continuation, deleted automatically, or rewritten to match the active game.

Compiler semantic revisions invalidate program identities and cached artifacts, including artifact-only loading paths; the current revision is listed in [Runtime](runtime.md#quick-saves). A snapshot's program counter is never migrated to a differently compiled instruction stream.

Suspended evaluation and terminal-fault state use continuation ABI 1, including invocation-owned reference arrays, live compound-assignment targets, static TIMES factors, staged save and DataTable argument validation, short-circuit state, suspended frame initializers, captured Map targets, and engine-owned input/save callbacks. Editor variable mutations validate array and character bounds before committing a batch and preserve snapshot restorability.

Snapshots also preserve forwarded REF parameters across tail calls, including REF-to-REF aliases. Compiler cache revisions do not by themselves change the continuation ABI.

Raw VM snapshots do not contain the console model and are rejected by toolbar Quick Load. Quick continuations include the visible console.

## Providers and project access

The provider facade gives local folders, static HTTP, WebDAV, and memory overlays the same virtual-path semantics. Persisted path identity remains non-expanding lowercase, so U+0130 remains distinct from its multi-character lowercase mapping. Lookup also accepts unambiguous sigma equivalents; it preserves exact matches and the earlier identity groups for overlay keys and alias cleanup. Local access stays within the selected project and extension roots; the standalone player uses its executable directory as the project root. HTTP sources are read-only unless the provider supplies the required WebDAV write methods.

Local conditional writes coordinate all discoverable selected-root paths for the physical target and preserve earlier per-root keys. New writers also share IndexedDB leases when available, so WebLocks and IndexedDB-only participants can coordinate. With IndexedDB unavailable, WebLocks-capable writers use a conservative exclusive gate. Contexts with disjoint coordination backends, separate browser storage namespaces, or directory locators the browser cannot relate cannot share this guarantee. No per-mutated-directory identity records are retained.

Project discovery, source reads, resource reads, and revision checks are cancellable and report actual progress. A superseded selection owns a cancellation lease; late provider completions cannot replace the active project. A launch transaction retains the new session only after compilation and startup succeed.

An existence check on a directory returns false. `EXISTFILE` checks file metadata through the project provider, independently of the content read limit. Operational provider errors remain errors. Failed resource loads can be retried, and background requests from a replaced resource generation cannot add layers to the current scene.

### Image resources

Brera restores CSV sprites on `SPRITEDISPOSEALL(0)`, including individually disposed sprites. Restored names work for console images and new background layers. A layer that captured an individually disposed sprite stays blank. Clearing the registry with `SPRITEDISPOSEALL(1)` leaves existing background layers attached to the sprites they captured.

Sprite names use non-expanding casing across static declarations, dynamic sprites and background lookup. Drawing, animation, pixel reads and image maps share the parent bitmap captured for the current resource generation.

- Static image maps sample the parent at the declared sprite coordinates. Mirrored hit testing follows the displayed pixel. Fallback text for a missing main image has no `srcm` mapping.
- Outside the parent bitmap, image maps return RGB `0xFFFFFF` and static pixel reads return ARGB `0x00FFFFFF`.
- PNG and first-frame GIF reads preserve the RGB of transparent pixels, including when a color matrix exposes them. Browser decoding of BMP, WebP or SVG can discard hidden RGB. Canvas-backed graphics use premultiplied storage.

Parent bytes and decoded colors each have a 64 MiB LRU cache per generation. Sampling outside a partial GIF's first frame uses the bounded image-map cache. Oversized decoded planes use streaming. Rereading an evicted bitmap requires a matching digest. Reload resources to use changed backing bytes.

Console instances share the sprite animation clock. Failed animation generation releases its generated URLs. Animation and image-map failures can be retried. If a client background fails to decode, the last rendered scene stays visible until a later invalidation retries it.

### Path lookup and discovery

Project indexes, source packs, HTTP/WebDAV directory listings, and recursive resource inventories retain distinct physical paths such as `Foo.ERB` and `foo.ERB`. Lookup prefers exact spelling and accepts a case-insensitive fallback only when it is unambiguous. Extension overlays retain their case-insensitive shadowing rule, including file-versus-directory replacements. A scoped package does not merge siblings whose names differ only in case.

Runtime configuration discovery prefers the exact full path for each config and otherwise accepts one unambiguous case-insensitive match. Separate settings can reside in different physical `csv` or `debug` directory spellings. Recursive source discovery excludes `.git`, `.svn`, `.brera-generator`, `node_modules`, and `sav`, including the CLI fallback for projects without standard source directories.

Browser scan-policy booleans follow the codec's signed int32 numeric range and Unicode whitespace rules, including U+0085 but not U+FEFF inside a setting value. Invalid lines retain the preceding value without preventing later settings from loading.

Quick Save uses the same case-aware project lookup for reads and writes, including existing `SAV/` directories. Conditional local writes recheck the destination after staging and abort if it changed. The check and commit are not atomic against independent external writers.

Text and enumeration paths normalize `.` components while rejecting parent traversal. `LOADTEXT` evaluates optional flags before its path. `SAVETEXT` evaluates data, optional flags, then path. This ordering does not change UTF-8-first decoding. `ENUMFILES` treats empty and `*.*` patterns as all-files patterns and checks directory existence before evaluating its pattern or recursion operands. Character and variable data-file discovery accepts nonempty names, including one-byte stems.

Native mutation admission reconciles adjacent tracked backups before deciding absence and preconditions. Moved/root-relative markers rebase only within their current parent. Ambiguous backups are preserved and can return retryable 503; deletion and quarantine cleanup retain unresolved nested backups.

### Extensions and reload

Source patches and extension overlays are applied before parsing and are included in source identity and hot-reload hashes. The raw source view and patched source view remain distinct in the editor. A persistent edit verifies the provider readback before it becomes the accepted project revision.

Source rename keys and values cannot contain line breaks; replacements preserve diagnostic line numbering.

Hot reload compiles a candidate project without mutating the running VM. Compatible changes preserve the scene and continuation; changes to declarations, constants, event chains, project configuration, or extension layout require a restart. A rejected revision leaves the previous runtime untouched.

## XML and DataTable

### Extended objects and saves

The XML and DataTable implementation is a deterministic EmuEE-oriented subset. It supports typed columns, nullable values, the required id-column convention, schema and row serialization, XPath node-set access, and the documented `RESULT`/`RESULTS` and reference-array output forms.

`MAP_GETKEYS`, `XML_GET`, and `REGEXPMATCH` accept indexed one-dimensional string references for array output. As in EmuEE, those output overloads write from element zero and do not use the supplied index as an offset.

Successful `LOADGLOBAL` replaces global extended data while preserving static Map, XML, and DataTable objects. `RESETGLOBAL` resets both global and static extended data. A failed global load leaves the active state unchanged.

`RESETGLOBAL` reapplies declaration defaults; partially initialized static string arrays retain their current suffix. `LOADGLOBAL` preserves ordinary globals omitted from the file. Legacy-text user arrays overwrite only recorded prefixes: rank-1 prefixes and rank-2/rank-3 integer row prefixes preserve omitted cells. Explicitly recorded zeros still overwrite their destinations. Binary array loads clear the unsaved suffix.

Save-only extended objects in an imported global document are ignored. Loading a DataTable invalidates cached query plans before its replacement schema is queried.

`MAP_SET` resolves its target before evaluating the key and value. A missing target skips those arguments; release and recreation during evaluation do not redirect the pending write to the new Map.

### DataTable queries

DataTable queries support typed comparisons, row-dependent short-circuit boolean operators, parentheses, `IN`/`NOT IN`, `LIKE`, `IS NULL`, selected scalar functions, checked numeric and decimal arithmetic, string concatenation, conversions among supported scalar types, and stable multi-column sorting.

`AND` skips its row-dependent right operand when the left is false or null, preserving that left result. `OR` skips its row-dependent right operand when the left is true. Otherwise it treats one null and one false operand as false while preserving null when both are null. Constant subexpressions still prepare eagerly. `DT_NOCASE` controls case behavior and string comparison uses a pinned ICU root collation for host-independent ordering.

DataTable Boolean ordering is rejected for Boolean/Boolean or Boolean/string pairs, while supported ordinary Boolean/numeric comparisons remain available. Boolean-left IN rejects numeric choices. String-left IN compares the string conversion of its choices, including Decimal scale; ordinary string/numeric equality retains its separate numeric conversion rules.

`LIKE` uses the same linguistic comparison for literal, prefix, suffix, and substring patterns. Constant filter subexpressions are prepared even on empty tables; expressions requiring a row are not evaluated without one.

`IIF` evaluates only the selected dynamic branch; constant expressions can still fail during query preparation. `ISNULL` evaluates its replacement eagerly. Numeric `CONVERT` follows .NET binary-floating-point-to-Decimal rounding and floating-point string notation, including negative zero. `SUBSTRING` accepts computed Int32-range offsets and lengths, returning an empty string for zero length even past the end; string concatenation converts supported scalar operands. Dynamic `IIF` and `ISNULL` results may have different supported branch types, and consuming scalar functions validate the selected value at evaluation time.

Bracketed filter identifiers escape a closing bracket as `\]` and a backslash as `\\`. Sort identifiers instead use the outer brackets as delimiters and preserve the column name inside them; filter escaping is not applied to sort keys.

### DateTime values

DateTime row values accept date-only strings as midnight and then apply the column's `DateTimeMode` and timezone. Slash-separated dates use a deterministic two-digit year window of 1950–2049. Three- and four-digit years remain literal. Historical local offsets truncate the difference from the zone's current standard offset to whole minutes, matching the tested .NET timezone conversions. XML dateTime input retains its stricter syntax. Extra fractional-second precision is rounded to 100-nanosecond ticks. Query conversion to String uses the fixed `MM/DD/YYYY HH:MM:SS` representation.

DateTime filter comparisons and IN accept supported string date values in either operand order, using the existing query timezone. `Z` and `+00:00` describe the same query instant. Invalid date strings produce a filter error rather than a silent non-match.

Native DataTable XML imports preserve an active POSIX `TZ` rule when the system timezone has no IANA name. Tables without DateTime columns can also import using the normal `Etc/UTC` table default when the system timezone cannot be represented.

### Numeric values

Numeric literals use invariant syntax: integers widen to Decimal and then Double when necessary, fractional literals prefer Decimal, and exponent literals use Double. `SUM` and `AVG` accept integer, Decimal, Single, and Double columns, skip null cells, and return null when no non-null values remain. Integer averages truncate; Decimal arithmetic is checked. Integer expressions retain the source width and .NET promotion rules; binary operations check overflow, while unary negation follows the source type's wrapping or promotion behavior. `%` accepts only integer operands, matching the source runtime's DataTable expression rules.

Numeric comparisons convert supported string and Boolean operands to the numeric type's comparison representation. Single/integer comparisons round the integer to Single. `AVG(Single)` accumulates in Double and converts the final mean to Single, whereas `SUM(Single)` retains Single accumulation.

The query profile permits numeric/string coercion with integral literals and row-dependent expressions in `IN` lists. Typed cell writes also accept supported string-to-scalar conversions. These are Brera extensions to the active EmuEE behavior. Decimal string conversions use invariant syntax without thousands separators.

DataTable filter and sort expressions are limited to 256 KiB, 16,384 tokens, and 256 nested operations. Compiled query plans use a 1,024-entry, 8 MiB cache. `DT_TOXML` limits its combined schema and data output to 16 MiB, while save serialization preserves the complete validated table. Runtime Map, XML, and DataTable mutations enforce aggregate collection budgets also used by snapshot restore; independent VM snapshot and envelope limits still apply.

`DT_FROMXML` checks the replacement table against aggregate table, row, cell, and byte budgets before committing it. Validated save tables are reused during load and checked again against live and retained state at insertion. Staged tables can coexist with the next table being parsed, temporarily retaining up to two aggregate table budgets in addition to the input and existing VM/rollback state.

Decimal arithmetic uses a 96-bit coefficient, scale up to 28, and round-to-even when fitting a result; division retains available fractional precision rather than truncating to the operands' scale. Single-precision XML values are parsed directly as Single, and Single/Double string conversions use the corresponding shortest representation.

### DataTable mutations

Both variadic and array `DT_ROW_SET` overloads apply and validate each pair in sequence, retaining earlier successful writes if a later pair fails. Cell and row updates capture the selected row before evaluating later values, including when nested execution removes it; column and row guards run before operands they make unnecessary. Captured row identity survives suspension and snapshots. Variadic pairs are applied before evaluating the next pair, including reads and mutations through aliases. A later fault retains earlier pair writes, matching the reference; the internal bulk DataTable API keeps its separate atomic-constraint checks.

Row insertion reserves its TimePoint ID before evaluating names and values; mutation preserves argument evaluation order, reference aliases, nullability, integer clamping, duplicate-id behavior, and snapshot safety. A suspended host operation carries validated row data in the continuation so restoring it cannot evaluate arguments or insert a row twice.

`DT_CELL_GETS` formats supported cell values by index; by-ID reads require a string or null cell, matching the reference cast rule.

DataTable UNIQUE comparisons and their cached keys ignore trailing U+0020 and U+3000 consistently with query equality while retaining the stored text. `DT_NOCASE` allows ordinally distinct column names; a uniqueness conflict faults after changing the case policy.

DataTable filter and sort queries reject referenced string columns containing isolated UTF-16 surrogates. This column-wide validation also applies to `IS NULL`, `IS NOT NULL`, and `LEN`, even though those operations do not require collation. Queries that do not reference such a column remain available; storing and restoring its raw units is supported.

DataTable SELECT without an explicit sort follows the current profile's primary, unique, and retained query-index ordering. Query-created index metadata is bounded to 1,024 indexes and 65,536 fields per table within the existing table allocation budget; exhausting that admission reports an error instead of returning a different order. Quick continuations retain this metadata. Successful row writes, including same-value writes, invalidate it according to the reference lifecycle; XML game-save reloads start with fresh indexes.

### XML and XPath

XML and DataTable names, string cells, column defaults, and input defaults retain UTF-16 code units in the VM and quick continuations. Named-index metadata contains valid Unicode names; an isolated surrogate does not alias the replacement character. XML text must be valid Unicode and obey XML 1.0 character rules rather than being repaired with replacement characters.

Live XML documents retain programmatically assigned whitespace and empty text nodes across commands and quick continuations. InnerXml fragments preserve whitespace. Ordinary document loading retains the reference distinction between decimal whitespace references and literal/hex-only whitespace. XPath coalesces contiguous Text/CDATA for logical text selection and predicates while mutations still use the reference's first physical XmlNode.

The XML codec preserves declarations, namespaces supported by the subset, CDATA in supported positions, escaped names and text, and source-backed element serialization. DTDs, custom entities, unsupported schema constructs, and query expressions outside the supported grammar produce explicit faults. Supported XML uses deterministic serialization rather than reproducing every System.Xml quoting or empty-element convention.

Explicit `xmlns=""` resets survive named-document normalization and XPath access. Processing-instruction values containing their closing delimiter are rejected. XML node and depth budgets are checked before importing a tree, subtree insertion checks the destination's remaining capacity before allocation, and active or suspended temporary arenas share the aggregate snapshot budget.

Adding or replacing an independently parsed no-namespace fragment beneath a default namespace preserves its namespace through an explicit reset. XPath access before serialization and after reparsing observes the same namespace.

XML expressions retain their resolved document object across resumable argument evaluation, including release, recreation, and whole-document replacement. XML_GET and XML_SET validate their source and XPath before evaluating later operands. Supported positional steps retain their selected nodes, while supported live selections remain live. If a later operand mutates the same document and the XPath form cannot be resumed safely, the operation faults with `E_XML_REENTRANT`; ordinary queries and callbacks that leave that document unchanged continue normally. This is a bounded subset of .NET iterator behavior.

XML_GET keeps the full match count but projects only values that fit the output array. String-source mutations reevaluate their destination indices for writeback. Namespace selections retain their declaration identity across mutation and snapshots, including inherited and implicit `xml` bindings. Quick snapshots preserve detached objects while an expression still references them.

XML whitespace uses the XML character set rather than Unicode trimming; Map schema elements must have no namespace, and detached value fragments retain inherited namespace bindings.

Like EmuEE's `XmlDocument.SelectNodes(path)`, XPath rejects prefixed name tests, including `@xml:lang`, because no namespace manager is supplied. Use `lang()`, `name()`, `local-name()` or `namespace-uri()` in predicates. The implicit `xml` binding remains visible on the namespace axis.

XPath element-name projection retains namespace prefixes whether later operands are literal or computed. Attribute axes use source declaration order. Namespace axes walk the current element and then its ancestors, using reverse declaration order at each level, suppressing shadowed prefixes and retaining the implicit `xml` binding. The same order applies to positional predicates and grouped or union results.

XPath node-set comparisons use existential matching; inequality is independent of equality, and numeric predicates compare the exact position. String functions preserve UTF-16 units, including isolated units produced by substring operations, following the .NET profile. Parsing admits at most 65,536 tokens and a branch complexity of 256; flat logical terms are evaluated iteratively. Exceeding these bounds reports an XPath error before evaluation.

ADD, REMOVE, and partial REPLACE retain the nodes selected before later arguments run, including nodes detached by a nested mutation. GET and SET keep their existing evaluation timing. Named objects use stable node identities while a selection is pending; mutable string sources use independent per-call documents. Multi-target ADD and REPLACE move one imported object between targets, matching EmuEE: the final tree can contain one added or replacement object while the returned count remains the original selection count. Removing a node without a parent returns zero for a single selection and does not reduce the captured count for a multi-selection.

`XML_SET` InnerXml supports attribute fragments and whole-document replacement, including declarations. XML depth counts retained leaf nodes and attributes as well as elements; the limit is 512 in Wasm and 8192 in native execution.

## Regular expressions, collation, and approximations

The regex engine keeps a linear fast path for ordinary patterns and supports the compatibility features required by the runtime, including look-around, backreferences, named and numbered captures, replacement context tokens, and the supported balancing-group capture-stack behavior. Invalid patterns fault with a source span.

Regex casing follows the active profile's invariant .NET culture. Assertion conditionals and quantified lookarounds retain their captures, and `\G` remains anchored to the previous match end when iteration advances past an empty match. Backend-specific flags and non-.NET group or escape syntax are rejected. Inline options stop at their enclosing group, and nullable repetition preserves the terminal empty capture. Regular nullable patterns use a bounded linear-memory execution path; features outside that path use the existing bounded backtracking engine.

`Is...` Unicode properties use the supported .NET block ranges rather than Unicode script membership. Word boundaries use .NET's boundary character set, including ZWNJ and ZWJ; these two characters remain excluded from `\w`. Zero-prefixed octal and control-character escapes are supported.

Regex iteration preserves a valid empty match immediately following a nonempty match and advances an empty match by one UTF-16 unit. All regex execution paths use the same iteration policy.

Assertion-condition regex captures retain the reference parser’s public slots, including unused slots; lookbehind uses the shared engine to preserve right-to-left capture behavior.

### Collation and numeric formatting

Host .NET culture tables are not used for deterministic runtime ordering. String sorting and DataTable comparison use the pinned ICU root collator; results can differ from a host configured with a different culture or collation version.

Numeric formatting is also host-independent. Integer formatting supports binary `B`/`b` and the general-format precision behavior of `R`/`r` used by the current profile. Currency formatting uses the invariant currency symbol rather than a host-specific monetary symbol.

Static TIMES factors are parsed as binary64 before multiplication. Default mode converts that parsed factor to a .NET-style decimal; `TimesNotRigorousCalculation` uses binary64 multiplication. The documented dynamic numerator/denominator accommodation remains a separate syntax rule. Transcendental functions such as EXPONENT use platform math, so native and Wasm results can differ by a floating-point rounding step.

The platform-specific contracts are described here and checked by focused runtime tests. Those checks establish the stated behavior, not pixel-identical rendering or byte-identical serialization on every host.

The compatibility profile records deliberate syntax and translator accommodations in `spec/compatibility.json`. These include trailing expression separators, dynamic `TIMES` ratios, parenthesized variable targets, and the whitespace-separated `TIMES` form. Each rule states its accepted input, semantics, and approximation reason; compiler tests cover these syntax accommodations.

## Graphics and host capabilities

Canvas graphics, sprites, background layers, audio, HTML islands, and image resources are owned by the browser host. VM graphics instructions suspend through typed host requests and resume with command-specific results or faults. Resource loading, decoding, clipping, and geometry checks follow each command's contract; a missing resource does not make every graphics operation a VM fault.

### Graphics and HTML output

Direct `CBGSETG` and `CBGSETBMAPG` registrations retain their graphics ID across `GDISPOSE`. They are inactive while that image is uncreated and become active again when the same ID is recreated. A graphics layer keeps its registration-time source and destination dimensions; the button map uses the recreated image's current dimensions. Explicit CBG clearing still removes the registration.

HTML islands have a console-relative origin and their own style scope. Clearing an island does not clear ordinary console rows. Bitmap text and game-provided images keep their source dimensions; the user font setting affects console text, not pixels already drawn by the game.

HTML measurement decodes ERA attribute escapes consistently with output. Substring splitting ignores comments structurally and consumes an indivisible first glyph or image even when it exceeds a positive width budget; later content is deferred to the next line. This progress rule improves legacy edge behavior without changing ordinary wrapping or the static-only image mapping contract.

Line splitting measures prefixes without the viewport-width clamp. Image measurement obtains sprite dimensions without allocating render URLs, so measuring an image does not consume the generation's rendering quota. Ordinary static sprite drawing shares the bounded parent-bitmap cache with client backgrounds. GIFs and color matrices that need original transparent RGB retain direct parent decoding.

`CHKFONT`, `GSETFONT` and `GGETTEXTSIZE` share the same font availability check. It uses registered project fonts, loaded browser faces and a metric-based check for system families. If the family is unavailable, `GSETFONT` returns zero and retains the previous font, and `GGETTEXTSIZE` returns zero dimensions. The system check is approximate and can miss aliases or metrically identical fonts.

Project files retain their weight and italic metadata. Graphics text uses Canvas metrics rather than System.Drawing, so font availability and glyph measurements can differ between hosts.

Tooltip layout maps supported flags to CSS, positive tooltip font sizes use CSS pixels, and system color names use a fixed palette rather than the current Windows theme.

Graphics canvases retain Brera's 4096-pixel per-axis limit. Setting the console history preference to zero removes the user-selected line limit, not the model's safety limits of 20,000 lines, 100,000 nodes, and 8,388,608 UTF-16 code units of text.

Sprite source images can be up to 8192 pixels per axis, including sources used by background layers; this does not raise the graphics-canvas limit. Resource writes and deletes advance the resource generation, discard stale reads, and refresh background sprite metadata in both provider-backed and memory-only sessions. Client-background bitmap leases retain bounded caches while allowing accepted layers and animation frames to render through eviction or a bounded crop.

When divisions interleave with CBG, redraw groups layers by division depth and stages cropped canvases; the retained frame plus staging and replacement canvases are limited to 67,108,864 pixels. If the limit is exceeded, the previous frame remains visible. Without divisions, redraw stages one viewport-sized back/front canvas pair. Stale or cancelled frames are discarded. Missing-image caches have bounded entry and byte counts.

Replacing the shared memory overlay during Quick Load or replay rollback invalidates decoded file images and affected sprite resources in active hosts. Pending graphics loads cannot install an image from the replaced overlay. `GSETCOLOR` replaces the selected pixel instead of alpha-compositing it; Canvas premultiplied storage can still quantize RGB channels at partial alpha.

`GETLINESTR` expands rules using logical Unicode display cells instead of default-font pixel measurements. `DRAWLINE` also accepts the legacy `-` and `=` literal forms as an explicit extension. These layout rules do not make browser and native font rasterization identical.

### Host capabilities

| Builtin | Environment | Behavior |
|---|---|---|
| `UPDATECHECK` | Browser, desktop app and player | A result of `2` means the user accepted the update and Brera requested that the link open. The browser or WebView may still block it. |
| `GETMEMORYUSAGE` | Desktop app and player on Linux and Windows | Returns [resident memory in bytes](runtime.md#host-measurements) for the application and its WebView processes. Raises `E_HOST_REQUEST` if Brera cannot verify process ownership. |
| `GETMEMORYUSAGE` | Browser on any OS, desktop app and player on macOS | Raises `E_HOST_REQUEST` because the measurement is unavailable. |
| `CLEARMEMORY` | Browser, desktop app and player | Returns `0` without requesting garbage collection or trimming the process working set. |

## Unavailable builtins

`CALLSHARP` invokes C# plugin methods in Emuera.EM. Brera has no C# plugin host. Scripts can compile with `CALLSHARP`, but executing it stops the game with `E_BUILTIN_UNSUPPORTED` at the call site.