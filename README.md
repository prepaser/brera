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
| Chromium, Chrome, Edge | Recommended | Folder access requires a browser folder picker and read/write permission. |
| Firefox, Safari | Limited | If the folder picker is unavailable, use **ZIP** or **URL**. |
| `file://` | Supported | Opening the HTML file grants no automatic access to nearby game files. |
| Hosted Brera | Supported | Serve Brera over HTTPS or loopback HTTP. Cross-origin game URLs require CORS. |

### Game sources and saves

| Project choice | Folder picker required? | Where game saves, imports and source edits go |
|---|---|---|
| **Folder** | Yes | Directly into the selected game folder. |
| [**ZIP**](docs/getting-started.md#zip-games) | No | Browser storage. Brera keeps the original ZIP unchanged. |
| **ZIP → Choose save folder** | Yes | A separate folder on disk. Choose it before adding the game. |
| [**URL**](docs/getting-started.md#3-open-a-remote-project) · Static HTTP(S) | No | Read-only. Enable **Memory-only writes** for temporary game saves and imports. |
| **URL** · [WebDAV](#webdav) | No | In the remote game folder. A server can allow play but block saves or edits. |

Both ZIP options store the game archive in the browser. Use **Update** to replace it while keeping saves and edits.

### WebDAV

Under **Project → URL**, enter the game folder URL, such as `https://example.org/games/title/`. Brera detects WebDAV automatically. If the server answers the initial `PROPFIND` with `405` or `501`, Brera tries read-only HTTP instead.

| Action | What the server must support |
|---|---|
| Open a game and load existing saves | `PROPFIND` with `Depth: 0` for detection and `Depth: 1` for directory listings, plus `GET` for files. |
| Save in the game | Brera uploads a temporary file with `PUT` and moves it into place with `MOVE`. It uses `ETag` values to check file versions, `MKCOL` for parent folders and `DELETE` for cleanup. |
| Import a save or use **Quick Save** in the project folder | Conditional `PUT` with `If-None-Match: *` for a new file or `If-Match` with a strong `ETag` to replace one. |
| Use **Save to source** in the editor | `GET` must return a strong `ETag`. Brera uses it with `If-Match` to avoid overwriting newer edits. |
| Delete a game file | Brera checks the file version with `HEAD`, falling back to `GET` or `PROPFIND`, then sends `DELETE` with `If-Match`. |

For cross-origin access, allow the Brera page's origin, `OPTIONS` preflight requests and the methods above. Allow the request headers `Depth`, `Destination`, `Overwrite`, `If-Match`, `If-None-Match` and `Content-Type`. Expose `ETag` to the browser.

If the game opens but saving fails, enable **Memory-only writes** and [export your saves](docs/getting-started.md#import-and-export) before restarting. Choose **Browser storage** for quick saves that survive a page reload.

### Memory-only writes

Under **Settings → Save**, [Memory-only writes](docs/getting-started.md#memory-only-writes) works with every game source. Restarting the game or reloading the page clears temporary game files.

| Action | Off | On |
|---|---|---|
| In-game save, delete or [import file / ZIP](docs/getting-started.md#import-and-export) | Uses the destination above. Unavailable on read-only sources. | Changes stay in memory. |
| Export game saves | Downloads existing saves. | Includes temporary changes. |
| [Quick Save](docs/getting-started.md#quick-saves) · **Auto** | Project storage when writable, otherwise browser storage. | Current tab only. |
| Quick Save · **Project folder** | Project storage. Requires write access. | Current tab only. |
| Quick Save · **Session memory** | Current tab only. | Current tab only. |
| Quick Save · **Browser storage** | Persists in the browser. | Persists in the browser. |
| Editor · **Save to source** | Writes to the source if writable. | Still writes to the source if writable. |

Use **Import / Export** in either mode to download a quick save as a `.brq` file or load a compatible one without replacing the stored slot.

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
