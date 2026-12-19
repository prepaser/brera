import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents:
      'export { ProjectHost, createMemoryWriteOverlay, replaceMemoryWriteOverlay } from "./web/runtime/project.ts"; export { ClientBackgroundRenderer } from "./web/runtime/client-background.ts"; export { ConsoleRenderer } from "./web/runtime/console-model.ts"; export { transformedRegion, transformedDestination } from "./web/runtime/project-graphics.ts";',
    resolveDir: process.cwd(),
    sourcefile: "project-host-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraProjectTest",
  platform: "browser",
  write: false,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html><title>graphics test</title>");
  await page.addScriptTag({ content: bundle });
  const fontAvailability = await page.evaluate(async () => {
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "fonts", writable: false, async list() { return []; }, async readFile() { return null; } };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const missing = "FontThatCannotExist_97C13A56";
    const result = [document.fonts.check(`16px "${missing}"`), host.fontAvailable(missing), host.fontAvailable("serif")];
    const int = (value) => ({ type: "int", value });
    const str = (value) => ({ type: "string", value });
    await host.graphics("create", [int(1), int(16), int(16)]);
    result.push(await host.graphics("setFont", [int(1), str("serif"), int(16), int(0)]));
    result.push(await host.graphics("setFont", [int(1), str(missing), int(16), int(0)]));
    result.push(await host.graphics("getFont", [int(1)]));
    result.push(await host.graphics("getTextSize", [str("abc"), str(missing), int(16), int(0)]));
    result.push((await host.graphics("getTextSize", [str("abc"), str("serif"), int(16), int(0)]))[0] > 0);
    host.dispose();
    return result;
  });
  assert.deepEqual(fontAvailability, [true, false, true, 1, 0, "serif", [0, 0], true]);
  const result = await page.evaluate(async () => {
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "graphics-test",
      writable: false,
      async list() {
        return [];
      },
      async readFile() {
        return null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    await host.graphics("create", [int(1), int(2), int(2)]);
    await host.graphics("create", [int(2), int(2), int(2)]);
    await host.graphics("setColor", [int(2), int(0xffff0000), int(0), int(0)]);
    await host.graphics("setColor", [int(2), int(0xff00ff00), int(1), int(0)]);
    await host.graphics("setColor", [int(2), int(0xff0000ff), int(0), int(1)]);
    await host.graphics("setColor", [int(2), int(0xffffffff), int(1), int(1)]);
    const drawn = await host.graphics("drawGraphicsRotated", [int(1), int(2), int(90)]);
    const pixels = [];
    for (let y = 0; y < 2; y += 1) {
      for (let x = 0; x < 2; x += 1) {
        pixels.push(await host.graphics("getColor", [int(1), int(x), int(y)]));
      }
    }
    await host.graphics("setColor", [int(2), int(0x800000ff), int(0), int(0)]);
    const exactSetColor = await host.graphics("getColor", [int(2), int(0), int(0)]);
    await host.graphics("create", [int(3), int(2), int(2)]);
    await host.graphics("setColor", [int(3), int(0xffff0000), int(0), int(0)]);
    await host.graphics("setColor", [int(3), int(0xff00ff00), int(1), int(0)]);
    await host.graphics("setColor", [int(3), int(0xff0000ff), int(0), int(1)]);
    await host.graphics("setColor", [int(3), int(0xffffffff), int(1), int(1)]);
    const selfDrawn = await host.graphics("drawGraphicsRotated", [int(3), int(3), int(90)]);
    const selfPixels = [];
    for (let y = 0; y < 2; y += 1) {
      for (let x = 0; x < 2; x += 1) {
        selfPixels.push(await host.graphics("getColor", [int(3), int(x), int(y)]));
      }
    }
    await host.graphics("create", [int(4), int(3), int(3)]);
    await host.graphics("create", [int(5), int(1), int(1)]);
    await host.graphics("setColor", [int(5), int(0xffff0000), int(0), int(0)]);
    await host.graphics("drawGraphicsRotated", [int(4), int(5), int(90), int(1), int(1)]);
    await host.graphics("clear", [int(4), int(0)]);
    await host.graphics("drawGraphics", [
      int(4), int(5), int(1), int(0), int(1), int(1), int(0), int(0), int(1), int(1),
    ]);
    const transformedDraw = [
      await host.graphics("getColor", [int(4), int(1), int(1)]),
      await host.graphics("getColor", [int(4), int(1), int(0)]),
    ];
    await host.graphics("setColor", [int(4), int(0xff00ff00), int(1), int(0)]);
    const directPixelWrite = await host.graphics("getColor", [int(4), int(1), int(0)]);
    await host.graphics("drawGraphics", [
      int(4), int(5), int(1), int(0), int(1), int(1), int(0), int(0), int(1), int(1),
    ]);
    const transformedAfterPixelWrite = await host.graphics("getColor", [int(4), int(1), int(1)]);
    await host.graphics("clear", [int(4), int(0xff00ff00)]);
    await host.graphics("drawGraphics", [
      int(4), int(5), int(1), int(0), int(1), int(1), int(0), int(0), int(1), int(1),
    ]);
    const transformedAfterClear = [
      await host.graphics("getColor", [int(4), int(1), int(1)]),
      await host.graphics("getColor", [int(4), int(1), int(0)]),
    ];
    await host.graphics("clear", [int(1), int(0xff00ff00)]);
    const clearedAfterRotation = [];
    for (let y = 0; y < 2; y += 1) {
      for (let x = 0; x < 2; x += 1) {
        clearedAfterRotation.push(
          await host.graphics("getColor", [int(1), int(x), int(y)]),
        );
      }
    }
    return { drawn, pixels, exactSetColor, selfDrawn, selfPixels, transformedDraw, directPixelWrite, transformedAfterPixelWrite, transformedAfterClear, clearedAfterRotation };
  });
  assert.equal(result.drawn, 1);
  assert.deepEqual(result.pixels, [0xff0000ff, 0xffff0000, 0xffffffff, 0xff00ff00]);
  assert.equal(result.exactSetColor, 0x800000ff);
  assert.equal(result.selfDrawn, 1);
  assert.deepEqual(result.selfPixels, [0xff0000ff, 0xffff0000, 0xffffffff, 0xff00ff00]);
  assert.deepEqual(result.transformedDraw, [0xffff0000, 0]);
  assert.equal(result.directPixelWrite, 0xff00ff00);
  assert.equal(result.transformedAfterPixelWrite, 0xffff0000);
  assert.deepEqual(result.transformedAfterClear, [0xffff0000, 0xff00ff00]);
  assert.deepEqual(result.clearedAfterRotation, Array(4).fill(0xff00ff00));
  const triangleCaps = await page.evaluate(async () => {
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "triangle-cap-test",
      writable: false,
      async list() { return []; },
      async readFile() { return null; },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    await host.graphics("create", [int(1), int(56), int(17)]);
    await host.graphics("setPen", [int(1), int(0xffabcdef), int(6)]);
    await host.graphics("setDashStyle", [int(1), int(1), int(3)]);
    await host.graphics("drawLine", [int(1), int(4), int(8), int(52), int(8), int(0)]);
    const pixels = await Promise.all([
      host.graphics("getColor", [int(1), int(2), int(8)]),
      host.graphics("getColor", [int(1), int(23), int(8)]),
      host.graphics("getColor", [int(1), int(47), int(8)]),
    ]);
    host.dispose();
    return pixels;
  });
  assert.ok(triangleCaps.every((color) => color === 0xffabcdef));
  const spriteSemantics = await page.evaluate(async () => {
    const pixels = new OffscreenCanvas(4, 1);
    const pixelContext = pixels.getContext("2d");
    for (const [x, color] of [[0, "#ff0000"], [1, "#00ff00"], [2, "#0000ff"], [3, "#ffffff"]]) {
      pixelContext.fillStyle = color;
      pixelContext.fillRect(x, 0, 1, 1);
    }
    const bytes = new Uint8Array(await (await pixels.convertToBlob()).arrayBuffer());
    const csv = new TextEncoder().encode([
      "Resize,pixels.png,1,0,2,1,0,0,100,4,2",
      "Anime,ANIME,2,1",
      "Anime,pixels.png,1,0,3,1,-1,0,100",
    ].join("\n"));
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "sprite-semantics-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [
          { path: "resources/sprites.csv", directory: false },
          { path: "resources/pixels.png", directory: false },
        ];
        return [];
      },
      async readFile(path) {
        if (path === "resources/sprites.csv") return csv;
        if (path === "resources/pixels.png") return bytes;
        return null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    await host.graphics("create", [int(1), int(4), int(2)]);
    await host.graphics("drawSprite", [int(1), string("Resize")]);
    const createBitmap = globalThis.createImageBitmap;
    let repeatedDecodes = 0;
    globalThis.createImageBitmap = (...args) => { repeatedDecodes++; return createBitmap(...args); };
    try {
      await host.graphics("drawSprite", [int(1), string("Resize")]);
      await host.graphics("drawSprite", [int(1), string("Resize")]);
    } finally {
      globalThis.createImageBitmap = createBitmap;
    }
    const resized = await Promise.all([1, 2].map((x) => host.graphics("getColor", [int(1), int(x), int(0)])));
    const resizedEdge = await host.graphics("getColor", [int(1), int(3), int(1)]);
    const back = new OffscreenCanvas(4, 2).getContext("2d");
    const front = new OffscreenCanvas(4, 2).getContext("2d");
    await host.graphics("cbgSetSprite", [string("Resize"), int(0), int(0), int(1)]);
    await host.renderClientBackground(back, front, 4, 2, -1);
    const cachedResized = [1, 2].map((x) => Array.from(back.getImageData(x, 0, 1, 1).data));
    const cachedResizedEdge = back.getImageData(3, 1, 1, 1).data[3];
    await host.graphics("create", [int(2), int(2), int(1)]);
    await host.graphics("drawSprite", [int(2), string("Anime")]);
    const clipped = await host.graphics("getColor", [int(2), int(0), int(0)]);
    await host.graphics("create", [int(3), int(4), int(1)]);
    for (const [x, color] of [[0, 0xffff0000], [1, 0xff00ff00], [2, 0xff0000ff], [3, 0xffffffff]]) {
      await host.graphics("setColor", [int(3), int(color), int(x), int(0)]);
    }
    await host.graphics("spriteAnimeCreate", [string("RuntimeAnime"), int(2), int(1)]);
    await host.graphics("spriteAnimeAddFrame", [
      string("RuntimeAnime"), int(3), int(1), int(0), int(3), int(1), int(-1), int(0), int(100),
    ]);
    await host.graphics("create", [int(4), int(2), int(1)]);
    await host.graphics("drawSprite", [int(4), string("RuntimeAnime")]);
    const runtimeClipped = await host.graphics("getColor", [int(4), int(0), int(0)]);
    host.dispose();
    return { resized, resizedEdge, cachedResized, cachedResizedEdge, clipped, runtimeClipped, repeatedDecodes };
  });
  assert.equal(spriteSemantics.repeatedDecodes, 0);
  assert.notEqual(spriteSemantics.resizedEdge, 0, JSON.stringify(spriteSemantics));
  assert.ok(spriteSemantics.cachedResizedEdge > 0, JSON.stringify(spriteSemantics));
  const directResized = spriteSemantics.resized.map((color) => [
    (color >>> 16) & 255, (color >>> 8) & 255, color & 255, color >>> 24,
  ]);
  for (const [left, right] of [directResized, spriteSemantics.cachedResized]) {
    assert.equal(left[0], 0, JSON.stringify(spriteSemantics));
    assert.equal(right[0], 0, JSON.stringify(spriteSemantics));
    assert.equal(left[3], 255, JSON.stringify(spriteSemantics));
    assert.equal(right[3], 255, JSON.stringify(spriteSemantics));
    assert.ok(left[1] > left[2], JSON.stringify(spriteSemantics));
    assert.ok(right[2] > right[1], JSON.stringify(spriteSemantics));
    assert.ok(left[1] >= 128 && right[2] >= 128, JSON.stringify(spriteSemantics));
  }
  assert.equal(spriteSemantics.clipped, 0xff00ff00);
  assert.equal(spriteSemantics.runtimeClipped, 0xff00ff00);
  const geometry = await page.evaluate(() => {
    const Native = OffscreenCanvas;
    const calls = [];
    let failContext = false;
    globalThis.OffscreenCanvas = class {
      constructor(width, height) {
        calls.push([width, height]);
        this.width = width;
        this.height = height;
      }
      getContext() {
        if (failContext) return null;
        return {
          drawImage() {},
          getImageData(_x, _y, width, height) {
            return { data: new Uint8ClampedArray(width * height * 4) };
          },
          putImageData() {},
        };
      }
    };
    const source = { width: 4, height: 3 };
    const matrix = Array(25).fill(0);
    for (const index of [0, 6, 12, 18, 24]) matrix[index] = 256;
    const huge = BreraProjectTest.transformedRegion(
      source,
      0,
      0,
      2147483647,
      2147483647,
      matrix,
    );
    const region = BreraProjectTest.transformedRegion(source, -2, -1, 6, 5, matrix);
    const mapped = region
      ? BreraProjectTest.transformedDestination(region, 10, 20, 60, 30)
      : null;
    const mappedReverse = region
      ? BreraProjectTest.transformedDestination(region, 10, 20, -60, -30)
      : null;
    const noOverlap = BreraProjectTest.transformedRegion(source, 10, 10, 1, 1, matrix);
    failContext = true;
    const allocationFailure = BreraProjectTest.transformedRegion(source, 0, 0, 1, 1, matrix);
    globalThis.OffscreenCanvas = Native;
    return { calls, huge: huge && { width: huge.width, height: huge.height }, region: region && { width: region.width, height: region.height }, mapped, mappedReverse, noOverlap, allocationFailure };
  });
  assert.deepEqual(geometry.calls, [[4, 3], [4, 3], [1, 1]]);
  assert.deepEqual(geometry.huge, { width: 4, height: 3 });
  assert.deepEqual(geometry.region, { width: 4, height: 3 });
  assert.deepEqual(geometry.mapped, [30, 26, 40, 18]);
  assert.deepEqual(geometry.mappedReverse, [-30, -4, 40, 18]);
  assert.deepEqual(geometry.noOverlap, { kind: "empty" });
  assert.equal(geometry.allocationFailure, null);
  const negativeMatrixPixels = await page.evaluate(async () => {
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "negative-matrix-test",
      writable: false,
      async list() { return []; },
      async readFile() { return null; },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const matrix = Array(25).fill(0);
    for (const index of [0, 6, 12, 18, 24]) matrix[index] = 256;
    await host.graphics("create", [int(1), int(4), int(1)]);
    for (const [x, color] of [[0, 0xffff0000], [1, 0xff00ff00], [2, 0xff0000ff], [3, 0xffffffff]]) {
      await host.graphics("setColor", [int(1), int(color), int(x), int(0)]);
    }
    await host.graphics("create", [int(2), int(8), int(1)]);
    await host.graphics("create", [int(3), int(8), int(1)]);
    const args = [int(4), int(1), int(4), int(0), int(-3), int(1), int(-1), int(0), int(3), int(1)];
    await host.graphics("drawGraphics", [int(2), ...args.slice(1)]);
    await host.graphics("drawGraphics", [int(3), ...args.slice(1), ...matrix.map(int)]);
    const pixels = async (id) => {
      const values = [];
      for (let x = 0; x < 8; x += 1) values.push(await host.graphics("getColor", [int(id), int(x), int(0)]));
      return values;
    };
    const result = { ordinary: await pixels(2), matrix: await pixels(3) };
    host.dispose();
    return result;
  });
  assert.deepEqual(negativeMatrixPixels.matrix, negativeMatrixPixels.ordinary);
  const fileCache = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    const context = source.getContext("2d");
    context.fillStyle = "#123456";
    context.fillRect(0, 0, 1, 1);
    const bytes = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    let reads = 0;
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "graphics-file-cache-test",
      writable: false,
      async list(path) {
        return path ? [] : [{ path: "image.png", directory: false }];
      },
      async readFile() {
        reads += 1;
        return bytes;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const first = await host.graphics("createFromFile", [
      int(10),
      string("image.png"),
      int(1),
    ]);
    const second = await host.graphics("createFromFile", [
      int(11),
      string("image.png"),
      int(1),
    ]);
    await host.writeFile("image.png", bytes);
    const colors = [
      await host.graphics("getColor", [int(10), int(0), int(0)]),
      await host.graphics("getColor", [int(11), int(0), int(0)]),
    ];
    host.dispose();
    return { first, second, reads, colors };
  });
  assert.deepEqual(fileCache, {
    first: 1,
    second: 1,
    reads: 1,
    colors: [0xff123456, 0xff123456],
  });
  const lazySetColor = await page.evaluate(async () => {
    const source = new OffscreenCanvas(2, 2);
    const context = source.getContext("2d");
    context.fillStyle = "#0000ff";
    context.fillRect(0, 0, 2, 2);
    const bytes = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "graphics-lazy-set-color-test",
      writable: false,
      async list(path) {
        return path ? [] : [{ path: "image.png", directory: false }];
      },
      async readFile() { return bytes; },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const created = await host.graphics("createFromFile", [
      int(1), string("image.png"), int(1),
    ]);
    const written = await host.graphics("setColor", [
      int(1), int(0xffff0000), int(1), int(1),
    ]);
    const pixel = await host.graphics("getColor", [int(1), int(1), int(1)]);
    host.dispose();
    return { created, written, pixel };
  });
  assert.deepEqual(lazySetColor, { created: 1, written: 1, pixel: 0xffff0000 });
  const restoredOverlayGraphics = await page.evaluate(async () => {
    const makeImage = async (color) => {
      const source = new OffscreenCanvas(1, 1);
      const context = source.getContext("2d");
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      return new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    };
    const redBytes = await makeImage("#ff0000");
    const greenBytes = await makeImage("#00ff00");
    const overlay = BreraProjectTest.createMemoryWriteOverlay();
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "graphics-overlay-restore-test",
      writable: false,
      async list() { return []; },
      async readFile() { return null; },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true, overlay);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    await host.writeFile("img0000.png", redBytes);
    const redSnapshot = new Map(
      [...overlay.files].map(([key, file]) => [key, { path: file.path, data: file.data.slice() }]),
    );
    await host.graphics("createFromFile", [int(1), string("img0000.png"), int(1)]);
    const red = await host.graphics("getColor", [int(1), int(0), int(0)]);
    await host.writeFile("img0000.png", greenBytes);
    await host.graphics("createFromFile", [int(2), string("img0000.png"), int(1)]);
    const green = await host.graphics("getColor", [int(2), int(0), int(0)]);
    BreraProjectTest.replaceMemoryWriteOverlay(overlay, redSnapshot, new Set());
    await host.graphics("createFromFile", [int(3), string("img0000.png"), int(1)]);
    const restored = await host.graphics("getColor", [int(3), int(0), int(0)]);
    host.dispose();
    return { red, green, restored };
  });
  assert.deepEqual(restoredOverlayGraphics, {
    red: 0xffff0000,
    green: 0xff00ff00,
    restored: 0xffff0000,
  });
  const failedFileCacheRetry = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    source.getContext("2d").fillRect(0, 0, 1, 1);
    const bytes = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    let reads = 0;
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "graphics-file-cache-retry-test",
      writable: false,
      async list(path) {
        return path ? [] : [{ path: "image.png", directory: false }];
      },
      async readFile() {
        reads += 1;
        if (reads === 1) throw new Error("transient image read failure");
        return bytes;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    let firstError = null;
    try {
      await host.graphics("createFromFile", [int(1), string("image.png"), int(1)]);
    } catch (error) {
      firstError = error instanceof Error ? error.message : String(error);
    }
    const second = await host.graphics("createFromFile", [
      int(2), string("image.png"), int(1),
    ]);
    host.dispose();
    return { firstError, second, reads };
  });
  assert.deepEqual(failedFileCacheRetry, {
    firstError: "transient image read failure",
    second: 1,
    reads: 2,
  });
  const bitmapOwnership = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    const context = source.getContext("2d");
    context.fillStyle = "#123456";
    context.fillRect(0, 0, 1, 1);
    const bytes = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    const nativeCreateImageBitmap = globalThis.createImageBitmap;
    const closed = [];
    const created = [];
    const types = new WeakMap();
    const prototype = ImageBitmap.prototype;
    const nativeClose = prototype.close;
    globalThis.createImageBitmap = async (...args) => {
      const bitmap = await nativeCreateImageBitmap(...args);
      const kind = args[0] instanceof Blob ? "cache" : "graphics";
      created.push(kind);
      types.set(bitmap, kind);
      return bitmap;
    };
    prototype.close = function () {
      closed.push(types.get(this) ?? "unknown");
      nativeClose.call(this);
    };
    try {
      const provider = {
        kind: "http",
        capabilities: { list: true, read: true, write: false, delete: false },
        identity: "graphics-bitmap-ownership-test",
        writable: false,
        async list(path) {
          return path ? [] : [{ path: "image.png", directory: false }];
        },
        async readFile() {
          return bytes;
        },
        async writeFile() {},
        async deleteFile() {},
      };
      const host = new BreraProjectTest.ProjectHost(provider, () => true);
      const int = (value) => ({ type: "int", value });
      const string = (value) => ({ type: "string", value });
      const first = await host.graphics("createFromFile", [int(1), string("image.png"), int(1)]);
      await host.writeFile("image.png", bytes);
      await host.graphics("getColor", [int(1), int(0), int(0)]);
      const second = await host.graphics("createFromFile", [int(2), string("image.png"), int(1)]);
      const disposed = await host.graphics("dispose", [int(2)]);
      const third = await host.graphics("createFromFile", [int(3), string("image.png"), int(1)]);
      host.dispose();
      await new Promise((resolve) => setTimeout(resolve, 0));
      return { closed: closed.sort(), created, first, second, disposed, third };
    } finally {
      globalThis.createImageBitmap = nativeCreateImageBitmap;
      prototype.close = nativeClose;
    }
  });
  assert.deepEqual(bitmapOwnership, {
    created: ["cache", "graphics", "cache", "graphics", "graphics"],
    closed: [
      "cache",
      "cache",
      "graphics",
      "graphics",
      "graphics",
    ],
    first: 1,
    second: 1,
    disposed: 1,
    third: 1,
  });
  const generatedImages = await page.evaluate(async () => {
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "generated-image-cache-test",
      writable: false,
      async list() {
        return [];
      },
      async readFile() {
        return null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const createObjectUrl = URL.createObjectURL.bind(URL);
    const revokeObjectUrl = URL.revokeObjectURL.bind(URL);
    const created = [];
    const revoked = [];
    URL.createObjectURL = (blob) => {
      const url = createObjectUrl(blob);
      created.push(url);
      return url;
    };
    URL.revokeObjectURL = (url) => {
      revoked.push(url);
      revokeObjectUrl(url);
    };
    try {
      const host = new BreraProjectTest.ProjectHost(provider, () => true);
      const int = (value) => ({ type: "int", value });
      const string = (value) => ({ type: "string", value });
      await host.graphics("create", [int(1), int(1), int(1)]);
      await host.graphics("setColor", [int(1), int(0xff123456), int(0), int(0)]);
      await host.graphics("spriteCreate", [string("DYNAMIC"), int(1)]);
      const graphicsFirst = await host.graphicsImage("1");
      const graphicsAgain = await host.graphicsImage("1");
      const spriteFirst = await host.spriteImage("DYNAMIC");
      const spriteAgain = await host.spriteImage("DYNAMIC");
      const createdBeforeMutation = created.length;
      await host.graphics("setColor", [int(1), int(0xff654321), int(0), int(0)]);
      await new Promise((resolve) => setTimeout(resolve, 0));
      const revokedAfterMutation = revoked.length;
      const graphicsUpdated = await host.graphicsImage("1");
      const spriteUpdated = await host.spriteImage("DYNAMIC");
      host.dispose();
      await new Promise((resolve) => setTimeout(resolve, 0));
      return {
        graphicsCached: graphicsFirst?.url === graphicsAgain?.url,
        spriteCached: spriteFirst?.url === spriteAgain?.url,
        graphicsInvalidated: graphicsFirst?.url !== graphicsUpdated?.url,
        spriteInvalidated: spriteFirst?.url !== spriteUpdated?.url,
        createdBeforeMutation,
        revokedAfterMutation,
        created: created.length,
        revoked: new Set(revoked).size,
      };
    } finally {
      URL.createObjectURL = createObjectUrl;
      URL.revokeObjectURL = revokeObjectUrl;
    }
  });
  assert.deepEqual(generatedImages, {
    graphicsCached: true,
    spriteCached: true,
    graphicsInvalidated: true,
    spriteInvalidated: true,
    createdBeforeMutation: 2,
    revokedAfterMutation: 2,
    created: 4,
    revoked: 4,
  });
  await page.evaluate(async () => {
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "graphics-render-refresh-test",
      writable: false,
      async list() {
        return [];
      },
      async readFile() {
        return null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const output = document.createElement("section");
    document.body.append(output);
    const waitForImage = async (previous) => {
      const deadline = performance.now() + 2_000;
      while (performance.now() < deadline) {
        const current = output.querySelector("img")?.src;
        if (current && current !== previous) return current;
        await new Promise((resolve) => requestAnimationFrame(resolve));
      }
      throw new Error(previous ? "updated dynamic sprite did not render" : "dynamic sprite did not render");
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const renderer = new BreraProjectTest.ConsoleRenderer(output);
    host.setImageInvalidator(() => renderer.invalidateImages());
    renderer.setImageResolver((name) => host.spriteImage(name));
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    try {
      await host.graphics("create", [int(1), int(1), int(1)]);
      await host.graphics("setColor", [int(1), int(0xffff0000), int(0), int(0)]);
      await host.graphics("spriteCreate", [string("DYNAMIC"), int(1)]);
      renderer.render([{
        id: 1,
        text: "",
        alignment: "LEFT",
        noBreak: false,
        single: false,
        transient: false,
        segments: [{
          text: "",
          image: {
            source: "DYNAMIC",
            height: 10,
            heightPx: true,
            width: 10,
            widthPx: true,
            y: 0,
            yPx: true,
          },
        }],
      }]);
      const before = await waitForImage();
      await host.graphics("setColor", [int(1), int(0xff00ff00), int(0), int(0)]);
      await waitForImage(before);
    } finally {
      host.setImageInvalidator(null);
      host.dispose();
      output.remove();
    }
  });
  const retainedStaticImage = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    const sourceContext = source.getContext("2d");
    sourceContext.fillStyle = "#ff0000";
    sourceContext.fillRect(0, 0, 1, 1);
    const image = new Uint8Array(
      await (await source.convertToBlob({ type: "image/png" })).arrayBuffer(),
    );
    const files = new Map([
      ["resources/sprites.csv", new TextEncoder().encode("Static,face.png\n")],
      ["resources/face.png", image],
    ]);
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "graphics-static-dispose-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          return [...files.keys()].map((value) => ({ path: value, directory: false }));
        }
        return [];
      },
      async readFile(path) { return files.get(path) ?? null; },
      async writeFile() {},
      async deleteFile() {},
    };
    const output = document.createElement("section");
    document.body.append(output);
    const waitForImage = async (visible) => {
      const deadline = performance.now() + 2_000;
      while (performance.now() < deadline) {
        const src = output.querySelector("img")?.src;
        if (visible ? Boolean(src) : src === undefined) return src;
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      throw new Error(visible ? "static sprite did not render" : "static sprite was not removed");
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const renderer = new BreraProjectTest.ConsoleRenderer(output);
    host.setImageInvalidator(() => renderer.invalidateImages());
    renderer.setImageResolver((name) => host.spriteImage(name));
    try {
      const lines = [{
        id: 1,
        text: "",
        alignment: "LEFT",
        noBreak: false,
        single: false,
        transient: false,
        segments: [{
          text: "",
          image: {
            source: "STATIC",
            height: 10,
            heightPx: true,
            width: 10,
            widthPx: true,
            y: 0,
            yPx: true,
          },
        }],
      }];
      renderer.render(lines);
      const before = await waitForImage(true);
      files.delete("resources/sprites.csv");
      const stage = await host.prepareResourceReload();
      renderer.setWrapOptions({ columns: 48, buttonWrap: false, compatiLinefeedAs1739: false });
      renderer.render(lines);
      await waitForImage(false);
      stage.rollback();
      await waitForImage(true);
      await host.graphics("spriteDispose", [{ type: "string", value: "STATIC" }]);
      const after = await waitForImage(false);
      await host.graphics("spriteDisposeAll", [{ type: "int", value: 0 }]);
      const beforeAll = await waitForImage(true);
      await host.graphics("spriteDisposeAll", [{ type: "int", value: 1 }]);
      const afterAll = await waitForImage(false);
      return { before, after, beforeAll, afterAll };
    } finally {
      host.setImageInvalidator(null);
      host.dispose();
      output.remove();
    }
  });
  assert.notEqual(retainedStaticImage.after, retainedStaticImage.before);
  assert.equal(retainedStaticImage.after, undefined);
  assert.ok(retainedStaticImage.beforeAll);
  assert.equal(retainedStaticImage.afterAll, undefined);
  const staticSprite = await page.evaluate(async () => {
    const source = new OffscreenCanvas(40, 30);
    const sourceContext = source.getContext("2d");
    sourceContext.fillStyle = "#ff0000";
    sourceContext.fillRect(1, 2, 20, 10);
    const image = new Uint8Array(
      await (await source.convertToBlob({ type: "image/png" })).arrayBuffer(),
    );
    const csv = new TextEncoder().encode(
      "Sized,face.png,1,2,20,10,-3,4,160,40,30\nPlain,face.png,1,2,20,10\n",
    );
    const files = new Map([
      ["resources/sprites.csv", csv],
      ["resources/face.png", image],
    ]);
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "static-sprite-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          return [
            { path: "resources/sprites.csv", directory: false },
            { path: "resources/face.png", directory: false },
          ];
        }
        return [];
      },
      async readFile(path) {
        return files.get(path) ?? null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    await host.graphics("create", [int(1), int(100), int(100)]);
    const drawn = await host.graphics("drawSprite", [
      int(1),
      string("Sized"),
      int(10),
      int(20),
      int(80),
      int(60),
    ]);
    const pixels = [
      await host.graphics("getColor", [int(1), int(20), int(35)]),
      await host.graphics("getColor", [int(1), int(40), int(40)]),
      await host.graphics("getColor", [int(1), int(0), int(20)]),
      await host.graphics("getColor", [int(1), int(60), int(50)]),
    ];
    await host.graphics("cbgSetSprite", [
      string("Sized"),
      int(10),
      int(-50),
      int(-1),
    ]);
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    back.width = front.width = 100;
    back.height = front.height = 100;
    await host.renderClientBackground(
      back.getContext("2d"),
      front.getContext("2d"),
      100,
      100,
      -1,
    );
    const cbgPixels = [
      [...front.getContext("2d").getImageData(15, 28, 1, 1).data],
      [...front.getContext("2d").getImageData(25, 30, 1, 1).data],
      [...front.getContext("2d").getImageData(0, 20, 1, 1).data],
    ];
    const sprite = await host.spriteImage("Sized");
    const background = await host.backgroundImage("Sized");
    const colors = [
      await host.graphics("spriteGetColor", [string("Sized"), int(20), int(15)]),
      await host.graphics("spriteGetColor", [string("Plain"), int(10), int(5)]),
    ];
    host.dispose();
    return {
      drawn,
      pixels,
      cbgPixels,
      colors,
      sprite: sprite && [sprite.width, sprite.height, sprite.x, sprite.y],
      background:
        background && [
          background.baseWidth,
          background.baseHeight,
          background.x,
          background.y,
          background.width,
          background.height,
        ],
    };
  });
  assert.deepEqual(staticSprite, {
    drawn: 1,
    pixels: [0xffff0000, 0xffff0000, 0, 0],
    cbgPixels: [
      [255, 0, 0, 255],
      [255, 0, 0, 255],
      [0, 0, 0, 0],
    ],
    colors: [0, 0xffff0000],
    sprite: [40, 30, -3, 4],
    background: [40, 30, -3, 4, 20, 10],
  });
  const pendingAnimePosition = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    source.getContext("2d").fillRect(0, 0, 1, 1);
    const image = new Uint8Array(
      await (await source.convertToBlob({ type: "image/png" })).arrayBuffer(),
    );
    const files = new Map([
      [
        "resources/sprites.csv",
        new TextEncoder().encode(
          "Anim,ANIME,10,10\nAnim,frame.png,0,0,1,1,3,4,100\n",
        ),
      ],
      ["resources/frame.png", image],
    ]);
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "pending-anime-position-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          return [
            { path: "resources/sprites.csv", directory: false },
            { path: "resources/frame.png", directory: false },
          ];
        }
        return [];
      },
      async readFile(path) {
        return files.get(path) ?? null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const nativeCreateImageBitmap = globalThis.createImageBitmap;
    let finishDecode;
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    try {
      if (!await host.spriteCreated("Anim")) throw new Error("animation validation failed");
      globalThis.createImageBitmap = (...args) => new Promise((resolve, reject) => {
        finishDecode = () => nativeCreateImageBitmap(...args).then(resolve, reject);
      });
      const imagePromise = host.spriteImage("Anim");
      while (!finishDecode) await new Promise((resolve) => setTimeout(resolve, 0));
      const positionPromise = host.graphics("spriteSetPosition", [
        string("Anim"), int(10), int(20),
      ]);
      await Promise.resolve();
      await Promise.resolve();
      finishDecode();
      const [sprite, positioned] = await Promise.all([imagePromise, positionPromise]);
      return {
        positioned,
        position: sprite && [sprite.x, sprite.y],
        frame: sprite?.frames?.[0] && [sprite.frames[0].x, sprite.frames[0].y],
      };
    } finally {
      host.dispose();
      globalThis.createImageBitmap = nativeCreateImageBitmap;
    }
  });
  assert.deepEqual(pendingAnimePosition, {
    positioned: 1,
    position: [10, 20],
    frame: [13, 24],
  });
  const staleSpriteDraw = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    source.getContext("2d").fillRect(0, 0, 1, 1);
    const image = new Uint8Array(
      await (await source.convertToBlob({ type: "image/png" })).arrayBuffer(),
    );
    const csv = new TextEncoder().encode("Static,frame.png,0,0,1,1\n");
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "stale-sprite-draw-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          return [
            { path: "resources/sprites.csv", directory: false },
            { path: "resources/frame.png", directory: false },
          ];
        }
        return [];
      },
      async readFile(path) {
        if (path === "resources/sprites.csv") return csv;
        if (path !== "resources/frame.png") return null;
        return image;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    await host.graphics("create", [int(1), int(1), int(1)]);
    await host.spriteState("Static", "width");
    const nativeCreateImageBitmap = globalThis.createImageBitmap;
    let finishDecode;
    let markStarted;
    const decoding = new Promise((resolve) => { markStarted = resolve; });
    const gate = new Promise((resolve) => { finishDecode = resolve; });
    globalThis.createImageBitmap = async (...arguments_) => {
      const bitmap = await nativeCreateImageBitmap(...arguments_);
      markStarted();
      await gate;
      return bitmap;
    };
    try {
      const drawing = host.graphics("drawSprite", [int(1), string("Static")]);
      await decoding;
      host.dispose();
      finishDecode();
      return await drawing;
    } finally {
      host.dispose();
      globalThis.createImageBitmap = nativeCreateImageBitmap;
    }
  });
  assert.equal(staleSpriteDraw, 0);
  const staleCbgCommand = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    source.getContext("2d").fillRect(0, 0, 1, 1);
    const image = new Uint8Array(
      await (await source.convertToBlob({ type: "image/png" })).arrayBuffer(),
    );
    const csv = new TextEncoder().encode("Delayed,frame.png,0,0,1,1\n");
    let releaseRead;
    let readStarted;
    const readGate = new Promise((resolve) => { releaseRead = resolve; });
    const started = new Promise((resolve) => { readStarted = resolve; });
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "stale-cbg-command-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          return [
            { path: "resources/sprites.csv", directory: false },
            { path: "resources/frame.png", directory: false },
          ];
        }
        return [];
      },
      async readFile(path) {
        if (path === "resources/sprites.csv") return csv;
        if (path !== "resources/frame.png") return null;
        readStarted();
        await readGate;
        return image;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const command = host.graphics("cbgSetSprite", [
      string("Delayed"), int(0), int(0), int(1),
    ]);
    await started;
    const reload = await host.prepareResourceReload();
    if (!reload.commit()) throw new Error("resource reload did not commit");
    releaseRead();
    const result = await command;
    host.dispose();
    return result;
  });
  assert.equal(staleCbgCommand, 0);
  const cbgBitmapCache = await page.evaluate(async () => {
    const source = new OffscreenCanvas(2, 2);
    source.getContext("2d").fillStyle = "red";
    source.getContext("2d").fillRect(0, 0, 2, 2);
    const image = new Uint8Array(
      await (await source.convertToBlob({ type: "image/png" })).arrayBuffer(),
    );
    source.getContext("2d").fillStyle = "blue";
    source.getContext("2d").fillRect(0, 0, 2, 2);
    const replacement = new Uint8Array(
      await (await source.convertToBlob({ type: "image/png" })).arrayBuffer(),
    );
    const files = new Map([
      ["resources/sprites.csv", new TextEncoder().encode("Plain,face.png,0,0,2,2\n")],
      ["resources/face.png", image],
    ]);
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "cbg-bitmap-cache-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          return [
            { path: "resources/sprites.csv", directory: false },
            { path: "resources/face.png", directory: false },
          ];
        }
        return [];
      },
      async readFile(path) {
        return files.get(path) ?? null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const nativeCreateImageBitmap = globalThis.createImageBitmap;
    const prototype = ImageBitmap.prototype;
    const nativeClose = prototype.close;
    let created = 0;
    let closed = 0;
    globalThis.createImageBitmap = async (...args) => {
      created += 1;
      return nativeCreateImageBitmap(...args);
    };
    prototype.close = function () {
      closed += 1;
      nativeClose.call(this);
    };
    try {
      const host = new BreraProjectTest.ProjectHost(provider, () => true);
      const int = (value) => ({ type: "int", value });
      const string = (value) => ({ type: "string", value });
      await host.graphics("cbgSetSprite", [string("Plain"), int(0), int(0), int(-1)]);
      const back = document.createElement("canvas").getContext("2d");
      const front = document.createElement("canvas").getContext("2d");
      await host.renderClientBackground(back, front, 2, 2, -1);
      const afterFirst = created;
      await host.renderClientBackground(back, front, 2, 2, -1);
      const afterSecond = created;
      const before = [...front.getImageData(0, 0, 1, 1).data];
      files.set("resources/face.png", replacement);
      const reload = await host.prepareResourceReload();
      reload.rollback();
      await host.renderClientBackground(back, front, 2, 2, -1);
      const afterRollback = created;
      const rolledBack = [...front.getImageData(0, 0, 1, 1).data];
      const committed = await host.prepareResourceReload();
      committed.commit();
      await host.renderClientBackground(back, front, 2, 2, -1);
      const afterCommit = [...front.getImageData(0, 0, 1, 1).data];
      await new Promise((resolve) => setTimeout(resolve, 0));
      const closedBeforeDispose = closed;
      host.dispose();
      await new Promise((resolve) => setTimeout(resolve, 0));
      return { afterFirst, afterSecond, afterRollback, closedBeforeDispose, closed, before, rolledBack, afterCommit };
    } finally {
      globalThis.createImageBitmap = nativeCreateImageBitmap;
      prototype.close = nativeClose;
    }
  });
  assert.deepEqual(cbgBitmapCache, {
    afterFirst: 2,
    afterSecond: 2,
    afterRollback: 3,
    closedBeforeDispose: 4,
    closed: 5,
    before: [255, 0, 0, 255],
    rolledBack: [255, 0, 0, 255],
    afterCommit: [0, 0, 255, 255],
  });
  const cbgPendingRollback = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    source.getContext("2d").fillStyle = "red";
    source.getContext("2d").fillRect(0, 0, 1, 1);
    const image = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    const csv = new TextEncoder().encode("Plain,face.png,0,0,1,1\n");
    const provider = {
      kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "cbg-pending-rollback", writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return ["sprites.csv", "face.png"].map((name) => ({ path: `resources/${name}`, directory: false }));
        return [];
      },
      async readFile(path) { return path.endsWith(".csv") ? csv : image; },
      async writeFile() {}, async deleteFile() {},
    };
    const nativeCreate = globalThis.createImageBitmap;
    const nativeClose = ImageBitmap.prototype.close;
    let release, started, target, targetClosed = 0, count = 0;
    let gate = new Promise((resolve) => { release = resolve; });
    let waiting = new Promise((resolve) => { started = resolve; });
    globalThis.createImageBitmap = async (...args) => {
      const bitmap = await nativeCreate(...args);
      if (++count === 2) {
        target = bitmap;
        started();
        await gate;
      }
      return bitmap;
    };
    ImageBitmap.prototype.close = function () {
      if (this === target) targetClosed += 1;
      nativeClose.call(this);
    };
    try {
      const host = new BreraProjectTest.ProjectHost(provider, () => true);
      const int = (value) => ({ type: "int", value }), string = (value) => ({ type: "string", value });
      await host.graphics("cbgSetSprite", [string("Plain"), int(0), int(0), int(-1)]);
      const back = document.createElement("canvas").getContext("2d"), front = document.createElement("canvas").getContext("2d");
      const pending = host.renderClientBackground(back, front, 1, 1, -1);
      await waiting;
      const reload = await host.prepareResourceReload();
      reload.rollback();
      release();
      await pending;
      await host.renderClientBackground(back, front, 1, 1, -1);
      const pixel = [...front.getImageData(0, 0, 1, 1).data];
      host.dispose();
      await new Promise((resolve) => setTimeout(resolve, 0));
      const closedAfterRollback = targetClosed;
      count = 0;
      target = null;
      targetClosed = 0;
      gate = new Promise((resolve) => { release = resolve; });
      waiting = new Promise((resolve) => { started = resolve; });
      const disposedHost = new BreraProjectTest.ProjectHost(provider, () => true);
      await disposedHost.graphics("cbgSetSprite", [string("Plain"), int(0), int(0), int(-1)]);
      const delayed = disposedHost.renderClientBackground(back, front, 1, 1, -1).catch(() => null);
      await waiting;
      const disposedReload = await disposedHost.prepareResourceReload();
      disposedHost.dispose();
      disposedReload.rollback();
      release();
      await delayed;
      await new Promise((resolve) => setTimeout(resolve, 0));
      return { pixel, closedAfterRollback, closedAfterDispose: targetClosed };
    } finally {
      globalThis.createImageBitmap = nativeCreate;
      ImageBitmap.prototype.close = nativeClose;
    }
  });
  assert.deepEqual(cbgPendingRollback, { pixel: [255, 0, 0, 255], closedAfterRollback: 1, closedAfterDispose: 1 });
  const cbgBitmapClearRecovery = await page.evaluate(async () => {
    const source = new OffscreenCanvas(1, 1);
    const sourceContext = source.getContext("2d");
    sourceContext.fillStyle = "#ff0000";
    sourceContext.fillRect(0, 0, 1, 1);
    const image = new Uint8Array(
      await (await source.convertToBlob({ type: "image/png" })).arrayBuffer(),
    );
    const files = new Map();
    const entries = [];
    for (let index = 0; index <= 32; index += 1) {
      const path = `resources/cbg-${index}.png`;
      files.set(path, image);
      entries.push({ path, directory: false });
    }
    const csv = new TextEncoder().encode([
      ...Array.from({ length: 33 }, (_value, index) =>
        `Cbg${index},cbg-${index}.png`,
      ),
      "",
    ].join("\n"));
    files.set("resources/sprites.csv", csv);
    entries.push({ path: "resources/sprites.csv", directory: false });
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "cbg-bitmap-clear-recovery-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        return path === "resources" ? entries : [];
      },
      async readFile(path) { return files.get(path) ?? null; },
      async writeFile() {},
      async deleteFile() {},
    };
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const nativeCreateImageBitmap = globalThis.createImageBitmap;
    const runRemoval = async (command) => {
      const host = new BreraProjectTest.ProjectHost(provider, () => true);
      const back = new OffscreenCanvas(1, 1).getContext("2d");
      const front = new OffscreenCanvas(1, 1).getContext("2d");
      let decodes = 0;
      globalThis.createImageBitmap = async (...args) => {
        decodes += 1;
        return nativeCreateImageBitmap(...args);
      };
      try {
        await Promise.all(Array.from({ length: 16 }, (_value, index) => {
          const normal = `Cbg${index * 2}`;
          const selected = `Cbg${index * 2 + 1}`;
          return host.graphics("cbgSetButtonSprite", [
            int(index), string(normal), string(selected),
            int(0), int(0), int(1), string(""),
          ]);
        }));
        for (let index = 0; index < 16; index += 1) {
          await host.renderClientBackground(back, front, 1, 1, index);
        }
        const before = decodes;
        if (command === "clearButton") {
          await host.graphics("cbgClearButton", []);
        } else {
          await host.graphics("cbgRemoveRange", [int(1), int(32)]);
        }
        await host.graphics("cbgSetSprite", [
          string("Cbg32"), int(0), int(0), int(1),
        ]);
        await host.renderClientBackground(back, front, 1, 1, -1);
        return { before, after: decodes };
      } finally {
        host.dispose();
      }
    };
    try {
      const clearButton = await runRemoval("clearButton");
      const removeRange = await runRemoval("removeRange");
      return { clearButton, removeRange };
    } finally {
      globalThis.createImageBitmap = nativeCreateImageBitmap;
    }
  });
  assert.deepEqual(cbgBitmapClearRecovery, {
    clearButton: { before: 64, after: 66 },
    removeRange: { before: 64, after: 66 },
  });
  const runtimeCaps = await page.evaluate(async () => {
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "runtime-media-cap-test",
      writable: false,
      async list() {
        return [];
      },
      async readFile() {
        return null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    await host.graphics("create", [int(1), int(1), int(1)]);
    await host.graphics("spriteAnimeCreate", [string("ANIME"), int(1), int(1)]);
    const frames = [];
    for (let index = 0; index < 129; index += 1) {
      frames.push(await host.graphics("spriteAnimeAddFrame", [
        string("ANIME"), int(1), int(0), int(0), int(1), int(1), int(0), int(0), int(1),
      ]));
    }
    const layers = [];
    for (let index = 0; index < 257; index += 1) {
      layers.push(await host.graphics("cbgSetGraphics", [
        int(1), int(0), int(0), int(1),
      ]));
    }
    host.dispose();
    return {
      acceptedFrames: frames.filter(Boolean).length,
      rejectedFrame: frames.at(-1),
      acceptedLayers: layers.filter(Boolean).length,
      rejectedLayer: layers.at(-1),
    };
  });
  assert.deepEqual(runtimeCaps, {
    acceptedFrames: 128,
    rejectedFrame: 0,
    acceptedLayers: 256,
    rejectedLayer: 0,
  });
  const cbg = await page.evaluate(async () => {
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "cbg-test",
      writable: false,
      async list() {
        return [];
      },
      async readFile() {
        return null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    for (const id of [1, 2, 3]) {
      await host.graphics("create", [int(id), int(2), int(2)]);
    }
    await host.graphics("clear", [int(1), int(0xffff0000)]);
    await host.graphics("clear", [int(2), int(0xff0000ff)]);
    await host.graphics("setColor", [int(3), int(0xff123456), int(0), int(0)]);
    await host.graphics("setColor", [int(3), int(0x80123456), int(1), int(0)]);
    await host.graphics("spriteCreate", [string("NORMAL"), int(1)]);
    await host.graphics("spriteCreate", [string("SELECTED"), int(2)]);
    await host.graphics("cbgSetGraphics", [int(1), int(1), int(0), int(1)]);
    await host.graphics("cbgSetButtonSprite", [
      int(0x123456),
      string("NORMAL"),
      string("SELECTED"),
      int(0),
      int(0),
      int(-1),
      string("button tip"),
    ]);
    await host.graphics("cbgSetButtonMap", [int(3)]);
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    back.width = front.width = 4;
    back.height = front.height = 4;
    const backContext = back.getContext("2d");
    const frontContext = front.getContext("2d");
    await host.renderClientBackground(backContext, frontContext, 4, 4, -1);
    const normal = [
      [...backContext.getImageData(1, 2, 1, 1).data],
      [...frontContext.getImageData(0, 2, 1, 1).data],
    ];
    await host.renderClientBackground(backContext, frontContext, 4, 4, 0x123456);
    const selected = [...frontContext.getImageData(0, 2, 1, 1).data];
    const hit = [
      host.clientBackgroundButtonAt(0, 2, 4),
      host.clientBackgroundButtonAt(1, 2, 4),
      host.clientBackgroundButtonAt(0, 1, 4),
    ];
    const tooltip = host.clientBackgroundTooltip(0x123456);
    const tooltipHost = new BreraProjectTest.ProjectHost(provider, () => true);
    await tooltipHost.graphics("create", [int(12), int(1), int(1)]);
    await tooltipHost.graphics("setColor", [int(12), int(0xff123456), int(0), int(0)]);
    await tooltipHost.graphics("spriteCreate", [string("NORMAL"), int(12)]);
    await tooltipHost.graphics("spriteCreate", [string("SELECTED"), int(12)]);
    await tooltipHost.graphics("cbgSetButtonSprite", [
      int(0x123456),
      string("NORMAL"),
      string("SELECTED"),
      int(0),
      int(0),
      int(-1),
      string("button tip"),
    ]);
    await tooltipHost.graphics("cbgSetButtonMap", [int(12)]);
    const tooltipConsole = document.createElement("div");
    document.body.append(tooltipConsole);
    const tooltipRenderer = new BreraProjectTest.ClientBackgroundRenderer(
      document.createElement("canvas"),
      document.createElement("canvas"),
      tooltipConsole,
      tooltipHost,
    );
    tooltipRenderer.select(0x123456);
    const initialTooltip = tooltipConsole.title;
    await tooltipHost.graphics("cbgSetButtonSprite", [
      int(0x123456),
      string("NORMAL"),
      string("SELECTED"),
      int(0),
      int(0),
      int(1),
      string("updated tip"),
    ]);
    const updatedTooltip = tooltipConsole.title;
    await tooltipHost.graphics("cbgRemoveRange", [int(-1), int(1)]);
    const removedTooltip = tooltipConsole.title;
    tooltipRenderer.dispose();
    tooltipConsole.remove();
    tooltipHost.dispose();
    await host.graphics("spriteDispose", [string("NORMAL")]);
    await host.graphics("spriteCreate", [string("NORMAL"), int(2)]);
    await host.renderClientBackground(backContext, frontContext, 4, 4, -1);
    const recreated = [...frontContext.getImageData(0, 2, 1, 1).data];
    await host.graphics("cbgRemoveRange", [int(-1), int(-1)]);
    await host.renderClientBackground(backContext, frontContext, 4, 4, 0x123456);
    const removed = [...frontContext.getImageData(0, 2, 1, 1).data];
    await host.graphics("dispose", [int(1)]);
    await host.renderClientBackground(backContext, frontContext, 4, 4, -1);
    const disposed = [...backContext.getImageData(1, 2, 1, 1).data];
    const invalidDepth = await host
      .graphics("cbgSetGraphics", [int(2), int(0), int(0), int(0)])
      .then(() => false, () => true);
    await host.graphics("cbgSetGraphics", [int(2), int(0), int(0), int(2)]);
    await host.graphics("cbgSetButtonSprite", [
      int(0x123456),
      string("SELECTED"),
      string("SELECTED"),
      int(0),
      int(0),
      int(-2),
    ]);
    await host.graphics("cbgSetButtonMap", [int(3)]);
    await host.graphics("cbgClearButton", []);
    await host.renderClientBackground(backContext, frontContext, 4, 4, 0x123456);
    const clearButton = [
      [...backContext.getImageData(0, 2, 1, 1).data],
      [...frontContext.getImageData(0, 2, 1, 1).data],
      host.clientBackgroundButtonAt(0, 2, 4),
    ];
    await host.graphics("cbgClear", []);
    await host.renderClientBackground(backContext, frontContext, 4, 4, -1);
    const cleared = [...backContext.getImageData(0, 2, 1, 1).data];
    await host.graphics("setColor", [int(3), int(0xff000000), int(0), int(1)]);
    await host.graphics("cbgSetButtonSprite", [
      int(0),
      string("SELECTED"),
      string("SELECTED"),
      int(0),
      int(0),
      int(-1),
      string("zero tip"),
    ]);
    await host.graphics("cbgSetButtonMap", [int(3)]);
    const zeroButton = {
      hit: host.clientBackgroundButtonAt(0, 3, 4),
      tooltip: host.clientBackgroundTooltip(0),
    };
    await host.graphics("cbgClear", []);
    await host.graphics("cbgSetGraphics", [int(2), int(0), int(0), int(1)]);
    await host.graphics("cbgSetGraphics", [int(2), int(0), int(0), int(2)]);
    await host.graphics("cbgSetButtonMap", [int(2)]);
    const graphicsLayersBeforeDispose = {
      active: host.hasClientBackground(),
      behind: host.hasClientBackgroundBehind(),
    };
    await host.graphics("dispose", [int(2)]);
    const buttonAfterDispose = host.clientBackgroundButtonAt(0, 2, 4);
    const graphicsLayersAfterDispose = {
      active: host.hasClientBackground(),
      behind: host.hasClientBackgroundBehind(),
    };
    await host.graphics("create", [int(2), int(4), int(4)]);
    await host.graphics("setColor", [int(2), int(0xff654321), int(0), int(0)]);
    await host.renderClientBackground(backContext, frontContext, 4, 4, -1);
    const recreatedGraphics = [
      [...backContext.getImageData(0, 2, 1, 1).data],
      host.clientBackgroundButtonAt(0, 0, 4),
    ];
    return {
      normal,
      selected,
      hit,
      tooltip,
      initialTooltip,
      updatedTooltip,
      removedTooltip,
      recreated,
      removed,
      disposed,
      invalidDepth,
      clearButton,
      cleared,
      zeroButton,
      graphicsLayersBeforeDispose,
      graphicsLayersAfterDispose,
      buttonAfterDispose,
      recreatedGraphics,
    };
  });
  assert.deepEqual(cbg.normal, [
    [255, 0, 0, 255],
    [255, 0, 0, 255],
  ]);
  assert.deepEqual(cbg.selected, [0, 0, 255, 255]);
  assert.deepEqual(cbg.hit, [0x123456, -1, -1]);
  assert.equal(cbg.tooltip, "button tip");
  assert.equal(cbg.initialTooltip, "button tip");
  assert.equal(cbg.updatedTooltip, "updated tip");
  assert.equal(cbg.removedTooltip, "");
  assert.deepEqual(cbg.recreated, [0, 0, 0, 0]);
  assert.deepEqual(cbg.removed, [0, 0, 0, 0]);
  assert.deepEqual(cbg.disposed, [0, 0, 0, 0]);
  assert.equal(cbg.invalidDepth, true);
  assert.deepEqual(cbg.clearButton, [[0, 0, 255, 255], [0, 0, 0, 0], -1]);
  assert.deepEqual(cbg.cleared, [0, 0, 0, 0]);
  assert.deepEqual(cbg.zeroButton, { hit: 0, tooltip: "zero tip" });
  assert.deepEqual(cbg.graphicsLayersBeforeDispose, { active: true, behind: true });
  assert.deepEqual(cbg.graphicsLayersAfterDispose, { active: false, behind: false });
  assert.equal(cbg.buttonAfterDispose, -1);
  assert.deepEqual(cbg.recreatedGraphics, [[101, 67, 33, 255], 0x654321]);
  const resourceCbg = await page.evaluate(async () => {
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const source = new OffscreenCanvas(4097, 1);
    const sourceContext = source.getContext("2d");
    sourceContext.fillStyle = "#ff0000";
    sourceContext.fillRect(0, 0, 4097, 1);
    sourceContext.fillStyle = "#00ff00";
    sourceContext.fillRect(1, 0, 1, 1);
    const image = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    const files = new Map([
      ["resources/sprites.csv", new TextEncoder().encode("ICON,image.png,0,0,1,1")],
      ["resources/image.png", image],
    ]);
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: true, delete: true },
      identity: "resource-cbg-test",
      writable: true,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [
          { path: "resources/sprites.csv", directory: false },
          { path: "resources/image.png", directory: false },
        ];
        return [];
      },
      async readFile(path) { return files.get(path) ?? null; },
      async writeFile(path, data) { files.set(path, data.slice()); },
      async deleteFile(path) { files.delete(path); },
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => false);
    await host.graphics("cbgSetSprite", [string("ICON"), int(0), int(0), int(-1)]);
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 1;
    const context = canvas.getContext("2d");
    await host.renderClientBackground(context, context, 1, 1, -1);
    const initial = [...context.getImageData(0, 0, 1, 1).data];
    await host.writeFile(
      "resources/sprites.csv",
      new TextEncoder().encode("ICON,image.png,1,0,1,1"),
    );
    await host.renderClientBackground(context, context, 1, 1, -1);
    const afterWrite = [...context.getImageData(0, 0, 1, 1).data];
    const pixel = async () => {
      context.clearRect(0, 0, 1, 1);
      await host.renderClientBackground(context, context, 1, 1, -1);
      return [...context.getImageData(0, 0, 1, 1).data];
    };
    await host.graphics("spriteDispose", [string("ICON")]);
    await host.graphics("spriteDisposeAll", [int(0)]);
    const disposed = await pixel();
    const attached = await host.graphics("cbgSetSprite", [string("ICON"), int(0), int(0), int(-1)]);
    const restored = await pixel();
    await host.graphics("spriteDisposeAll", [int(1)]);
    const retained = await pixel();
    const registered = await host.spriteCreated("ICON");
    host.dispose();
    return { initial, afterWrite, disposed, attached, restored, retained, registered };
  });
  assert.deepEqual(resourceCbg, {
    disposed: [0, 0, 0, 0],
    attached: 1,
    restored: [0, 255, 0, 255],
    retained: [0, 255, 0, 255],
    registered: false,
    initial: [255, 0, 0, 255],
    afterWrite: [0, 255, 0, 255],
  });
  const resourceIdentityCbg = await page.evaluate(async () => {
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const source = new OffscreenCanvas(2, 1);
    const sourceContext = source.getContext("2d");
    sourceContext.fillStyle = "#ff0000";
    sourceContext.fillRect(0, 0, 1, 1);
    sourceContext.fillStyle = "#00ff00";
    sourceContext.fillRect(1, 0, 1, 1);
    const image = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    const files = new Map([
      ["resources/sprites.csv", new TextEncoder().encode([
        "ICON,image.png,0,0,1,1",
        "NORMAL,image.png,0,0,1,1",
        "SELECTED,image.png,1,0,1,1",
      ].join("\n"))],
      ["resources/image.png", image],
    ]);
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: true, delete: true },
      identity: "resource-identity-cbg-test",
      writable: true,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [
          { path: "resources/sprites.csv", directory: false },
          { path: "resources/image.png", directory: false },
        ];
        return [];
      },
      async readFile(path) { return files.get(path) ?? null; },
      async writeFile(path, data) { files.set(path, data.slice()); },
      async deleteFile(path) { files.delete(path); },
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => false);
    const icon = await host.spriteIdentity("ICON");
    const normal = await host.spriteIdentity("NORMAL");
    const selected = await host.spriteIdentity("SELECTED");
    if (!icon || !normal || !selected) throw new Error("sprite identity lookup failed");
    await host.graphics(
      "cbgSetSprite",
      [string("ICON"), int(0), int(0), int(-1)],
      undefined,
      icon.generation,
    );
    await host.graphics(
      "cbgSetButtonSprite",
      [int(7), string("NORMAL"), string("SELECTED"), int(1), int(0), int(-1)],
      undefined,
      normal.generation,
      selected.generation,
    );
    const canvas = document.createElement("canvas");
    canvas.width = 3;
    canvas.height = 1;
    const context = canvas.getContext("2d");
    const render = async (button) => {
      await host.renderClientBackground(context, context, 3, 1, button);
      return [0, 1, 2].map((x) => [...context.getImageData(x, 0, 1, 1).data]);
    };
    const initialNormal = await render(-1);
    const initialSelected = await render(7);
    await host.writeFile(
      "resources/sprites.csv",
      new TextEncoder().encode([
        "ICON,image.png,1,0,1,1",
        "NORMAL,image.png,1,0,1,1",
        "SELECTED,image.png,0,0,1,1",
      ].join("\n")),
    );
    const updatedNormal = await render(-1);
    const updatedSelected = await render(7);
    host.dispose();
    return { initialNormal, initialSelected, updatedNormal, updatedSelected };
  });
  assert.deepEqual(resourceIdentityCbg, {
    initialNormal: [
      [255, 0, 0, 255],
      [255, 0, 0, 255],
      [0, 0, 0, 0],
    ],
    initialSelected: [
      [255, 0, 0, 255],
      [0, 255, 0, 255],
      [0, 0, 0, 0],
    ],
    updatedNormal: [
      [0, 255, 0, 255],
      [0, 255, 0, 255],
      [0, 0, 0, 0],
    ],
    updatedSelected: [
      [0, 255, 0, 255],
      [255, 0, 0, 255],
      [0, 0, 0, 0],
    ],
  });
  const memoryResourceRace = await page.evaluate(async () => {
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const source = new OffscreenCanvas(2, 1);
    const sourceContext = source.getContext("2d");
    sourceContext.fillStyle = "#ff0000";
    sourceContext.fillRect(0, 0, 1, 1);
    sourceContext.fillStyle = "#00ff00";
    sourceContext.fillRect(1, 0, 1, 1);
    const image = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    const oldCsv = new TextEncoder().encode("ICON,image.png,0,0,1,1");
    const newCsv = new TextEncoder().encode("ICON,image.png,1,0,1,1");
    let releaseCsv;
    let csvStarted;
    const csvReady = new Promise((resolve) => { csvStarted = resolve; });
    const csvGate = new Promise((resolve) => { releaseCsv = resolve; });
    let gate = true;
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "memory-resource-race-test",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [
          { path: "resources/sprites.csv", directory: false },
          { path: "resources/image.png", directory: false },
        ];
        return [];
      },
      async readFile(path) {
        if (path === "resources/sprites.csv" && gate) {
          gate = false;
          csvStarted();
          await csvGate;
          return oldCsv;
        }
        if (path === "resources/image.png") return image;
        return oldCsv;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const oldImagePromise = host.spriteImage("ICON");
    await csvReady;
    await host.writeFile("resources/sprites.csv", newCsv);
    releaseCsv();
    const oldImage = await oldImagePromise;
    let oldPixel = null;
    if (oldImage?.url) {
      const bitmap = await createImageBitmap(await (await fetch(oldImage.url)).blob());
      const probe = new OffscreenCanvas(1, 1);
      const probeContext = probe.getContext("2d");
      probeContext.drawImage(bitmap, 0, 0);
      oldPixel = [...probeContext.getImageData(0, 0, 1, 1).data];
      bitmap.close();
    }
    await host.graphics("cbgSetSprite", [string("ICON"), int(0), int(0), int(-1)]);
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 1;
    const context = canvas.getContext("2d");
    await host.renderClientBackground(context, context, 1, 1, -1);
    const current = [...context.getImageData(0, 0, 1, 1).data];
    host.dispose();
    return { oldWasDiscarded: oldImage === null, oldPixel, current };
  });
  assert.equal(memoryResourceRace.oldWasDiscarded || memoryResourceRace.oldPixel?.[1] === 255, true);
  assert.deepEqual(memoryResourceRace.current, [0, 255, 0, 255]);
  const rendererRejections = await page.evaluate(async () => {
    const output = document.createElement("section");
    document.body.append(output);
    const errors = [];
    const onUnhandled = (event) => {
      errors.push(String(event.reason));
      event.preventDefault();
    };
    addEventListener("unhandledrejection", onUnhandled);
    const renderer = new BreraProjectTest.ConsoleRenderer(output);
    const reject = () => Promise.reject(new Error("forced image resolver failure"));
    renderer.setImageResolver(reject);
    renderer.setTooltipImageResolver(reject);
    renderer.render([{
      id: 1,
      text: "",
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
      segments: [{
        text: "",
        image: {
          source: "FACE",
          buttonSource: "FACE_BUTTON",
          mappingSource: "FACE_MAP",
          height: 10,
          heightPx: true,
          width: 10,
          widthPx: true,
          y: 0,
          yPx: true,
        },
        tooltip: {
          content: "FACE_TIP",
          image: true,
          custom: false,
          foreground: 0xffffff,
          background: 0,
          delay: 0,
          duration: 0,
          font: "",
          fontSize: 16,
          format: 0,
        },
      }],
    }]);
    await new Promise((resolve) => setTimeout(resolve, 20));
    removeEventListener("unhandledrejection", onUnhandled);
    output.remove();
    return errors;
  });
  assert.deepEqual(rendererRejections, []);
  const replayGraphics = await page.evaluate(async () => {
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "graphics-replay-transaction",
      writable: false,
      async list() { return []; },
      async readFile() { return null; },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    await host.graphics("create", [int(1), int(2), int(2)]);
    await host.graphics("setBrush", [int(1), int(0x80ff0000)]);
    await host.graphics("fillRectangle", [int(1), int(0), int(0), int(2), int(2)]);
    await host.graphics("spriteCreate", [string("DYNAMIC"), int(1)]);
    await host.graphics("spriteSetPosition", [string("DYNAMIC"), int(3), int(4)]);
    await host.graphics("cbgSetGraphics", [int(1), int(0), int(0), int(1)]);
    await host.graphics("create", [int(2), int(1), int(1)]);
    await host.graphics("setColor", [int(2), int(0xff123456), int(0), int(0)]);
    await host.graphics("create", [int(3), int(3), int(3)]);
    await host.graphics("drawGraphicsRotated", [int(3), int(2), int(90), int(1), int(1)]);
    await host.graphics("clear", [int(3), int(0)]);
    const identity = await host.spriteIdentity("DYNAMIC");
    const transaction = await host.beginReplayGraphics();
    await host.graphics("fillRectangle", [int(1), int(0), int(0), int(2), int(2)]);
    await host.graphics("setBrush", [int(1), int(0xff00ff00)]);
    await host.graphics("spriteSetPosition", [string("DYNAMIC"), int(7), int(8)]);
    await host.graphics("spriteDispose", [string("DYNAMIC")]);
    await host.graphics("cbgClear", []);
    await host.graphics("dispose", [int(1)]);
    await host.graphics("create", [int(1), int(1), int(1)]);
    await host.graphics("drawGraphicsRotated", [int(3), int(2), int(90), int(1), int(1)]);
    transaction.rollback();
    const restored = {
      color: await host.graphics("getColor", [int(1), int(0), int(0)]),
      x: await host.spriteState("DYNAMIC", "x"),
      y: await host.spriteState("DYNAMIC", "y"),
      identity: await host.spriteIdentity("DYNAMIC"),
      background: host.hasClientBackground(),
    };
    await host.graphics("fillRectangle", [int(1), int(0), int(0), int(2), int(2)]);
    restored.afterFill = await host.graphics("getColor", [int(1), int(0), int(0)]);
    await host.graphics("drawGraphics", [int(3), int(2), int(1), int(0), int(1), int(1), int(0), int(0), int(1), int(1)]);
    restored.transformed = [
      await host.graphics("getColor", [int(3), int(1), int(1)]),
      await host.graphics("getColor", [int(3), int(1), int(0)]),
    ];
    const committed = await host.beginReplayGraphics();
    await host.graphics("setColor", [int(1), int(0xff123456), int(0), int(0)]);
    committed.commit();
    committed.rollback();
    restored.committedColor = await host.graphics("getColor", [int(1), int(0), int(0)]);
    host.dispose();
    return { identity, restored };
  });
  assert.deepEqual(replayGraphics, {
    identity: { created: true, generation: 1 },
    restored: {
      color: 0x80ff0000,
      x: 3,
      y: 4,
      identity: { created: true, generation: 1 },
      background: true,
      afterFill: 0xc0ff0000,
      transformed: [0xff123456, 0],
      committedColor: 0xff123456,
    },
  });

  const pendingReplay = await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(2, 2);
    canvas.getContext("2d").fillRect(0, 0, 2, 2);
    const png = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    let release;
    let markStarted;
    const gate = new Promise((resolve) => { release = resolve; });
    const started = new Promise((resolve) => { markStarted = resolve; });
    let reads = 0;
    const files = new Map([
      ["resources/images.csv", new TextEncoder().encode("slow,slow.png\n")],
      ["resources/slow.png", png],
    ]);
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "pending-replay",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [...files.keys()].map((name) => ({ path: name, directory: false }));
        return [];
      },
      async readFile(path) {
        if (path === "resources/slow.png") {
          reads += 1;
          markStarted();
          await gate;
        }
        return files.get(path) ?? null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const first = host.spriteImage("slow");
    await started;
    const transaction = await Promise.race([
      host.beginReplayGraphics(),
      new Promise((_, reject) => setTimeout(() => reject(new Error("replay checkpoint waited for a sprite")), 1500)),
    ]);
    transaction.rollback();
    const second = host.spriteImage("slow");
    await new Promise((resolve) => setTimeout(resolve, 30));
    const readsWhileBlocked = reads;
    release();
    const [, restored] = await Promise.all([first, second]);
    host.dispose();
    return { readsWhileBlocked, restored: restored !== null };
  });
  assert.deepEqual(pendingReplay, { readsWhileBlocked: 1, restored: true });

  const completedDuringReplay = await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(2, 2);
    canvas.getContext("2d").fillRect(0, 0, 2, 2);
    const png = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    let release;
    let markStarted;
    const gate = new Promise((resolve) => { release = resolve; });
    const started = new Promise((resolve) => { markStarted = resolve; });
    const files = new Map([
      ["resources/images.csv", new TextEncoder().encode("slow,slow.png\n")],
      ["resources/slow.png", png],
    ]);
    const provider = {
      kind: "http", capabilities: { list: true, read: true, write: false, delete: false },
      identity: "completed-during-replay", writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [...files.keys()].map((name) => ({ path: name, directory: false }));
        return [];
      },
      async readFile(path) {
        if (path === "resources/slow.png") { markStarted(); await gate; }
        return files.get(path) ?? null;
      },
      async writeFile() {}, async deleteFile() {},
    };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const pending = host.spriteImage("slow");
    await started;
    const transaction = await host.beginReplayGraphics();
    release();
    await pending;
    const int = (value) => ({ type: "int", value });
    await host.graphics("spriteSetPosition", [{ type: "string", value: "slow" }, int(7), int(8)]);
    transaction.rollback();
    const position = [await host.spriteState("slow", "x"), await host.spriteState("slow", "y")];
    host.dispose();
    return position;
  });
  assert.deepEqual(completedDuringReplay, [0, 0]);

  const geometryRegression = await page.evaluate(async () => {
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "geometry", writable: false, async list() { return []; }, async readFile() { return null; }, async writeFile() {}, async deleteFile() {} };
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    await host.graphics("create", [int(1), int(8), int(8)]);
    await host.graphics("create", [int(2), int(1), int(1)]);
    await host.graphics("setColor", [int(2), int(0xffff0000), int(0), int(0)]);
    await host.graphics("drawGraphicsRotated", [int(1), int(2), int(90), int(2), int(2)]);
    await host.graphics("drawGraphicsRotated", [int(1), int(2), int(-90), int(1), int(1)]);
    await host.graphics("clear", [int(1), int(0)]);
    await host.graphics("drawGraphics", [int(1), int(2), int(2), int(2), int(1), int(1), int(0), int(0), int(1), int(1)]);
    const rotation = [await host.graphics("getColor", [int(1), int(2), int(0)]), await host.graphics("getColor", [int(1), int(4), int(2)])];
    await host.graphics("spriteCreate", [string("S"), int(2)]);
    let rangeError = false;
    try { await host.graphics("spriteSetPosition", [string("S"), int(2147483648), int(0)]); } catch { rangeError = true; }
    const colorRangeErrors = [];
    for (const [x, y] of [[2147483648, 0], [0, -2147483649]]) {
      try { await host.graphics("spriteGetColor", [string("S"), int(x), int(y)]); colorRangeErrors.push(false); } catch { colorRangeErrors.push(true); }
    }
    const missingColor = await host.graphics("spriteGetColor", [string("missing"), int(2147483648), int(0)]);
    await host.graphics("spriteSetPosition", [string("S"), int(2147483647), int(0)]);
    await host.graphics("spriteMove", [string("S"), int(1), int(0)]);
    const wrapped = await host.spriteState("S", "x");
    await host.graphics("create", [int(3), int(3), int(1)]);
    await host.graphics("clear", [int(3), int(0xffff0000)]);
    await host.graphics("spriteCreate", [string("wide"), int(3)]);
    await host.graphics("spriteSetPosition", [string("wide"), int(1), int(0)]);
    await host.graphics("create", [int(4), int(4), int(1)]);
    await host.graphics("drawSprite", [int(4), string("wide"), int(0), int(0), int(2), int(1)]);
    const scaled = await Promise.all([0, 1, 2].map((x) => host.graphics("getColor", [int(4), int(x), int(0)])));
    await host.graphics("create", [int(5), int(2), int(1)]);
    await host.graphics("clear", [int(5), int(0xffff0000)]);
    await host.graphics("spriteCreate", [string("zero"), int(5)]);
    await host.graphics("create", [int(6), int(1), int(1)]);
    await host.graphics("drawSprite", [int(6), string("zero"), int(0), int(0), int(1073741824), int(1)]);
    const unpositioned = await host.graphics("getColor", [int(6), int(0), int(0)]);
    await host.graphics("cbgSetGraphics", [int(2), int(0), int(0), int(1)]);
    const hadLayer = host.hasClientBackground();
    await host.graphics("cbgRemoveRange", [int(9007199254740993n), int(9007199254740993n)]);
    const layerRemoved = !host.hasClientBackground();
    host.dispose();
    return { rotation, rangeError, colorRangeErrors, missingColor, wrapped, scaled, unpositioned, hadLayer, layerRemoved };
  });
  assert.deepEqual(geometryRegression, { rotation: [0xffff0000, 0], rangeError: true, colorRangeErrors: [true, true], missingColor: -1, wrapped: -2147483648, scaled: [0xffff0000, 0xffff0000, 0], unpositioned: 0xffff0000, hadLayer: true, layerRemoved: true });

  const pngMatrix = await page.evaluate(async () => {
    const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEUlEQVR4nGNYtfsMg6CScQMAEM4DGJcRC0gAAAAASUVORK5CYII="), (character) => character.charCodeAt(0));
    const files = new Map([["resources/a.csv", new TextEncoder().encode("H,image.png,0,0,2,1\n")], ["resources/image.png", png]]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "png-matrix", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; }, async writeFile() {}, async deleteFile() {} };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const matrix = Array(25).fill(0);
    for (const index of [0, 6, 12, 18, 24]) matrix[index] = 256;
    matrix[23] = 256;
    await host.graphics("create", [int(1), int(2), int(1)]);
    await host.graphics("drawSprite", [int(1), { type: "string", value: "H" }, int(0), int(0), int(2), int(1), ...matrix.map(int)]);
    const result = await host.graphics("getColor", [int(1), int(0), int(0)]);
    host.dispose();
    return result;
  });
  assert.equal(pngMatrix, 0xffaabbcc);

  const rawSpriteColors = await page.evaluate(async () => {
    const decode = (value) => Uint8Array.from(atob(value), (character) => character.charCodeAt(0));
    const pngCanvas = new OffscreenCanvas(16, 16);
    const pngContext = pngCanvas.getContext("2d");
    pngContext.fillStyle = "red";
    pngContext.fillRect(0, 0, 16, 16);
    const files = new Map([
      ["resources/a.csv", new TextEncoder().encode("png,source.png\ngif,full.gif\npartial,partial.gif\n")],
      ["resources/source.png", new Uint8Array(await (await pngCanvas.convertToBlob()).arrayBuffer())],
      ["resources/full.gif", decode("R0lGODlhAgABAIAAAKq7zBEiMyH5BAEAAAAALAAAAAACAAEAAAgFAAEECAgAOw==")],
      ["resources/partial.gif", decode("R0lGODlhAgABAIAAAKq7zBEiMyH5BAEAAAAALAAAAAABAAEAAAICRAEAOw==")],
    ]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "raw-sprite-colors", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; }, async writeFile() {}, async deleteFile() {} };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const original = globalThis.DecompressionStream;
    let inflates = 0;
    globalThis.DecompressionStream = class extends original {
      constructor(format) { super(format); inflates += 1; }
    };
    try {
      const png = [];
      for (let n = 0; n < 8; n += 1) png.push(await host.graphics("spriteGetColor", [string("png"), int(15), int(15)]));
      const gif = [];
      for (const x of [0, 1]) gif.push(await host.graphics("spriteGetColor", [string("gif"), int(x), int(0)]));
      const matrix = Array(25).fill(0);
      for (const index of [0, 6, 12, 18, 23, 24]) matrix[index] = 256;
      const drawn = [];
      for (const [id, name] of [[1, "gif"], [2, "partial"]]) {
        await host.graphics("create", [int(id), int(2), int(1)]);
        await host.graphics("drawSprite", [int(id), string(name), int(0), int(0), int(2), int(1), ...matrix.map(int)]);
        drawn.push(await Promise.all([0, 1].map((x) => host.graphics("getColor", [int(id), int(x), int(0)]))));
      }
      return { png, inflates, gif, drawn };
    } finally {
      globalThis.DecompressionStream = original;
      host.dispose();
    }
  });
  assert.deepEqual(rawSpriteColors, { png: Array(8).fill(0xffff0000), inflates: 1, gif: [0x00aabbcc, 0xff112233], drawn: [[0xffaabbcc, 0xff112233], [0xffaabbcc, 0xff000000]] });

  const pendingFrame = await page.evaluate(async () => {
    const makePng = async (color, width = 1) => {
      const canvas = new OffscreenCanvas(width, 1);
      const context = canvas.getContext("2d");
      context.fillStyle = color;
      context.fillRect(0, 0, width, 1);
      return new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    };
    const files = new Map([["resources/a.csv", new TextEncoder().encode("blue,blue.png\nred,red.png\nwide,wide.png,0,0,2,1,1,0,100,4,1\n")], ["resources/blue.png", await makePng("blue")], ["resources/red.png", await makePng("red")], ["resources/wide.png", await makePng("red", 2)]]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "pending-frame", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; }, async writeFile() {}, async deleteFile() {} };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const back = new OffscreenCanvas(1, 1).getContext("2d");
    const front = new OffscreenCanvas(1, 1).getContext("2d");
    const pixel = () => [...back.getImageData(0, 0, 1, 1).data];
    await host.graphics("cbgSetSprite", [string("blue"), int(0), int(0), int(1)]);
    await host.renderClientBackground(back, front, 1, 1, -1);
    await host.graphics("cbgSetSprite", [string("red"), int(0), int(0), int(2)]);
    const original = globalThis.createImageBitmap;
    let start, release;
    const entered = new Promise((resolve) => { start = resolve; });
    const gate = new Promise((resolve) => { release = resolve; });
    globalThis.createImageBitmap = async (...args) => { start(); await gate; return original(...args); };
    try {
      const controller = new AbortController();
      const pending = host.renderClientBackground(back, front, 1, 1, -1, () => true, controller.signal, { width: 2, height: 1, scale: 1 });
      await entered;
      const during = pixel();
      const duringWidth = back.canvas.width;
      controller.abort();
      const cancelled = await Promise.race([pending.then(() => "resolved", (error) => error.name), new Promise((resolve) => setTimeout(() => resolve("timeout"), 1000))]);
      await host.graphics("cbgRemoveRange", [int(2), int(2)]);
      await host.renderClientBackground(back, front, 2, 1, -1, () => true, undefined, { width: 2, height: 1, scale: 1 });
      const after = pixel();
      const resizedWidth = back.canvas.width;
      release();
      globalThis.createImageBitmap = original;
      await new Promise((resolve) => setTimeout(resolve, 10));
      const late = pixel();
      const originalBlob = OffscreenCanvas.prototype.convertToBlob;
      let imageStart, imageRelease;
      const imageEntered = new Promise((resolve) => { imageStart = resolve; });
      const imageGate = new Promise((resolve) => { imageRelease = resolve; });
      OffscreenCanvas.prototype.convertToBlob = async function (...args) { imageStart(); await imageGate; return originalBlob.apply(this, args); };
      try {
        const image = host.spriteImage("blue");
        await imageEntered;
        const move = await Promise.race([host.graphics("spriteMove", [string("blue"), int(3), int(0)]), new Promise((resolve) => setTimeout(() => resolve("timeout"), 1000))]);
        const x = await host.spriteState("blue", "x");
        imageRelease();
        const imageX = (await image)?.x;
        await host.graphics("cbgClear", []);
        await host.graphics("cbgSetSprite", [string("wide"), int(0), int(0), int(1)]);
        const wide = new OffscreenCanvas(7, 1).getContext("2d");
        await host.renderClientBackground(wide, wide, 7, 1, -1);
        const wideAlpha = [...wide.getImageData(0, 0, 7, 1).data].filter((_value, index) => index % 4 === 3);
        const path = new OffscreenCanvas(2, 1).getContext("2d");
        path.beginPath();
        path.rect(1, 0, 1, 1);
        await host.renderClientBackground(path, path, 1, 1, -1);
        path.fillStyle = "lime";
        path.fill();
        const retainedPath = [...path.getImageData(1, 0, 1, 1).data];
        return { during, duringWidth, cancelled, after, resizedWidth, late, move, x, imageX, wideAlpha, retainedPath };
      } finally {
        imageRelease();
        OffscreenCanvas.prototype.convertToBlob = originalBlob;
      }
    } finally {
      release();
      globalThis.createImageBitmap = original;
      host.dispose();
    }
  });
  assert.deepEqual(pendingFrame, { during: [0, 0, 255, 255], duringWidth: 1, cancelled: "AbortError", after: [0, 0, 255, 255], resizedWidth: 2, late: [0, 0, 255, 255], move: 1, x: 3, imageX: 3, wideAlpha: [0, 255, 255, 255, 255, 0, 0], retainedPath: [0, 255, 0, 255] });

  const failedFrame = await page.evaluate(async () => {
    const image = new OffscreenCanvas(1, 1);
    const imageContext = image.getContext("2d");
    imageContext.fillStyle = "red";
    imageContext.fillRect(0, 0, 1, 1);
    const files = new Map([
      ["resources/a.csv", new TextEncoder().encode("red,red.png\n")],
      ["resources/red.png", new Uint8Array(await (await image.convertToBlob()).arrayBuffer())],
    ]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "failed-frame", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; }, async writeFile() {}, async deleteFile() {} };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const container = document.createElement("div");
    container.style.cssText = "position:relative;width:10px;height:10px";
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    const consoleElement = document.createElement("div");
    consoleElement.style.cssText = "width:10px;height:10px";
    container.append(back, front, consoleElement);
    document.body.append(container);
    const renderer = new BreraProjectTest.ClientBackgroundRenderer(back, front, consoleElement, host);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const pixel = () => [...back.getContext("2d").getImageData(0, 9, 1, 1).data];
    const wait = async (predicate) => {
      for (let n = 0; n < 200; n += 1) {
        if (predicate()) return;
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      throw new Error("background render timed out");
    };
    const original = globalThis.createImageBitmap;
    let decodes = 0;
    try {
      await host.graphics("cbgSetSprite", [string("red"), int(0), int(0), int(1)]);
      await wait(() => pixel()[0] === 255);
      const before = pixel();
      globalThis.createImageBitmap = async (...args) => {
        decodes += 1;
        if (decodes === 1) throw new Error("temporary decode failure");
        return original(...args);
      };
      await host.graphics("cbgClear", []);
      await host.graphics("cbgSetSprite", [string("red"), int(0), int(0), int(1)]);
      await wait(() => decodes === 1);
      await new Promise((resolve) => setTimeout(resolve, 100));
      const after = pixel();
      const noAutomaticRetry = decodes === 1;
      renderer.invalidate();
      await wait(() => decodes >= 2);
      await new Promise((resolve) => setTimeout(resolve, 50));
      return { before, after, retry: pixel(), noAutomaticRetry };
    } finally {
      globalThis.createImageBitmap = original;
      renderer.dispose();
      host.dispose();
      container.remove();
    }
  });
  assert.deepEqual(failedFrame, { before: [255, 0, 0, 255], after: [255, 0, 0, 255], retry: [255, 0, 0, 255], noAutomaticRetry: true });

  const stagedGraphics = await page.evaluate(async () => {
    const sourceImage = new OffscreenCanvas(600, 600);
    const sourceContext = sourceImage.getContext("2d");
    sourceContext.fillStyle = "red";
    sourceContext.fillRect(0, 0, 600, 600);
    const files = new Map([["resources/a.csv", new TextEncoder().encode("STATIC,static.png\n")], ["resources/static.png", new Uint8Array(await (await sourceImage.convertToBlob()).arrayBuffer())]]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "staged-graphics", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; } };
    const host = new BreraProjectTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const matrix = Array(25).fill(0);
    for (const index of [0, 6, 12, 18, 24]) matrix[index] = 256;
    matrix[0] = 128;
    try {
      for (const id of [1, 2, 3]) await host.graphics("create", [int(id), int(600), int(600)]);
      await host.graphics("clear", [int(1), int(0xff000000)]);
      await host.graphics("clear", [int(2), int(0xffff0000)]);
      await host.graphics("clear", [int(3), int(0xff0000ff)]);
      const args = [1, 2, 0, 0, 600, 600, 0, 0, 600, 600, ...matrix].map(int);
      const controller = new AbortController();
      setTimeout(() => controller.abort(), 0);
      const cancelled = await host.graphics("drawGraphics", args, controller.signal).then(() => "", (error) => error.name);
      const afterAbort = await host.graphics("getColor", [int(1), int(0), int(0)]);
      const pending = host.graphics("drawGraphicsMasked", [int(1), int(2), int(3), int(0), int(0)]);
      await host.graphics("clear", [int(1), int(0xff00ff00)]);
      const stale = await pending;
      const afterConflict = await host.graphics("getColor", [int(1), int(0), int(0)]);
      const completed = await host.graphics("drawGraphics", args);
      const transformed = await host.graphics("getColor", [int(1), int(0), int(0)]);
      const str = (value) => ({ type: "string", value });
      await host.graphics("spriteCreate", [str("large"), int(2)]);
      const spriteArgs = [int(1), str("large"), int(0), int(0), int(600), int(600), ...matrix.map(int)];
      const pendingSprite = host.graphics("drawSprite", spriteArgs);
      await host.graphics("clear", [int(2), int(0xff0000ff)]);
      const staleSprite = await pendingSprite;
      const afterSpriteConflict = await host.graphics("getColor", [int(1), int(0), int(0)]);
      await host.graphics("clear", [int(2), int(0xffff0000)]);
      const spriteController = new AbortController();
      setTimeout(() => spriteController.abort(), 0);
      const cancelledSprite = await host.graphics("drawSprite", spriteArgs, spriteController.signal).then(() => "", (error) => error.name);
      const afterSpriteAbort = await host.graphics("getColor", [int(1), int(0), int(0)]);
      const completedSprite = await host.graphics("drawSprite", spriteArgs);
      const transformedSprite = await host.graphics("getColor", [int(1), int(0), int(0)]);
      await host.graphics("clear", [int(1), int(0xff000000)]);
      const staticArgs = [int(1), str("static"), int(0), int(0), int(600), int(600), ...matrix.map(int)];
      const completedStatic = await host.graphics("drawSprite", staticArgs);
      const transformedStatic = await host.graphics("getColor", [int(1), int(0), int(0)]);
      for (const id of [4, 5, 6]) await host.graphics("create", [int(id), int(2), int(2)]);
      await host.graphics("clear", [int(4), int(0x80336699)]);
      const identity = [...matrix];
      identity[0] = 256;
      const draw = [4, 0, 0, 2, 2, 0, 0, 2, 2];
      await host.graphics("drawGraphics", [5, ...draw].map(int));
      await host.graphics("drawGraphics", [6, ...draw, ...identity].map(int));
      const plainAlpha = await host.graphics("getColor", [int(5), int(0), int(0)]);
      const identityAlpha = await host.graphics("getColor", [int(6), int(0), int(0)]);
      return { cancelled, afterAbort, stale, afterConflict, completed, transformed, staleSprite, afterSpriteConflict, cancelledSprite, afterSpriteAbort, completedSprite, transformedSprite, completedStatic, transformedStatic, plainAlpha, identityAlpha };
    } finally { host.dispose(); }
  });
  assert.equal(stagedGraphics.plainAlpha, stagedGraphics.identityAlpha);
  assert.deepEqual({ ...stagedGraphics, plainAlpha: 0, identityAlpha: 0 }, { cancelled: "AbortError", afterAbort: 0xff000000, stale: 0, afterConflict: 0xff00ff00, completed: 1, transformed: 0xff800000, staleSprite: 0, afterSpriteConflict: 0xff800000, cancelledSprite: "AbortError", afterSpriteAbort: 0xff800000, completedSprite: 1, transformedSprite: 0xff800000, completedStatic: 1, transformedStatic: 0xff800000, plainAlpha: 0, identityAlpha: 0 });
} finally {
  await browser.close();
}

console.log("graphics browser ok");
