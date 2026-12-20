# Brera Era Mono

Brera Era Mono is the CJK monospace font embedded in the generated HTML runtime. It is derived from OFL-licensed source fonts and normalized for ERA console layout.

The font build adjusts glyph advances used by mixed Korean, Japanese, Latin, box-drawing, and block-element text. Block-element outlines are also scaled horizontally to fit their half-width cells. This keeps maps, status bars, and fixed-width `PRINTC` layouts aligned in a browser.

## Build

Font generation requires FontTools with WOFF2 support. Normal builds use the checked-in artifacts.

```sh
python tools/build-brera-font.py /path/to/NotoSansCJK-Regular.ttc runtime/fonts/brera-era-mono.woff2
python tools/split-brera-font.py
npm run build:min
```

The script writes `runtime/fonts/brera-era-mono.woff2` and the generated Rust glyph-width table. Use `--metrics-only runtime/fonts/brera-era-mono.woff2` to refresh the table without rewriting the font, or add `--check` to verify it. The split script requires the `woff2_decompress` and `woff2_compress` commands. The Go generator embeds the subsets into `brera.html`.

Do not hand-edit the WOFF2 artifact. Modify the build script or its source font inputs and rebuild.

## License

The font is distributed under the SIL Open Font License 1.1. See [`OFL-1.1.txt`](OFL-1.1.txt).
