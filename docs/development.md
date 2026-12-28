# Development

Start with [Setup](#setup), then choose a [build](#builds) or run the [tests](#tests). See [Runtime architecture](runtime.md) for runtime behavior and ownership contracts.

## Source Layout

```text
cmd/brera-gen/          HTML asset loading, locking, generation, and publication
cmd/brera/              desktop app entry point
cmd/brera-player/       game-local player entry point
runtime/
  index.html
  style.css
  fonts/
    brera-era-mono.woff2
web/runtime/            strict TypeScript host, UI, and Worker
crates/                Rust compiler, VM, codecs, Wasm ABI, CLI, and binding tool
spec/                   executable registries
build/runtime/          generated Wasm and browser bundles
build/app/              desktop app binaries
build/player/           player binaries and generated player HTML
build/generators/       registry generator publication locks and journals
build/locks/            shared desktop publication locks
brera.html             generated distribution
```

### Rust Workspace

| Crate | Responsibility |
|-------|----------------|
| `brera-string` | Lossless UTF-8/UTF-16 ERA strings and wire serialization |
| `brera-regex` | .NET-compatible UTF-16 regex engine and capture/replacement API |
| `brera-model` | Program, instruction, expression data, layouts, verifier, diagnostics, and generated language registries |
| `brera-core` | Preprocessing, parser, HIR, compiler, linker, dynamic expression/form compilation, and compatibility facade |
| `brera-vm` | Deterministic execution, variables, characters, input, output, host suspension, RNG, and snapshots |
| `brera-codec` | Project CSV parsing and DAT/ESAV/rsav codecs |
| `brera-wasm` | Versioned Worker ABI |
| `brera-cli` | Native conformance and performance harness |
| `brera-build` | Wasm binding generation |

`brera-string` has no workspace dependencies. Both `brera-model` and `brera-regex` depend only on it, and `brera-core` consumes all three. Codecs and VM retain the `brera-core` facade, including the expression/form compilers used during execution.

## Setup

Install [Go 1.27.0 or later](../go.mod), [Rust 1.91 or later](../Cargo.toml), Node.js and npm. Use Node.js 22 or later for the tests, which use `Promise.withResolvers()`. Run all commands from the repository root.

```sh
rustup target add wasm32-unknown-unknown
npm install
```

npm installs TypeScript, esbuild, Binaryen, and Playwright. For browser tests, also [install Chromium](../tests/README.md#visual-regression).

Release checks also require [nightly Rust and cargo-fuzz](../tests/README.md#fuzzing).

## Builds

### Browser

```sh
npm run build          # readable development build
npm run build:min      # minified distribution
```

Both commands compile TypeScript and generate `brera.html`. The distribution build minifies CSS and JavaScript. Run the generator directly with `go run ./cmd/brera-gen`, or use `npm run build:core` to produce only the Wasm and browser bundles under `build/runtime/`.

When `CARGO_TARGET_DIR` is set, the runtime build uses a separate subdirectory under `brera-worktrees/` for each checkout. This keeps concurrent builds from picking up another checkout's Wasm.

### VM profiling

Run `BRERA_VM_PROFILE=1 go run ./cmd/brera-gen -src runtime -out brera-profile.html -minify` for a local diagnostic build. Open the browser console, enable debug messages and filter for `BRERA_PROFILE`. The worker prints a tab-separated report at each input prompt, halt or fault.

Each row shows function entries, time in the function itself and time including callees, in milliseconds. Times cover VM execution between prompts and exclude waits for input and host responses. Inclusive times overlap. Use a regular build for latency comparisons because timing each call adds overhead.

`BRERA_SEARCH_PROFILE` groups array search requests, cache hits, inspected cells and invalidations by variable and caller. `BRERA_SEARCH_CAPACITY` separates evictions at the cache limit from global clears and reports oversized keys and peak usage. Both cover the interval since the previous report.

### Experimental Wasm JIT

The player includes the JIT. Enable **Settings → Runtime → JIT compilation** to try it. It starts disabled and the player remembers the setting. The controller checks the current value before each run, including background tasks. The setting and compiled code stay out of saves and snapshots.

Compare both modes in the same HTML file with these commands.

```sh
npm run build:min
node tools/compare-jit.mjs
```

The comparison checks output, yields and replay digests for loops, calls, character arrays, string arguments and returns, and mixed execution. It also reports a synthetic loop median. Measure gameplay separately.

After 128 visits the VM considers an expression function, a counted loop, a region of up to 64 instructions or an individual `RETURNF` expression. A region can follow forward branches and resume interpretation at the first unsupported instruction on the selected path. A return expression can compile even if the function body needs the interpreter. Each compilation can span up to 256 instruction sites across ten levels of calls.

Supported operations include integer arithmetic, conditional expressions, integer `GROUPMATCH`, literal case dispatch and selected string operations. The compiler folds constants and reuses repeated terms within short, pure integer expressions. It can inline straight-line functions and compile argument calculations together with their callers. Calls can use literal defaults and forward string results.

When a function starts with `SELECTCASE` on a string parameter, a literal argument can select the branch at compile time. If the whole function cannot compile, the VM can also compile frequently used branches separately. Aliases that jump to the same branch share compiled code. The VM fills omitted literal arguments before counting visits or selecting a branch. Calls that need a computed default stay in the interpreter. Explicit arguments can still use compiled code.

For simple integer conditions the VM can skip indexed reads and string operations on the untaken branch. This applies to the first split in a straight path and to simple conditional expressions. Reads shared between paths are prepared unconditionally. A compiled loop can change the condition between iterations, so it keeps its own input preparation.

Generated code stages writes in a scratch buffer. Loops reuse invariant reads and process up to 512 integers or string emptiness flags at once. For sequential reads the VM checks dense integer slices before passing their addresses to the current invocation. For computed indices into short arrays it copies the row into consecutive 64-bit slots and checks each index. Loops with early exits adapt the batch size to recent scans. If only the leading conditions compile, the VM can skip iterations that continue and resume at the first instruction that needs the interpreter.

After a successful run the VM commits executed writes and charges the actual instruction count. Consecutive assignments that always execute together share a counter weighted by the number of instructions. The interpreter handles unsupported operations, insufficient budgets, debugging and writes that could change a sparse array's storage layout. A trap discards temporary results and disables the site. Disabling the JIT, restoring a snapshot or reloading a program clears compiled code.

The VM periodically compares interpreted and compiled time per instruction. For calls, blocks and returns the two sample positions rotate through each group of 16 eligible visits to cover periodic inputs. Only live loop batches advance the sampling clock. Timed batches are limited to 512 iterations, and their interpreter samples must match the iteration count and exit path. The VM samples longer batches less often. It retires sites with a clear slowdown or 16 consecutive input preparation misses. A site waiting for cache space can compile when a slot opens.

The VM also batches simple character array assignments, additions and subtractions with JIT on or off. These loops read and write in iteration order, including when the source and destination overlap.

At debug level, `BRERA_JIT` reports changes to the cache even if every candidate was rejected. `compiled` shows current occupancy and `compile_ms` includes failed attempts and retired sites. `unrecovered_ms` estimates the outstanding cost for measured sites and rejected attempts. `unmeasured_ms` separately tracks compilation cost for sites without a valid comparison.

Counters ending in `_total` cover the cache lifetime. `loop_pairs_total` counts matched loop samples and `misses_total` counts failed input preparations. Other counts cover the interval since the previous report. `blocks` counts region executions and `expressions` counts separately compiled returns. `specialized` counts successful runs of compiled code containing a preselected string branch, once per invocation even inside a loop.

Enable JIT in a [profiling build](#vm-profiling) to run compiled code and inspect individual sites. `BRERA_JIT_PROFILE` records eligibility or a rejection reason and bytecode position. `BRERA_JIT_SITES` counts visits to rejected sites and reports successful runs, instruction counts and total preparation, execution and writeback times per interval. `first_ms` retains the first successful run time, excluding compilation. Compiled calls share their enclosing VM frame in `BRERA_PROFILE`. Disable JIT to measure interpreter calls separately.

`BRERA_JIT_SKIPS` reports calls requiring computed defaults (`defaults`), runs blocked by sparse storage (`sparse`) and failed loop row preparations (`rows`) during the interval.

### Native Applications

Both desktop builds stage their embedded HTML separately from the source tree. To run either executable, Linux needs WebKitGTK 4.1 or 6.0, Windows needs the WebView2 Runtime, and macOS uses its built-in WebKit framework.

#### Desktop app

```sh
npm run build:app
./build/app/brera
```

On Windows, run `build/app/brera.exe`. The app opens the standard Brera project picker in a native WebView. Use the system directory dialog to grant read/write access to local project and extension folders. The app remembers their absolute paths in `brera/directories.json` under the operating system's user configuration directory so you can reopen them after a restart.

#### Standalone player

```sh
npm run build:player
cp build/player/brera-player /path/to/game/
```

On Windows, copy `build/player/brera-player.exe` instead. Run the copy from the game folder. The player embeds the complete runtime and treats the executable's directory as the game root. It starts a private loopback server, opens the game in a native WebView, and exits when the window closes.

#### Cross-platform builds

Use `npm run build:app:all` or `npm run build:player:all` to build the corresponding executable for Linux, Windows, and macOS on both amd64 and arm64.

### Third-party notices

The generator embeds the JavaScript and data notices from `runtime/THIRD_PARTY_NOTICES` and the font license from `runtime/fonts/OFL-1.1.txt`. App and Player embed their generated HTML unchanged.

### Pipeline

1. Cargo builds `brera-wasm` for `wasm32-unknown-unknown`. The player build sets `brera-core` to `opt-level = 3` to speed up game compilation. Native builds keep their workspace profile.
2. `wasm-opt -O3` optimizes the module and `brera-build` generates its JS ABI. `BRERA_WASM_OPT_LEVEL` accepts `-Oz`, `-O2`, or `-O3` for reproducible size and speed comparisons.
3. esbuild bundles the Worker without the Wasm payload and bundles the main-thread UI.
4. The Go generator embeds both bundles, HTML, CSS, WOFF2, and the validated final wasm-bindgen Wasm as deterministic gzip bytes encoded in base64 inside the inert `#brera-wasm` asset script. The `.wasm` build artifact itself remains uncompressed.

`brera-build` uses the workspace's pinned wasm-bindgen support libraries; the build invokes it through Cargo. Wasm optimization uses the Binaryen executable installed by npm.

Wasm builds remap the workspace, Cargo home, target directory and Rust sysroot to `/brera`, `/cargo`, `/brera-target` and `/rust`, respectively. The build queries `rustc --print sysroot` so standard library paths omit the local toolchain directory. The mappings preserve the target's stack-size setting and the precedence of explicit environment flags. Reproducible artifact comparisons require the same toolchain and compiler options.

### Publication and Recovery

Build supervisors hold a kernel lock while their children run. An old timestamp does not authorize stealing a live lock. Missing, malformed, or unverifiable owner identity requires manual recovery. Go caches and temporary files default to the workspace's `build/` directory, while explicit environment settings take precedence. Desktop compilation uses its staging directory for temporary files.

Publication journals record artifact digests and rollback progress. Recovery validates backups before removing published files and preserves conflicting outputs for manual recovery. If cancellation cannot confirm subprocess termination, staging is retained and its path is reported. Runtime staging has a `.runtime-undrained.json` marker in this case.

### Custom HTML Templates

Custom `-src` templates are parsed with Go's `html/template` and should retain the `.BuildTime`, `.CSS`, `.JS`, and `.WASM` placeholders. `.WASM` contains the validated base64 gzip payload for the final wasm-bindgen artifact, not the pre-bindgen optimization intermediate. Place it before the executable JavaScript:

```html
<script id="brera-wasm" type="application/octet-stream">{{ .WASM }}</script>
```

The generator validates the rendered HTML before replacing the output file. The asset must be a unique HTML script outside inert template content, with the ID and type above and the exact generated payload. The rendered `.JS` must also appear in an executable inline script outside inert template content. Comments, missing or conditional payloads, duplicate IDs, and stale Wasm bytes are rejected.

### Build Storage

Rust development and test profiles keep line tables but disable incremental artifacts to limit `target/` growth. The fuzz suite uses and removes an isolated temporary build target while preserving `fuzz/corpus/` and ordinary Cargo targets. To reclaim Rust build storage explicitly:

```sh
npm run clean:rust
```

## Source Ownership and Generated Contracts

- edit Rust in `crates/`, browser modules in `web/runtime/`, and shared assets in `runtime/`;
- edit builtin, variable, and compatibility contracts in `spec/` and the runtime sources;
- do not hand-edit `build/runtime/` or `brera.html`.

`spec/builtins.json` owns builtin signatures, profiles, and implementation status, including Brera extensions and expression functions' command forms. `npm run gen:builtins` preserves explicit status and enabled command forms while rebuilding fixture links and derived command metadata. Registry validation checks status, fixture identities, and declared errors. The lowering check inspects compiler wiring. The VM conformance suite verifies execution and covers the registered normal fixtures for supported builtins.

Compiler cache invalidation and continuation compatibility are separate concerns. Change the compiler semantic version when compiled source semantics change; change the continuation ABI only when the suspended-state contract changes.

## Project Source Indexes

Use the browser's project source scanner as a read-only preflight against an unpacked folder or an existing HTTP build input.

```sh
npm run check:project -- /path/to/era --target browser-loose
npm run check:project -- /path/to/era --target http-index
npm run check:project -- /path/to/era --target http-pack
```

The default is `browser-loose`. Index and pack checks require the corresponding artifact in the folder and use the browser's artifact parsers without requesting the server. These checks cover source discovery, decoding, and admission limits. A project needs at least one admitted ERB or ERH source, and indexed project files selected by the scan policy must exist. To check excluded startup functions after native compilation, use `brera-cli check <project> --require-startup`.

On static HTTP hosts, publish the source pack alongside the index and regenerate both with every source change. The index lists paths, so the browser still fetches and revalidates each file. The pack combines the source bodies into a single download. Use live files for projects edited over WebDAV.

```sh
npm run gen:project-index -- /path/to/era
```

Pack generation checks source identities and revisions throughout discovery, packing, and verification. Changes reject the staged pack and preserve existing artifacts. Avoid editing the project during generation because it is not an atomic snapshot. Source-file symlinks are rejected and directory symlinks are not followed. Generated artifacts follow UTF-16 ordinal loose discovery order. When `SortWithFilename` is disabled, regenerating older packs and indexes may change duplicate-definition precedence. Hand-ordered existing manifests retain their supplied order.

The generator uses the runtime's file admission and full-path configuration selection across directory spellings. It applies the 20,000 admitted-file limit before publishing either artifact.

Generated file sets use same-directory hard links to publish staged files without replacing a concurrently created destination. The output filesystem must support hard links. Recovery retains the journal and backups when repairs would combine outputs from different generations.

The HTTP index generator coordinates publication through `.brera-generator` in the canonical project root. Exclude this directory from files served to clients because its lock contains process metadata. A canceled publication attempts rollback. On startup, the generator also recovers matching journals from the current workspace's previous journal directory. If a backup from another workspace remains, rerun its generator there to recover it before publishing again.

Source-pack staging and its process ownership records also stay under `.brera-generator`. Later runs remove stages whose same-host owners are confirmed dead, while preserving active and unowned files.

## Tests

| Command | When to use it |
|---|---|
| `npm test` | Run fast checks and suites selected for staged, unstaged, and untracked changes. A clean worktree runs the precommit suite. |
| `npm run test:affected:list` | Preview which suites the current changes select. |
| `npm run test:precommit` | Run the full precommit suite, including Go tests and the generated HTML freshness check. |
| `npm run test:release` | Run both [release stages](#release), including performance checks on the reference host. |

See the [Test guide](../tests/README.md) for suite boundaries, environment settings, and reproduction commands.

### Test Layers

The test layers are:

1. parser and expression semantics;
2. VM commands, events, arrays, and int64 behavior;
3. save codec round trips and malformed input;
4. project discovery, overlays, and hot reload;
5. worker/host protocol;
6. DOM, layout, graphics, and input smoke tests;
7. synthetic soak and performance regressions.

Observed target-runtime behavior establishes compatibility expectations; focused test fixtures establish Brera's independent implementation.

### Fixtures

Use focused, self-contained fixtures where they protect reproducible bugs, nontrivial logic, or important failure paths.

### Parser and VM

- Check string/numeric type inference and signed int64 boundaries.
- Verify command and expression forms separately, including failure paths relevant to the change.
- Check affected caches and hot-reload invalidation.

### Console and UI

- Test with Auto Choices both enabled and disabled.
- Check alignment, colors, font metrics, history, and redraw replacement.
- Verify keyboard, pointer, touch, and value-less waits.
- Capture desktop and mobile screenshots for visual changes.

### Saves

- Test affected writable, read-only, WebDAV, memory-only, and browser-storage paths.
- Check persistence and backend fallback order.
- Verify exact continuation validation and incompatible-load rejection.

## Release

Set the workspace version in `Cargo.toml` before building. Both the About panel and the VM embed this version.

```sh
npm run build:min
npm run test:release
cp brera.html index.html
```

Commit both HTML files and the updated Cargo lockfile with the version change. Between releases, update only `brera.html`.

This rebuilds the minified distribution, then runs `test:release:portable` followed by `test:release:performance`. The portable stage runs precommit, fuzz, size, visual, and whitespace checks. The performance stage runs the absolute gates on the configured reference host. Both stages are required for release and may be run independently. `npm run test:acceptance` is an alias for the same release gate.
