# Brera Documentation

## Playing a game

| Guide | What it covers |
|---|---|
| [Getting started](getting-started.md) | Open a game, configure fonts and controls, manage saves and troubleshoot problems |
| [Keyboard macros](macros.md) | Enter input sequences, use system commands and send game hotkeys |
| [Extensions](extensions.md) | Install packages, choose priorities and review patches |
| [Source debugger](debugger.md) | Set breakpoints, step through code and watch variables |
| [Replay diagnostics](replay.md) | Record a problem, reproduce it and export a diagnostic report |

## Writing games and extensions

- [Runtime compatibility](era-compat.md) describes the active EmuEE profile, supported behavior and known differences.
- [Extension API](extensions.md) covers manifests, overlays, source patches and async tasks.

## Developing Brera

| Guide | What it covers |
|---|---|
| [Development](development.md) | Set up the toolchain, build Brera, run tests and prepare a release |
| [Runtime architecture](runtime.md) | Follow a project from source discovery to VM execution, rendering and persistence |
| [Test guide](../tests/README.md) | Choose suites, run regressions and maintain fixtures |
| [Bundled font](../runtime/fonts/README.md) | Regenerate Brera Era Mono and its width table |
| [Legacy byte lengths](../tools/generate-encoding-tables/README.md) | Regenerate the byte-length table for legacy code pages |

### Compatibility contracts

When behavior changes, update the [compatibility guide](era-compat.md) and keep a focused fixture or runtime test that demonstrates the contract.

| Registry | Defines |
|---|---|
| [compatibility.json](../spec/compatibility.json) | Semantic profiles and required fault behavior |
| [builtins.json](../spec/builtins.json) | Builtin signatures and execution metadata |
| [variables.json](../spec/variables.json) | Builtin variable layouts |
| [syntax.json](../spec/syntax.json) | Directives, attributes, preprocessor controls, macros and operators |
| [project-data.json](../spec/project-data.json) | CSV formats, field mappings and loading order |
| [runtime-config.json](../spec/runtime-config.json) | EmuEE configuration keys, labels, defaults and source domains |
