# Test Guide

Brera tests the Rust compiler and VM, save codecs, the worker protocol, and browser rendering in separate layers.

## Quick Run

```sh
npm test
npm run test:precommit
npm run test:release
```

`npm test` selects suites for staged, unstaged and untracked changes relative to `HEAD`. Inspect the plan with `npm run test:affected:list` or find the execution report in `build/test-affected.json`.

- A clean worktree, an unknown path or deletion of a standalone test, runtime TypeScript file or `brera.html` selects the full precommit suite.
- A changed `brera.html` selects freshness, runtime and size checks alongside suites for other changes.
- Production Rust changes in `brera-core` and `brera-vm` also select HTML freshness. Rebuild with `npm run build:min` before testing changes to the bundled engine.
- `npm run test:fast` runs only the fast checks.

The selector follows static imports through test helpers from the precommit entry points. A change under `web/runtime/` also selects tests that directly import the module or name its literal TypeScript path in an esbuild fixture. Traversal stops at the runtime module.

Keep explicit rules in `test-impact.json` for indirect behavior, computed paths, generated artifacts, and cross-language checks. Registered standalone test edits run that test with its declared HTML requirement. When a test matches multiple rules, the plan keeps one execution with its original wrapper.

Whitespace checks cover staged, unstaged, and untracked files.

`test:precommit` runs the deterministic Rust, TypeScript, Go, browser, generator, and affected-selection checks. Its HTML freshness check generates a minified file in a temporary directory and compares it with the tracked `brera.html`. Use `npm run build:min` to update that file.

`test:release` runs `test:release:portable`, which adds fuzz, visual, and size gates, followed by `test:release:performance` on the reference host. Both stages are required for release and can run independently. Portable gates do not require game sources or external analyzers.

Go-backed tests share the standard Go build cache by default. Set `BRERA_TEST_GOCACHE` to an absolute cache directory to choose another location. An explicit per-test `GOCACHE` override still takes precedence. Temporary work directories remain isolated.

`spec/runtime-config.json` is the canonical runtime configuration registry. Normal validation checks its shape and typed defaults without requiring external source files.

Regenerate its checked-in TypeScript form with `npm run gen:runtime-config`; use `npm run gen:runtime-config -- --check` to verify freshness.

`test:compat` checks self-contained fixtures for console layout, input deadlines, macros, strings, sprites, audio, and DataTable behavior.

`regex-shared-cases.json` contains C# `Regex.Replace` oracle results as `[pattern, source, replacement, expected]` tuples shared by Rust and browser tests. These are .NET BCL results rather than Windows Emuera execution traces. `data-table-compat-browser.mjs` checks query conversions, UTF-16 intermediates, CDATA and snapshot restoration.

`datatable-numeric-cases.json` records System.Data results from `oracles/datatable-numeric.csx`. Int64 values use decimal strings to avoid rounding in JSON readers. `oracles/xml-nodes.csx` checks node names and XML serialization against System.Xml. `choice-whitespace-cases.json` is shared by the Rust output tracker and the TypeScript choice parser.

## Portable traces

`npm run test:trace` checks the current CLI without an external runtime or Git history. `cargo run -p brera-cli -- trace fixture.json` accepts version 1 fixtures and emits version 1 traces: integers are decimal strings, ERA strings are UTF-16 code-unit arrays, and `outputOps` retains operation boundaries and attributes.

`outputLines` is a readable summary. `outputLineUnits` preserves its UTF-16 units. Neither replaces the operation-level trace. Host requests are recorded as unsupported. Quit events are recorded without exiting or restarting a host application.

Execution defaults to 10 million instructions, 8 MiB of trace output, and 30 seconds of VM execution. Override these with `--max-instructions`, `--max-output-bytes` (minimum 512), and `--timeout-ms`. Test harnesses also impose a subprocess deadline so compilation or a single long-running VM operation cannot stall a suite indefinitely.

## Fuzzing

Install nightly Rust and cargo-fuzz before running either command or the release gate.

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
```

```sh
npm run fuzz:check
npm run test:fuzz
```

The independent `fuzz/` workspace has libFuzzer targets for ERH/ERB compilation, project assembly, save decoders, and the Worker MessagePack entry point. `fuzz:check` compiles every target without running it. `test:fuzz` requests a ten-second campaign per target and is part of release verification. Seed-corpus initialization completes before the time limit can end a run, so a large corpus can exceed the requested budget.

The suite uses one isolated temporary build directory and removes it after its processes stop. If cleanup cannot be confirmed, the directory is retained and its path is reported. The suite preserves the ambient `CARGO_TARGET_DIR` and `fuzz/corpus/`. The scripts explicitly select nightly and leave the repository's stable toolchain unchanged.

## Visual Regression

Browser tests use the exact Chromium revision managed by the installed Playwright package. Install it before running the suite:

```sh
npx playwright install chromium
```

For a workspace-local browser cache, set `PLAYWRIGHT_BROWSERS_PATH` to an absolute path under `build/` for both installation and test commands. `BRERA_SYSTEM_CHROMIUM=1` explicitly tests `/usr/bin/chromium`, and `BRERA_CHROMIUM_EXECUTABLE` selects an explicit executable. Neither mode is a silent fallback for missing managed browsers.

Browser tests put temporary profiles and artifacts under `build/.test-tmp/` rather than the system temporary directory. Set `BRERA_TEST_TMPDIR` to an absolute path to use another test temporary root. Playwright still creates separate profiles and removes them when each browser closes.

```sh
npm run test:visual
```

The portable Chromium fixture renders the real console model, renderer, TUI stylesheet, and bundled font. The fixture also uses the bundled font for its toolbar and input bar so system font substitutions do not change their geometry. It covers transient map output, Unicode cells, colors, alignment, choices, and input state. Comparison uses exact decoded RGBA pixels and image dimensions, not PNG compression or metadata bytes. Intentional visual changes require `npm run test:visual:update` followed by inspection of `tests/visual/console.png`.

Geometry assertions remain independent of the screenshot so updating it cannot hide those regressions.

## Resource-Bounded Soak Tests

Run the resource-bounded synthetic workload separately with:

```sh
npm run test:soak:synthetic
```

The portable synthetic soak runs the real Wasm Worker through 10,000 transient redraws, 1,000 input generations, repeated continuation restore, and compatible hot reload. It has a 30-second, 1.5-GiB, two-core budget and is selected only by affected runtime, console, input, and persistence changes. It is also part of the portable precommit gate.

On Linux, `run-budgeted.mjs` samples the child process tree through `/proc`, applies CPU affinity when `taskset` is available, and terminates the process group on a wall-time or RSS violation. RSS samples can miss short-lived peaks, and detached descendants that leave the process group may escape cleanup. The report records these limits explicitly. Other platforms retain the wall clock limit and record degraded enforcement. Successful runs write compact metrics to `build/soak/`.

## Current Suites

| File | Scope |
|------|-------|
| `protocol.mjs` | MessagePack transport and protocol validation |
| `project-host.mjs` | Provider capabilities and memory-only overlay behavior |
| `project-selection-browser.mjs` | Folder selection and timed input after cancellation |
| `provider-http-concurrency.mjs` | Concurrent directory reads, cancellation and cache invalidation |
| `zip-project-browser.mjs` | ZIP game launches, persistent and memory-only save transfers, and archive replacement |
| `quick-store-browser.mjs` | Quick-save backend precedence across browser reloads |
| `replay-import-browser.mjs` | Playback and resource matching with [synthetic image fixtures](fixtures/replay-resources/README.md) |
| `hot-reload-transaction-browser.mjs` | Reload cancellation, rollback and timed input |
| `console-text-clipping-browser.mjs` | Glyph overflow and line spacing |
| `source-persistence.mjs` | Editor source encoding, verified writes, and rollback |
| `project-index.mjs` | Static HTTP project index and source-pack generation |
| `extension-manifest.mjs`, `extension-library-browser.mjs`, `extension-manager-browser.mjs` | Game packages, mixed sources, installation, dependency checks and patch review |
| `source-patch.mjs` | `PATCH*` and raw/patched/Rename order |
| `runtime.mjs` | Public API, worker, project loading, host suspension, quick save |

## Performance

```sh
npm run bench
npm run test:performance
npm run test:performance:suite
```

`test:performance` warms up twice and runs a two-million-iteration native VM workload nine times. It compares the median with the fixed limit in `performance-baseline.json`. The absolute gates check the configured reference platform, architecture, and CPU before measuring. They still require a quiet reference host.

`test:performance:suite` measures individual VM workloads. Only workloads in `performance-suite-baseline.json` have release thresholds. A null baseline marks a measurement without a threshold. `characterLiteral` increments a character flag through `TARGET`, and `rowSum` scans a 10,000-cell row once per 1,000 loop iterations.

Set `BRERA_BENCH_RUNS` to another odd value of at least three only for local investigation. `BRERA_BENCH_WARMUPS` controls discarded warmup runs (default two). Reports retain raw samples and record the CPU, Node version, and host load. Builds and browser suites should not run concurrently with timing measurements.

For a paired comparison, build both revisions with the same Rust toolchain, profile, and flags into separate immutable executable files, then run:

```sh
node tools/compare-performance.mjs --baseline build/before-cli --candidate build/after-cli --cpu 2
```

The comparator alternates execution order and verifies binary hashes before and after measurement. It applies the threshold to the median of matched candidate-to-baseline ratios and reports both individual medians. Baseline samples must be positive.

If a workload exceeds the threshold, the comparator repeats the affected group. A second exceedance exits with status 1. Disagreement exits with status 2 and retains both sample sets as inconclusive.

Use `--cpu` to pin child processes on Linux. Omit it on other platforms. Use `--iterations 1000000` for a longer comparison without changing the fixed gate.

The workload suite runs the executable reported by Cargo, including external target directories and platform-specific executable names.

## Writing a Regression

1. Reduce the issue to the smallest practical ERB/CSV fixture.
2. Specify the expected result and the compatibility contract being checked.
3. Keep parser, VM, and renderer assertions in separate tests.
4. Confirm that the assertion fails before the fix.
5. Verify equivalent behavior in the worker and test host.
6. Keep regression cases self-contained and commit reduced fixtures.

Inject automatic inputs and watchdog overrides through the test host. Keep test-only globals out of the production runtime.

### Builtin conformance fixtures

Declare subjects with `builtin` or `builtins`. Each supported builtin needs passing normal, boundary and error fixtures of its own. `relatedBuiltins` provides audit context without contributing coverage.

| Outcome | What the fixture checks |
|---|---|
| Success or runtime fault | Compiler usage metadata must include every subject. Use `preFaultOutput` to check output before a fault while retaining one expected outcome. |
| Compile diagnostic | Invalid calls may emit no code. Check the owning function and the subject on the diagnostic line. Arity and type errors must identify the expected builtin even in nested calls. |
| Quit | Require a Quit event with the expected restart and confirmation flags. A Halt event fails the check. |

The default diagnostic owner is `SYSTEM_TITLE`. Set `diagnosticFunction` for another owner. Use `diagnosticStatement` when a structural or deliberately malformed line differs from the subject's spelling.

## Release Verification

```sh
npm run test:acceptance
```

This alias runs both release stages. The precommit stage builds a temporary minified HTML file and compares it with `brera.html`. See [Release](../docs/development.md#release) for the distribution build and complete sequence.

Finally, inspect `git status` for unintended game, save, or screenshot changes.

## Concurrency and timeouts

Runtime event waits and browser evaluations use deadlines and clean up failed runtimes. Ordering tests use observable synchronization such as readiness signals and lock attempts. Time limits bound failures and do not establish event order. Test artifacts use the workspace temporary root described under [Visual Regression](#visual-regression).
