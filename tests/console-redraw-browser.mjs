import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents: 'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts"; export { createRuntimeHostAdapter } from "./web/runtime/runtime-host-adapter.ts"; export { createMemoryWriteOverlay } from "./web/runtime/project.ts";',
    resolveDir: process.cwd(),
    sourcefile: "console-redraw-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraRedrawTest",
  platform: "browser",
  write: false,
});

const style = await readFile("runtime/style.css", "utf8");
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent(`<!doctype html><style>${style}</style><section class="playfield" style="position:absolute;left:0;top:0;width:200px;height:200px"><canvas id="bg" class="console-background"></canvas><canvas id="back" class="gfx-overlay"></canvas><section id="console" class="console" style="width:200px;height:200px;padding:0;border:0"></section><canvas id="front" class="gfx-overlay gfx-overlay-front"></canvas></section>`);
  await page.addScriptTag({ content: bundle });
  const result = await page.evaluate(async () => {
    const files = new Map();
    const png = new OffscreenCanvas(1, 1);
    const pngContext = png.getContext("2d");
    pngContext.fillStyle = "#0000ff";
    pngContext.fillRect(0, 0, 1, 1);
    files.set("resources/blue.png", new Uint8Array(await (await png.convertToBlob()).arrayBuffer()));
    files.set("resources/sprites.csv", new TextEncoder().encode("BLUE,blue.png\n"));
    const provider = {
      kind: "http", identity: "redraw", writable: false,
      capabilities: { list: true, read: true, write: false, delete: false },
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [...files.keys()].map((name) => ({ path: name, directory: false }));
        return [];
      },
      async readFile(path) { return files.get(path) ?? null; },
    };
    const consoleElement = document.querySelector("#console");
    const model = new BreraRedrawTest.ConsoleModel();
    const renderer = new BreraRedrawTest.ConsoleRenderer(consoleElement);
    const presentationErrors = [];
    let presentationRecoveries = 0;
    const adapter = BreraRedrawTest.createRuntimeHostAdapter({
      provider, memoryOnly: () => true, overlay: BreraRedrawTest.createMemoryWriteOverlay(), consoleElement,
      playfield: document.querySelector(".playfield"), backgroundCanvas: document.querySelector("#bg"),
      clientBackgroundBack: document.querySelector("#back"), clientBackgroundFront: document.querySelector("#front"),
      renderer, islandRenderer: null, inputState: null, model, current: () => true,
      callbacks: { async outputLog() {}, textBox: () => 1, textBoxPosition: () => 1, presentationError: (error) => presentationErrors.push(error.message), presentationRecovered: () => presentationRecoveries++ },
    });
    await adapter.fontsReady;
    const int = (value) => ({ type: "int", value });
    const graphics = (command, ...values) => adapter.capabilities.graphics(command, values.map(int));
    const apply = (ops) => model.apply(ops, () => {
      renderer.render(model.lines);
      adapter.clientBackground.syncDepths();
    }, (enabled, checkpoint) => adapter.setRedraw(enabled, checkpoint));
    const frame = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const pixel = (selector) => {
      const canvas = document.querySelector(selector);
      return [...canvas.getContext("2d").getImageData(50, canvas.height - 50, 1, 1).data];
    };
    await graphics("create", 1, 100, 100);
    await graphics("clear", 1, 0xff0000ff);
    apply([{ op: "redraw", mode: 0 }]);
    await graphics("cbgSetGraphics", 1, 0, 0, -1);
    await adapter.capabilities.setBackgroundImage("BLUE", 0, 255);
    await frame();
    const hidden = { bg: document.querySelector("#bg").getContext("2d").getImageData(0, 0, 1, 1).data[3], front: pixel("#front")[3] };
    let release;
    let started;
    const gate = new Promise((resolve) => { release = resolve; });
    const entered = new Promise((resolve) => { started = resolve; });
    const render = adapter.host.renderClientBackground.bind(adapter.host);
    adapter.host.renderClientBackground = async (...args) => { started(); await gate; return render(...args); };
    apply([{ op: "redraw", mode: 2 }]);
    await entered;
    const backgroundBeforeRelease = document.querySelector("#bg").getContext("2d").getImageData(0, 0, 1, 1).data[3];
    apply([{ op: "redraw", mode: 1 }, { op: "redraw", mode: 0 }]);
    const cancel = new AbortController();
    const cancelled = adapter.capabilities.graphics("clear", [int(1), int(0xffff0000)], cancel.signal)
      .then(() => false, (error) => error.name === "AbortError");
    cancel.abort();
    const aborted = await cancelled;
    let finished = false;
    const mutation = graphics("clear", 1, 0xffff0000).then(() => { finished = true; });
    const readDuring = await graphics("getColor", 1, 0, 0);
    const blocked = !finished;
    release();
    await mutation;
    await frame();
    const checkpoint = { front: pixel("#front"), bg: [...document.querySelector("#bg").getContext("2d").getImageData(0, 0, 1, 1).data] };
    adapter.host.renderClientBackground = render;
    apply([{ op: "redraw", mode: 2 }]);
    await adapter.capabilities.clearBackgroundImage();
    await frame();
    const next = { front: pixel("#front"), bg: [...document.querySelector("#bg").getContext("2d").getImageData(0, 0, 1, 1).data] };
    apply([{ op: "division", x: 0, xPx: true, y: 0, yPx: true, width: 100, widthPx: true, height: 100, heightPx: true, depth: -2, color: null, relative: false, margin: [], marginPx: [], padding: [], paddingPx: [], border: [], borderPx: [], radius: [], radiusPx: [], borderColors: [], head: "<div>", ops: [] }, { op: "newline" }, { op: "redraw", mode: 2 }]);
    await graphics("clear", 1, 0xff0000ff);
    await frame();
    const plane = () => [...consoleElement.querySelector(".gfx-depth-plane").getContext("2d").getImageData(50, 50, 1, 1).data];
    const planeCheckpoint = plane();
    apply([{ op: "redraw", mode: 2 }]);
    await graphics("clear", 1, 0xff00ff00);
    await frame();
    const planeNext = plane();
    let releaseOld;
    let enteredOld;
    const oldGate = new Promise((resolve) => { releaseOld = resolve; });
    const oldEntered = new Promise((resolve) => { enteredOld = resolve; });
    const renderPlanes = adapter.host.renderClientBackgroundPlanes.bind(adapter.host);
    adapter.host.renderClientBackgroundPlanes = async (...args) => { enteredOld(); await oldGate; return renderPlanes(...args); };
    apply([{ op: "redraw", mode: 2 }]);
    await oldEntered;
    adapter.resetRedraw(false);
    await graphics("clear", 1, 0xffff0000);
    releaseOld();
    await frame();
    const afterReset = plane();
    const retained = consoleElement.querySelector(".gfx-depth-plane");
    const offscreenContext = OffscreenCanvas.prototype.getContext;
    let stagingError = "";
    let flatStagingError = "";
    try {
      OffscreenCanvas.prototype.getContext = () => null;
      try { await adapter.clientBackground.present(); } catch (error) { stagingError = error.message; }
      try {
        const front = document.querySelector("#front");
        await adapter.host.renderClientBackground(front.getContext("2d"), front.getContext("2d"), 200, 200, -1);
      } catch (error) { flatStagingError = error.message; }
    } finally { OffscreenCanvas.prototype.getContext = offscreenContext; }
    const canvasContext = HTMLCanvasElement.prototype.getContext;
    let publicationError = "";
    try {
      HTMLCanvasElement.prototype.getContext = function (...args) {
        return this.classList.contains("gfx-depth-plane") ? null : canvasContext.apply(this, args);
      };
      try { await adapter.clientBackground.present(); } catch (error) { publicationError = error.message; }
    } finally { HTMLCanvasElement.prototype.getContext = canvasContext; }
    const retainedAfterFailure = retained.isConnected && plane();
    if (presentationRecoveries) throw new Error("Presentation recovered without a successful frame");
    await adapter.clientBackground.present();
    await adapter.clientBackground.present();
    adapter.dispose();
    return { hidden, backgroundBeforeRelease, blocked, aborted, readDuring, checkpoint, next, planeCheckpoint, planeNext, afterReset, stagingError, flatStagingError, publicationError, retainedAfterFailure, presentationErrors, presentationRecoveries };
  });
  assert.deepEqual(result.hidden, { bg: 0, front: 0 });
  assert.equal(result.backgroundBeforeRelease, 0);
  assert.equal(result.blocked, true);
  assert.equal(result.aborted, true);
  assert.equal(result.readDuring, 0xff0000ff);
  assert.deepEqual(result.checkpoint.front, [0, 0, 255, 255]);
  assert.deepEqual(result.checkpoint.bg, [0, 0, 255, 255]);
  assert.deepEqual(result.next.front, [255, 0, 0, 255]);
  assert.deepEqual(result.next.bg, [0, 0, 255, 255]);
  assert.deepEqual(result.planeCheckpoint, [255, 0, 0, 255]);
  assert.deepEqual(result.planeNext, [0, 0, 255, 255]);
  assert.deepEqual(result.afterReset, [0, 0, 255, 255]);
  assert.match(result.stagingError, /staging context is unavailable/);
  assert.match(result.flatStagingError, /staging context is unavailable/);
  assert.match(result.publicationError, /canvas context is unavailable/);
  assert.deepEqual(result.retainedAfterFailure, [0, 0, 255, 255]);
  assert.deepEqual(result.presentationErrors, [result.stagingError, result.publicationError]);
  assert.equal(result.presentationRecoveries, 1);
} finally {
  await browser.close();
}
console.log("console redraw browser ok");
