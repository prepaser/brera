import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/console-display-line-browser.js";
await build({
  stdin: {
    contents: [
      'export { createRuntimeHostAdapter } from "./web/runtime/runtime-host-adapter.ts";',
      'export { ConsoleModel } from "./web/runtime/console-model-core.ts";',
      'export { createConsoleLayoutMeasure } from "./web/runtime/console-layout.ts";',
      'export { createMemoryWriteOverlay } from "./web/runtime/project-file.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
    sourcefile: "console-display-line-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraDisplayLineTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html><div id='console' style='font:16px monospace;width:40px'></div>");
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(async () => {
    let isCurrent = true;
    let readSignal;
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: true, delete: true },
      identity: "console-display-line-test",
      writable: true,
      async list(path) {
        return path === "" ? [{ path: "slow", directory: false }] : [];
      },
      async readFile(path, signal) {
        if (path !== "slow") return null;
        readSignal = signal;
        return new Promise((_resolve, reject) => {
          signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
        });
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const element = document.querySelector("#console");
    const measure = BreraDisplayLineTest.createConsoleLayoutMeasure(element);
    const model = new BreraDisplayLineTest.ConsoleModel();
    model.setColumns(2);
    model.setWrapOptions(false, false, 500);
    model.setLayoutMeasure(measure);
    model.apply([
      { op: "plainText", text: "OLDER" },
      { op: "newline" },
      { op: "plainText", text: "A" },
      {
        op: "image",
        source: "pixel",
        buttonSource: null,
        mappingSource: null,
        height: 8,
        heightPx: true,
        width: 0,
        widthPx: false,
        y: 0,
        yPx: false,
        alt: "",
        value: null,
      },
      { op: "plainText", text: "Z" },
      { op: "newline" },
      { op: "plainText", text: "PENDING" },
    ]);
    const adapter = BreraDisplayLineTest.createRuntimeHostAdapter({
      provider,
      memoryOnly: () => false,
      overlay: BreraDisplayLineTest.createMemoryWriteOverlay(),
      consoleElement: element,
      playfield: null,
      backgroundCanvas: null,
      clientBackgroundBack: null,
      clientBackgroundFront: null,
      renderer: null,
      islandRenderer: null,
      inputState: null,
      model,
      current: () => isCurrent,
      callbacks: {
        outputLog: async () => {},
        textBox: () => 1,
        textBoxPosition: () => 1,
      },
    });
    let focused = false;
    Object.defineProperty(document, "hasFocus", {
      configurable: true,
      value: () => focused,
    });
    const activeWithoutFocus = adapter.capabilities.activeState();
    focused = true;
    const activeWithFocus = adapter.capabilities.activeState();
    const readCancellation = new AbortController();
    const pendingRead = adapter.capabilities.readFile("slow", readCancellation.signal);
    while (!readSignal) await new Promise(resolve => setTimeout(resolve, 0));
    readCancellation.abort(new Error("read cancelled"));
    let readCancelled = false;
    try { await pendingRead; } catch { readCancelled = true; }
    await new Promise(resolve => setTimeout(resolve, 0));
    const providerReadCancelled = readSignal.aborted;
    let sprite = { width: 40, height: 20, x: 0, y: 0 };
    adapter.host.spriteLayoutDimensions = async () => ({ ...sprite });
    const initial = [0, 1, 2, 3, 4, 5, 6].map(index => adapter.capabilities.displayLine(index));
    const initialLines = await Promise.all(initial);
    const measuredInitially = measure.hasImageSize("pixel");
    sprite = { width: 5, height: 20, x: 0, y: 0 };
    await adapter.host.graphics("spriteDisposeAll", [{ type: "int", value: 0n }]);
    const invalidated = !measure.hasImageSize("pixel");
    const updated = await adapter.capabilities.displayLine(3);
    const updatedTail = await adapter.capabilities.displayLine(4);
    const measuredAfterChange = measure.hasImageSize("pixel");
    const measuredSizes = [];
    const setImageSize = measure.setImageSize;
    measure.setImageSize = (name, width, height) => {
      measuredSizes.push([name, width, height]);
      return setImageSize(name, width, height);
    };
    await adapter.host.graphics("spriteDisposeAll", [{ type: "int", value: 0n }]);
    let resolveOldImage;
    let imageLoads = 0;
    adapter.host.spriteLayoutDimensions = async () => {
      imageLoads += 1;
      if (imageLoads === 1) {
        return await new Promise(resolve => { resolveOldImage = resolve; });
      }
      return { width: 5, height: 20, x: 0, y: 0 };
    };
    const refreshed = adapter.capabilities.displayLine(3);
    await new Promise(resolve => setTimeout(resolve, 0));
    await adapter.host.graphics("spriteDisposeAll", [{ type: "int", value: 0n }]);
    resolveOldImage({ width: 40, height: 20, x: 0, y: 0 });
    await refreshed;
    const staleSizeIgnored = imageLoads === 2 &&
      JSON.stringify(measuredSizes) === JSON.stringify([["pixel", 5, 20]]);
    await adapter.host.graphics("spriteDisposeAll", [{ type: "int", value: 0n }]);
    let resolveDisposedImage;
    adapter.host.spriteLayoutDimensions = () => new Promise(resolve => { resolveDisposedImage = resolve; });
    const staleProject = adapter.capabilities.displayLine(3);
    await new Promise(resolve => setTimeout(resolve, 0));
    isCurrent = false;
    adapter.dispose();
    resolveDisposedImage({ width: 30, height: 20, x: 0, y: 0 });
    const staleProjectResult = await staleProject;
    adapter.dispose();
    measure.dispose();
    return {
      initialLines,
      measuredInitially,
      invalidated,
      updated,
      updatedTail,
      measuredAfterChange,
      staleSizeIgnored,
      staleProjectResult,
      disposedSizeIgnored: !measure.hasImageSize("pixel"),
      readCancelled,
      providerReadCancelled,
      activeWithoutFocus,
      activeWithFocus,
    };
  });
  assert.deepEqual(result.initialLines, ["OL", "DE", "R", "A", "Z", "", ""]);
  assert.equal(result.initialLines[5], "", "unfinished printing is not a display line");
  assert.equal(result.measuredInitially, true, "GETDISPLAYLINE warms images not mounted in the renderer");
  assert.equal(result.invalidated, true, "sprite changes invalidate intrinsic image measurements");
  assert.equal(result.updated, "AZ", "updated image dimensions change the cached physical projection");
  assert.equal(result.updatedTail, "");
  assert.equal(result.measuredAfterChange, true);
  assert.equal(result.staleSizeIgnored, true, "late image results from an invalidated sprite generation are ignored");
  assert.equal(result.staleProjectResult, "", "disposed project display requests return no stale output");
  assert.equal(result.disposedSizeIgnored, true, "late image results cannot contaminate a disposed project layout");
  assert.equal(result.readCancelled, true, "aborted file capabilities reject promptly");
  assert.equal(result.providerReadCancelled, true, "file capability cancellation reaches the provider");
  assert.equal(result.activeWithoutFocus, false, "ISACTIVE must reject a visible but unfocused window");
  assert.equal(result.activeWithFocus, true, "ISACTIVE must accept a focused visible window");
  for (const warm of [false, true]) {
    const runtimePage = await browser.newPage({ viewport: { width: 1200, height: 900 } });
    try {
      await runtimePage.goto(new URL("../brera.html", import.meta.url).href);
      await runtimePage.evaluate(warm => {
        const canvas = new OffscreenCanvas(2, 2);
        canvas.getContext("2d");
        const png = canvas.convertToBlob({ type: "image/png" });
        const names = Array.from({ length: 129 }, (_, index) => `p${index}`);
        const history = names.slice(0, 128).map(name => `HTML_PRINT "<img src='${name}'>"\nPRINTL\n`).join("");
        const source = `@SYSTEM_TITLE\nREDRAW 0\n${history}${warm ? 'LOCAL:1 = STRLENS(GETDISPLAYLINE(0))\n' : ''}CLEARLINE 1000\nHTML_PRINT "<img src='p128' height='20px' width='20px'>"\nPRINTL ready\nREDRAW 1\nINPUT\nRETURN\n`;
        const file = (name, data) => ({ kind: "file", name, async getFile() { return new File([await data], name, { lastModified: 1 }); } });
        const directory = (name, entries) => ({
          kind: "directory", name,
          async getFileHandle(name) {
            const entry = entries.get(name);
            if (entry?.kind === "file") return entry;
            throw new DOMException("missing", "NotFoundError");
          },
          async getDirectoryHandle(name) {
            const entry = entries.get(name);
            if (entry?.kind === "directory") return entry;
            throw new DOMException("missing", "NotFoundError");
          },
          async *entries() { yield* entries; },
        });
        const resources = directory("resources", new Map([
          ["a.png", file("a.png", png)],
          ["sprites.csv", file("sprites.csv", names.map(name => `${name},a.png`).join("\n"))],
        ]));
        window.showDirectoryPicker = async () => directory("display-line-budget", new Map([
          ["MAIN.ERB", file("MAIN.ERB", source)], ["resources", resources],
        ]));
      }, warm);
      await runtimePage.locator("#select-folder").click();
      await runtimePage.locator("#start-project").click();
      await runtimePage.waitForFunction(() => document.querySelector("#console")?.textContent.includes("ready"));
      await runtimePage.waitForFunction(() => {
        const image = document.querySelector(".console-image");
        return image?.classList.contains("console-image-fallback") || image?.querySelector("img")?.naturalWidth > 0;
      });
      const image = await runtimePage.locator(".console-image img").count();
      assert.equal(image, 1, `hidden history must not consume image admission (measurement=${warm})`);
    } finally { await runtimePage.close(); }
  }
  console.log("console display line browser ok");
} finally {
  await browser.close();
}
