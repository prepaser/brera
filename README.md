# Brera

Brera is an erabasic runtime distributed as a single self-contained HTML file. Open a game folder, a [ZIP archive](docs/getting-started.md#zip-games) or an HTTP or WebDAV URL to play.

- [Latest release](https://prepaser.github.io/brera/) — `index.html`
- [Latest build](https://prepaser.github.io/brera/brera.html) — `brera.html`

## Highlights

- `brera.html` embeds the Wasm runtime, JavaScript, CSS and a CJK monospace font.
- A Web Worker parses and runs the game outside the UI thread.
- [Emuera compatibility](docs/era-compat.md) covers ERB, ERH, CSV, Shift_JIS, Emuera saves, erars rsav, graphics, HTML and audio.
- Built-in tools include clickable choices, quick saves, hot reload, [keyboard macros](docs/macros.md), an in-game editor and a REPL.
- [Import and export saves](docs/getting-started.md#import-and-export) from the Save settings, including temporary saves made with Memory-only writes.
- Brera loads [extensions](docs/extensions.md) from the game’s `extensions/` folder and can combine them with external folders, URLs and installed ZIPs.

## Quick Start

1. Open either version in a current Chromium-based browser, or download [`brera.html`](brera.html) and open it locally.
2. Under **Project**, select **Folder** and choose a game folder or a parent folder containing several games.
3. Approve the browser permission request.
4. If Brera finds multiple games, filter the list and select one.
5. Add any external extensions, then select **Start game** in the **Launch** panel.

```text
game/
  GameBase.csv
  emuera.config
  CSV/
  ERB/
  resources/
  sav/
```

For a ZIP game, choose **Project → ZIP → Open ZIP**, select the archive and choose **Start game**. Use **Update** in the ZIP library to keep your saves when replacing the game.

For a remote game, use **Project → URL**, enter the project's root URL and choose **Select**. Then choose **Start game**.

To reuse a project and its extensions, select a combination under **Recent launches**.

See the [user guide](docs/getting-started.md) for permissions, saves, settings and troubleshooting, or browse [all documentation](docs/README.md).

## Browser Support

| Environment | Status | Notes |
|-------------|--------|-------|
| Chromium, Chrome, Edge | Recommended | Local folder read/write support |
| Firefox, Safari | Limited | Local folder selection may be unavailable |
| `file://` | Supported | Local access still requires an explicit folder selection |
| HTTP/WebDAV | Supported | Cross-origin access requires CORS. Remote writes require WebDAV. |

## Repository Layout

```text
cmd/brera-gen/          single-HTML generator
cmd/brera/              desktop app entry point
cmd/brera-player/       game-local player entry point
internal/               shared desktop and launcher code
runtime/                browser runtime and UI assets
web/runtime/            strict TypeScript host, UI, and Worker
crates/                 Rust compiler, VM, codecs, Wasm ABI, and CLI
spec/                   executable registries
docs/                   Brera user, compatibility, and developer documentation
tests/                  unit, integration, and browser regression tests
tools/                  build, registry, and font tools
build/                  binaries, bundles, caches, and build control files
brera.html              latest build
index.html              release copy of brera.html served by GitHub Pages
```

## License

Brera source code is licensed under the GNU Affero General Public License, version 3 only ([AGPL-3.0-only](LICENSE)).

The bundled [Brera Era Mono font](runtime/fonts/README.md) and its width table derive from Noto Sans Mono CJK KR under [SIL OFL 1.1](runtime/fonts/OFL-1.1.txt).

The HTML, App and Player share the [notices for bundled JavaScript and data](runtime/THIRD_PARTY_NOTICES).
