import assert from "node:assert/strict";
import { mkdir, readFile, writeFile } from "node:fs/promises";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = "build/runtime/visual-regression.js";
const baseline = new URL("./visual/console.png", import.meta.url);
const artifact = new URL("../build/visual-console-actual.png", import.meta.url);

await mkdir("build/runtime", { recursive: true });
await mkdir(new URL("./visual/", import.meta.url), { recursive: true });
await build({
  stdin: {
    contents: 'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts"; export { ClientBackgroundRenderer } from "./web/runtime/client-background.ts";',
    resolveDir: process.cwd(),
    sourcefile: "visual-regression-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraVisual",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage({
    viewport: { width: 960, height: 640 },
    deviceScaleFactor: 1,
  });
  const root = new URL("../runtime/", import.meta.url).href;
  const css = await readFile(new URL("../runtime/style.css", import.meta.url), "utf8");
  const font = await readFile(new URL("../runtime/fonts/brera-era-mono.woff2", import.meta.url));
  await page.route("https://visual.test/brera-era-mono.woff2", (route) => route.fulfill({
    contentType: "font/woff2",
    headers: { "access-control-allow-origin": "*" },
    body: font,
  }));
  const fixtureCss = css.replace(/@font-face\s*\{[^}]*\}/u, "");
  await page.setContent(`
    <!doctype html>
    <html lang="en">
      <head><base href="${root}"><style>${fixtureCss}</style><style>
        @font-face {
          font-family: "Brera Era Mono";
          src: url("https://visual.test/brera-era-mono.woff2") format("woff2");
          font-display: block;
        }
        *, *::before, *::after { animation: none !important; transition: none !important; }
      </style></head>
      <body>
        <main class="app running input-waiting" data-state="waiting">
          <section class="toolbar">
            <div><h1>Brera</h1><p>EmuEE visual conformance</p></div>
            <div class="toolbar-actions">
              <button type="button">Auto Choices</button>
              <span class="async-status">Worker ready</span>
            </div>
          </section>
          <section class="playfield">
            <canvas id="client-background-back" class="console-background"></canvas>
            <canvas id="client-background-front" class="console-background"></canvas>
            <section
              id="console"
              class="console emuera-sized emuera-resizable"
              data-console-size="800×540"
              style="--emuera-window-width: 800px; --emuera-font-family: 'Brera Era Mono'"
            ></section>
            <output class="console-size" style="visibility: hidden">800×540 · 100 cols</output>
            <section id="console-island" class="console-island"></section>
          </section>
          <form class="input-line" data-runtime-state="waiting">
            <button type="button" class="input-toggle"><span>Input</span></button>
            <label for="command">Input</label>
            <input id="command" value="Enter a number." disabled>
            <button type="button" disabled>Send</button>
          </form>
        </main>
      </body>
    </html>
  `);
  await page.addScriptTag({ path: bundle });
  assert.equal(
    await page.evaluate(async () => {
      await document.fonts.load('15px "Brera Era Mono"');
      document.body.style.fontFamily = '"Brera Era Mono"';
      return document.fonts.check('15px "Brera Era Mono"');
    }),
    true,
    "bundled ERA font did not load",
  );
  await page.evaluate(() => {
    const host = {
      setClientBackgroundInvalidator() {},
      clientBackgroundTooltip() { return ""; },
      clientBackgroundButtonAt() { return -1; },
      async renderClientBackground() { return null; },
      hasClientBackgroundBehind() { return false; },
      hasClientBackground() { return false; },
    };
    globalThis.visualBackgroundRenderer = new BreraVisual.ClientBackgroundRenderer(
      document.querySelector("#client-background-back"),
      document.querySelector("#client-background-front"),
      document.querySelector("#console"),
      host,
    );
    const model = new BreraVisual.ConsoleModel();
    model.setColumns(80);
    model.apply([
      ...Array.from({ length: 7 }, () => ({ op: "newline" })),
      { op: "rule", pattern: "-" },
      { op: "alignment", value: "CENTER" },
      { op: "style", bits: 1 },
      { op: "text", text: "Brera · EmuEE Runtime" },
      { op: "newline" },
      { op: "style", bits: 0 },
      { op: "color", rgb: 0x7dff9f },
      { op: "text", text: "Console + 漢字 fixture" },
      { op: "color", rgb: null },
      { op: "newline" },
      { op: "alignment", value: "LEFT" },
      { op: "rule", pattern: "=" },
      {
        op: "text",
        text: "ＡＢ ▅▅▅▅▅▅▅▅  2000/2000    ＣＤ ▅▅▅▅▅▅▅▅  1200/1200",
      },
      { op: "newline" },
      { op: "color", rgb: 0xff71ce },
      { op: "text", text: "[ＡＢ][ＣＤＥＦＧ]" },
      { op: "color", rgb: null },
      { op: "text", text: "  Unicode cells: 한글 日本語 ∴" },
      { op: "newline" },
      { op: "rule", pattern: "-" },
      {
        op: "button",
        label: "[9] stale choice",
        value: { type: "int", value: 9 },
      },
      { op: "newline" },
      {
        op: "htmlIsland",
        ops: [
          { op: "color", rgb: 0x6fcf72 },
          { op: "text", text: "漢漢漢漢漢漢漢漢     漢字漢字     漢漢漢漢漢漢" },
          { op: "newline" },
          { op: "color", rgb: 0x56cfe1 },
          { op: "text", text: "～～～  11   ┌───┐   21   ～～～" },
          { op: "newline" },
          { op: "color", rgb: 0xf2e9e4 },
          { op: "text", text: "   □□□  │ ＡＢ │  □□□      [☆]" },
          { op: "newline" },
          { op: "color", rgb: 0xffd166 },
          { op: "text", text: "      ∴ ＣＤ ∴     *ＥＦＧ" },
          { op: "newline" },
        ],
      },
    ]);
    model.activateChoices(6, true);
    model.apply([
      { op: "text", text: "[0] START    [1] DATA LOAD" },
      { op: "newline" },
    ]);
    model.activateChoices(7, true);
    const consoleElement = document.querySelector("#console");
    const islandElement = document.querySelector("#console-island");
    new BreraVisual.ConsoleRenderer(consoleElement).render(
      model.lines,
      model.activeChoiceGeneration,
      model.choicesClickable,
    );
    new BreraVisual.ConsoleRenderer(islandElement).render(
      model.islandLines,
      model.activeChoiceGeneration,
      model.choicesClickable,
    );
  });
  await page.evaluate(() => document.fonts.ready);
  const layout = await page.evaluate(() => {
    const consoleElement = document.querySelector("#console");
    const island = document.querySelector("#console-island");
    const glyph = island?.querySelector(".console-line span");
    const consoleRect = consoleElement?.getBoundingClientRect();
    const islandRect = island?.getBoundingClientRect();
    const glyphRect = glyph?.getBoundingClientRect();
    return {
      console: consoleRect && [consoleRect.left, consoleRect.top, consoleRect.width, consoleRect.height],
      consoleClient: consoleElement && [consoleElement.clientWidth, consoleElement.clientHeight],
      island: islandRect && [islandRect.left, islandRect.top, islandRect.width, islandRect.height],
      glyph: glyphRect && [glyphRect.width, glyphRect.height],
    };
  });
  assert.ok(layout.console && layout.island && layout.glyph);
  assert.deepEqual(
    layout.island,
    [layout.console[0], layout.console[1], ...layout.consoleClient],
    "HTML island did not follow console layout",
  );
  assert.ok(layout.glyph[0] > 0 && layout.glyph[1] > 0, "HTML island glyph did not render");
  const image = await page.screenshot();
  if (process.env.BRERA_UPDATE_VISUAL === "1") {
    await writeFile(baseline, image);
    console.log(`updated ${baseline.pathname}`);
  } else {
    const expected = await readFile(baseline);
    const difference = await page.evaluate(async ([actual, expected]) => {
      const decode = async (encoded) => {
        const bytes = Uint8Array.from(atob(encoded), (char) => char.charCodeAt(0));
        const bitmap = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
        try {
          const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
          const context = canvas.getContext("2d");
          context.drawImage(bitmap, 0, 0);
          const data = context.getImageData(0, 0, bitmap.width, bitmap.height).data;
          return { width: bitmap.width, height: bitmap.height, pixels: new Uint32Array(data.buffer) };
        } finally {
          bitmap.close();
        }
      };
      const left = await decode(actual);
      const right = await decode(expected);
      if (left.width !== right.width || left.height !== right.height) return { dimensions: true };
      let pixels = 0;
      for (let index = 0; index < left.pixels.length; index += 1) {
        if (left.pixels[index] !== right.pixels[index]) pixels += 1;
      }
      return { pixels };
    }, [image.toString("base64"), expected.toString("base64")]);
    if (difference.dimensions || difference.pixels !== 0) await writeFile(artifact, image);
    assert.deepEqual(difference, { pixels: 0 }, `visual mismatch; inspect ${artifact.pathname}`);
    console.log("visual regression ok");
  }
} finally {
  await browser.close();
}
