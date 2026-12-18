import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/project-host-sprite-browser.js";
await build({
  stdin: {
    contents: 'export { ProjectHost } from "./web/runtime/project.ts"; export { currentFrame, nextFrameDelay } from "./web/runtime/project-sprite.ts";',
    resolveDir: process.cwd(),
    sourcefile: "sprite-resource-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraSpriteTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html><title>sprite resource test</title>");
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(async () => {
    const originalPerformance = globalThis.performance;
    let now = 1000;
    Object.defineProperty(globalThis, "performance", {
      configurable: true,
      value: { now: () => now },
    });
    try {
      const frames = [{ id: "first", delay: 100 }, { id: "second", delay: 100 }];
      const sprite = { frames, animationStart: 1000 };
      const frameAt = (elapsed) => {
        now = 1000 + elapsed;
        return [
          BreraSpriteTest.currentFrame(sprite)?.id ?? null,
          BreraSpriteTest.nextFrameDelay(sprite),
        ];
      };
      const boundarySamples = [
        frameAt(99.999),
        frameAt(100),
        frameAt(100.001),
        frameAt(199.999),
        frameAt(200),
      ];
      if (JSON.stringify(boundarySamples) !== JSON.stringify([
        ["first", 1],
        ["second", 100],
        ["second", 100],
        ["second", 1],
        ["first", 100],
      ])) {
        throw new Error(`sprite frame boundary mismatch: ${JSON.stringify(boundarySamples)}`);
      }
    } finally {
      Object.defineProperty(globalThis, "performance", {
        configurable: true,
        value: originalPerformance,
      });
    }
    const makePng = async (width, height, draw) => {
      const canvas = new OffscreenCanvas(width, height);
      const context = canvas.getContext("2d");
      draw(context);
      return new Uint8Array(
        await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer(),
      );
    };
    const colors = await makePng(2, 2, (context) => {
      context.fillStyle = "#ff0000";
      context.fillRect(0, 0, 1, 1);
      context.fillStyle = "#00ff00";
      context.fillRect(1, 0, 1, 1);
      context.fillStyle = "#0000ff";
      context.fillRect(0, 1, 1, 1);
      context.fillStyle = "#ffff00";
      context.fillRect(1, 1, 1, 1);
    });
    const wide = await makePng(4140, 1, (context) => {
      context.fillStyle = "#abcdef";
      context.fillRect(4139, 0, 1, 1);
    });
    const invalidSource = new Uint8Array(24);
    invalidSource.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    const invalidSourceView = new DataView(invalidSource.buffer);
    invalidSourceView.setUint32(16, 8193);
    invalidSourceView.setUint32(20, 1);
    const corrupt = new Uint8Array(24);
    corrupt.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    const corruptView = new DataView(corrupt.buffer);
    corruptView.setUint32(16, 2);
    corruptView.setUint32(20, 2);
    const csv = new TextEncoder().encode([
      "Partial,colors.png,-1,-1,4,4,0,0",
      "PartialNumeric,colors.png,0,0,1,1,0,0,1000,4foo,1",
      "RightBottom,colors.png,1,1,3,3,0,0",
      "Negative,colors.png,-1,0,3,2,0,0",
      "Wide,wide.png,4139,0,1,1,0,0",
      "Transparent,empty.png,-1,-1,4,4",
      "Anim,ANIME,4,4",
      "Anim,colors.png,-1,-1,4,4,0,0,100",
      "AnimClipped,ANIME,4,4",
      "AnimClipped,colors.png,0,0,2,2,-1,0,125",
      "AnimEmpty,ANIME,4,4",
      "AnimEmpty,colors.png,0,0,1,1,5,0,250",
      "CrossFile,ANIME,4,4",
      "CrossFile,colors.png,0,0,1,1,0,0,80",
      "Separated,ANIME,4,4",
      "Intervening,colors.png",
      "Separated,colors.png,0,0,1,1,0,0,90",
      "Context,ANIME,4,4",
      "Context,colors.png,0,0,1,1,0,0,80",
      "Other,colors.png,0,0,0,1",
      "BrokenIntervening,corrupt.png",
      "Context,colors.png,1,0,1,1,0,0,90",
      "Outside,colors.png,2,0,1,1",
      "Zero,colors.png,0,0,0,1",
      "NegativeSize,colors.png,0,0,-1,1",
      "OversizedCrop,colors.png,0,0,4097,1",
      "OversizedSource,oversized.png",
      "Corrupt,corrupt.png",
      "",
    ].join("\n"));
    const nestedCsv = new TextEncoder().encode([
      "EscapesProjectRoot,../../../outside.png",
      "NestedValid,../colors.png",
      "CrossFile,../colors.png",
    ].join("\n"));
    const files = new Map([
      ["resources/sprites.csv", csv],
      ["resources/ui/sprites.csv", nestedCsv],
      ["resources/colors.png", colors],
      ["resources/empty.png", await makePng(2, 2, () => {})],
      ["resources/wide.png", wide],
      ["resources/oversized.png", invalidSource],
      ["resources/corrupt.png", corrupt],
    ]);
    const budgetCsv = new TextEncoder().encode([
      ...Array.from({ length: 128 }, (_value, index) =>
        `Budget${index},colors.png,0,0,1,1`,
      ),
      "Recovery,colors.png,0,0,1,1",
      "",
    ].join("\n"));
    files.set("resources/budget.csv", budgetCsv);
    const provider = {
      kind: "http",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "sprite-resource-browser",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          const entries = new Set();
          for (const value of files.keys()) {
            const parts = value.split("/");
            if (parts.length === 2) entries.add(value);
            else if (parts.length > 2) entries.add(parts.slice(0, 2).join("/"));
          }
          return [...entries].map((value) => ({
            path: value,
            directory: value === "resources/ui",
          }));
        }
        if (path === "resources/ui") {
          return [...files.keys()]
            .filter((value) => value.startsWith("resources/ui/"))
            .map((value) => ({ path: value, directory: false }));
        }
        return [];
      },
      async readFile(path) {
        return files.get(path) ?? null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const host = new BreraSpriteTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const readPixels = async (image) => {
      const response = await fetch(image.url);
      const bitmap = await createImageBitmap(await response.blob());
      try {
        const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
        const context = canvas.getContext("2d", { willReadFrequently: true });
        context.drawImage(bitmap, 0, 0);
        return {
          width: bitmap.width,
          height: bitmap.height,
          pixels: [...context.getImageData(0, 0, bitmap.width, bitmap.height).data],
        };
      } finally {
        bitmap.close();
      }
    };
    const partial = await host.spriteImage("partial");
    const partialNumeric = await host.spriteImage("partialnumeric");
    const rightBottom = await host.spriteImage("rightbottom");
    const negative = await host.spriteImage("negative");
    const anime = await host.spriteImage("anim");
    const wideImage = await host.spriteImage("wide");
    const partialPixels = await readPixels(partial);
    const rightBottomPixels = await readPixels(rightBottom);
    const negativePixels = await readPixels(negative);
    const animePixels = await readPixels(anime.frames[0]);
    const clipped = await host.spriteImage("animclipped");
    const clippedPixels = await readPixels(clipped.frames[0]);
    const empty = await host.spriteImage("animempty");
    const crossFile = await host.spriteImage("crossfile");
    const separated = await host.spriteImage("separated");
    const context = await host.spriteImage("context");
    const widePixels = await readPixels(wideImage);

    await host.graphics("create", [int(1), int(8), int(8)]);
    await host.graphics("drawSprite", [int(1), string("partial"), int(2), int(2)]);
    await host.graphics("create", [int(2), int(8), int(8)]);
    await host.graphics("drawSprite", [int(2), string("anim"), int(2), int(2)]);
    await host.graphics("create", [int(3), int(4), int(4)]);
    const matrix = Array(25).fill(0);
    for (const index of [0, 6, 12, 18, 24]) matrix[index] = 256;
    matrix[23] = 256;
    await host.graphics("drawSprite", [int(3), string("partial"), int(0), int(0), int(4), int(4), ...matrix.map(int)]);
    await host.graphics("create", [int(4), int(4), int(4)]);
    await host.graphics("drawSprite", [int(4), string("transparent"), int(0), int(0), int(4), int(4), ...matrix.map(int)]);
    const drawnPixels = {
      staticTransparent: await host.graphics("getColor", [int(1), int(2), int(2)]),
      staticRed: await host.graphics("getColor", [int(1), int(3), int(3)]),
      animeTransparent: await host.graphics("getColor", [int(2), int(2), int(2)]),
      animeRed: await host.graphics("getColor", [int(2), int(3), int(3)]),
      matrixOutside: await host.graphics("getColor", [int(3), int(0), int(0)]),
      matrixInside: await host.graphics("getColor", [int(3), int(1), int(1)]),
      matrixTransparentOutside: await host.graphics("getColor", [int(4), int(0), int(0)]),
      matrixTransparentInside: await host.graphics("getColor", [int(4), int(1), int(1)]),
    };
    const colorsAtLogicalCoordinates = [
      await host.graphics("spriteGetColor", [string("partial"), int(0), int(0)]),
      await host.graphics("spriteGetColor", [string("partial"), int(1), int(1)]),
      await host.graphics("spriteGetColor", [string("partial"), int(2), int(2)]),
      await host.graphics("spriteGetColor", [string("rightbottom"), int(0), int(0)]),
      await host.graphics("spriteGetColor", [string("wide"), int(0), int(0)]),
    ];
    const accepted = {
      partial: await host.spriteCreated("partial"),
      rightBottom: await host.spriteCreated("rightbottom"),
      negative: await host.spriteCreated("negative"),
      wide: await host.spriteCreated("wide"),
      anime: await host.spriteCreated("anim"),
      clipped: await host.spriteCreated("animclipped"),
      empty: await host.spriteCreated("animempty"),
      crossFile: await host.spriteCreated("crossfile"),
      separated: await host.spriteCreated("separated"),
      context: await host.spriteCreated("context"),
      nested: await host.spriteCreated("nestedvalid"),
      escapesProjectRoot: await host.spriteCreated("escapesprojectroot"),
    };
    const rejected = {
      outside: await host.spriteCreated("outside"),
      zero: await host.spriteCreated("zero"),
      negativeSize: await host.spriteCreated("negativesize"),
      oversizedCrop: await host.spriteCreated("oversizedcrop"),
      oversizedSource: await host.spriteCreated("oversizedsource"),
      corrupt: await host.spriteCreated("corrupt"),
    };
    const corruptImage = (await host.spriteImage("corrupt")) === null;
    const budgetHost = new BreraSpriteTest.ProjectHost(provider, () => true);
    for (let index = 0; index < 128; index += 1) {
      if (!(await budgetHost.spriteImage(`budget${index}`))) {
        throw new Error(`budget sprite ${index} did not load`);
      }
    }
    for (let index = 0; index < 128; index += 1) {
      const disposed = await budgetHost.graphics("spriteDispose", [string(`budget${index}`)]);
      if (disposed !== 1) throw new Error(`budget sprite ${index} did not dispose`);
    }
    const recovered = await budgetHost.spriteImage("recovery");
    budgetHost.dispose();
    const disposedStaticHost = new BreraSpriteTest.ProjectHost(provider, () => true);
    if (!(await disposedStaticHost.spriteCreated("partial"))) {
      throw new Error("static sprite did not load for disposal count");
    }
    await disposedStaticHost.graphics("create", [int(1), int(1), int(1)]);
    await disposedStaticHost.graphics("spriteCreate", [string("DYNAMIC"), int(1)]);
    const disposedStatic = await disposedStaticHost.graphics("spriteDispose", [string("partial")]);
    const disposedAll = await disposedStaticHost.graphics("spriteDisposeAll", [int(0)]);
    const restoredStatic = await disposedStaticHost.spriteCreated("partial");
    const removedDynamic = await disposedStaticHost.spriteCreated("DYNAMIC");
    disposedStaticHost.dispose();
    const includeStaticHost = new BreraSpriteTest.ProjectHost(provider, () => true);
    await includeStaticHost.spriteCreated("partial");
    await includeStaticHost.graphics("create", [int(1), int(1), int(1)]);
    await includeStaticHost.graphics("spriteCreate", [string("DYNAMIC"), int(1)]);
    const expectedStaticCount = new Set([
      ...Object.entries(accepted)
        .filter(([, created]) => created)
        .map(([name]) => name),
      "partialnumeric",
      "transparent",
      "intervening",
      ...new TextDecoder()
        .decode(budgetCsv)
        .trim()
        .split("\n")
        .map((line) => line.split(",", 1)[0]),
    ]).size;
    const includeStatic = await includeStaticHost.graphics("spriteDisposeAll", [int(1)]);
    const includeStaticAlive = await includeStaticHost.spriteCreated("partial");
    const includeDynamicAlive = await includeStaticHost.spriteCreated("DYNAMIC");
    includeStaticHost.dispose();
    host.dispose();
    return {
      accepted,
      rejected,
      corruptImage,
      partial: {
        width: partial.width,
        height: partial.height,
        pixels: partialPixels.pixels,
      },
      partialNumeric: {
        width: partialNumeric.width,
        height: partialNumeric.height,
      },
      recovered: recovered !== null,
      rightBottom: {
        width: rightBottom.width,
        height: rightBottom.height,
        pixels: rightBottomPixels.pixels,
      },
      negative: {
        width: negative.width,
        height: negative.height,
        pixels: negativePixels.pixels,
      },
      anime: {
        width: anime.width,
        height: anime.height,
        frameWidth: anime.frames[0].width,
        frameHeight: anime.frames[0].height,
        pixels: animePixels.pixels,
      },
      clipped: {
        width: clipped.width,
        height: clipped.height,
        frameWidth: clipped.frames[0].width,
        frameHeight: clipped.frames[0].height,
        frameX: clipped.frames[0].x,
        frameY: clipped.frames[0].y,
        delay: clipped.frames[0].delay,
        pixels: clippedPixels.pixels,
      },
      empty: {
        width: empty.frames[0].width,
        height: empty.frames[0].height,
        delay: empty.frames[0].delay,
        url: empty.frames[0].url,
      },
      crossFile: {
        frameCount: crossFile.frames.length,
        delay: crossFile.frames[0].delay,
      },
      separated: separated === null,
      context: {
        frameCount: context.frames.length,
        delays: context.frames.map(({ delay }) => delay),
      },
      wide: {
        width: wideImage.width,
        height: wideImage.height,
        pixels: widePixels.pixels,
      },
      colorsAtLogicalCoordinates,
      drawnPixels,
      disposedSprites: {
        disposedStatic,
        disposedAll,
        restoredStatic,
        removedDynamic,
        includeStatic,
        expectedIncludeStatic: expectedStaticCount + 1,
        includeStaticAlive,
        includeDynamicAlive,
      },
    };
  });
  const transparent = [0, 0, 0, 0];
  const red = [255, 0, 0, 255];
  const green = [0, 255, 0, 255];
  const blue = [0, 0, 255, 255];
  const yellow = [255, 255, 0, 255];
  assert.deepEqual(result.accepted, {
    partial: true,
    rightBottom: true,
    negative: true,
    wide: true,
    anime: true,
    clipped: true,
    empty: true,
    crossFile: true,
    separated: true,
    context: true,
    nested: true,
    escapesProjectRoot: false,
  });
  assert.deepEqual(result.rejected, {
    outside: false,
    zero: false,
    negativeSize: false,
    oversizedCrop: false,
    oversizedSource: false,
    corrupt: false,
  });
  assert.equal(result.corruptImage, true);
  assert.deepEqual(result.partial, {
    width: 4,
    height: 4,
    pixels: [
      ...transparent, ...transparent, ...transparent, ...transparent,
      ...transparent, ...red, ...green, ...transparent,
      ...transparent, ...blue, ...yellow, ...transparent,
      ...transparent, ...transparent, ...transparent, ...transparent,
    ],
  });
  assert.deepEqual(result.partialNumeric, { width: 1, height: 1 });
  assert.equal(result.recovered, true);
  assert.deepEqual(result.rightBottom, {
    width: 3,
    height: 3,
    pixels: [...yellow, ...transparent, ...transparent, ...transparent, ...transparent, ...transparent, ...transparent, ...transparent, ...transparent],
  });
  assert.deepEqual(result.negative, {
    width: 3,
    height: 2,
    pixels: [...transparent, ...red, ...green, ...transparent, ...blue, ...yellow],
  });
  assert.deepEqual(result.anime, {
    width: 4,
    height: 4,
    frameWidth: 4,
    frameHeight: 4,
    pixels: [
      ...transparent, ...transparent, ...transparent, ...transparent,
      ...transparent, ...red, ...green, ...transparent,
      ...transparent, ...blue, ...yellow, ...transparent,
      ...transparent, ...transparent, ...transparent, ...transparent,
    ],
  });
  assert.deepEqual(result.clipped, {
    width: 4,
    height: 4,
    frameWidth: 1,
    frameHeight: 2,
    frameX: 0,
    frameY: 0,
    delay: 125,
    pixels: [...red, ...blue],
  });
  assert.deepEqual(result.empty, {
    width: 0,
    height: 0,
    delay: 250,
    url: "",
  });
  assert.deepEqual(result.crossFile, { frameCount: 1, delay: 80 });
  assert.equal(result.separated, true);
  assert.deepEqual(result.context, { frameCount: 2, delays: [80, 90] });
  assert.deepEqual(result.wide, {
    width: 1,
    height: 1,
    pixels: [171, 205, 239, 255],
  });
  assert.deepEqual(result.colorsAtLogicalCoordinates, [
    0x00ffffff,
    0xffff0000,
    0xffffff00,
    0xffffff00,
    0xffabcdef,
  ]);
  assert.deepEqual(result.drawnPixels, {
    staticTransparent: 0,
    staticRed: 0xffff0000,
    animeTransparent: 0,
    animeRed: 0xffff0000,
    matrixOutside: 0,
    matrixInside: 0xffff0000,
    matrixTransparentOutside: 0,
    matrixTransparentInside: 0xff000000,
  });
  assert.deepEqual(result.disposedSprites, {
    disposedStatic: 1,
    disposedAll: 0,
    restoredStatic: true,
    removedDynamic: false,
    includeStatic: result.disposedSprites.expectedIncludeStatic,
    expectedIncludeStatic: result.disposedSprites.expectedIncludeStatic,
    includeStaticAlive: false,
    includeDynamicAlive: false,
  });
  const animeSizes = await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(1, 1);
    canvas.getContext("2d").fillRect(0, 0, 1, 1);
    const png = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    const files = new Map([
      ["resources/a.csv", new TextEncoder().encode("bad,ANIME,2oops,1\nbad,pixel.png,0,0,1,1,0,0,100\ngood,ANIME,2,1\ngood,pixel.png,0,0,1,1,0,0,100\n")],
      ["resources/pixel.png", png],
    ]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "anime-sizes", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; }, async writeFile() {}, async deleteFile() {} };
    const host = new BreraSpriteTest.ProjectHost(provider, () => true);
    const bad = await host.spriteImage("bad");
    const good = await host.spriteImage("good");
    const result = { badWidth: await host.spriteState("bad", "width"), badFrames: bad?.frames?.length ?? null, goodWidth: await host.spriteState("good", "width"), goodFrames: good?.frames?.length ?? null };
    host.dispose();
    return result;
  });
  assert.deepEqual(animeSizes, { badWidth: 1, badFrames: null, goodWidth: 2, goodFrames: 1 });

  const boundaries = await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(1, 1);
    canvas.getContext("2d").fillRect(0, 0, 1, 1);
    const png = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    const lines = Array.from({ length: 20 }, (_value, index) => [`A${index},ANIME,1,1`, `A${index},atlas.png,0,0,1,1,0,0,100`, `S${index},atlas.png`]).flat();
    lines.push("target,atlas.png");
    const files = new Map([["resources/a.csv", new TextEncoder().encode(lines.join("\n"))], ["resources/atlas.png", png]]);
    let reads = 0;
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "anime-boundaries", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { if (path === "resources/atlas.png") reads += 1; return files.get(path) ?? null; } };
    const host = new BreraSpriteTest.ProjectHost(provider, () => true);
    try { return [await host.spriteCreated("target"), reads]; } finally { host.dispose(); }
  });
  assert.deepEqual(boundaries, [true, 1]);

  const lateFrame = await page.evaluate(async () => {
    const png = async (color) => {
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      return new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    };
    const files = new Map([["resources/a.csv", new TextEncoder().encode("A,ANIME,1,1\nA,red.png,0,0,1,1,0,0,100\nA,blue.png,0,0,1,1,0,0,100\n")], ["resources/red.png", await png("red")], ["resources/blue.png", await png("blue")]]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "late-frame", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; } };
    const host = new BreraSpriteTest.ProjectHost(provider, () => true);
    const num = (value) => ({ type: "int", value });
    const str = (value) => ({ type: "string", value });
    await host.graphics("cbgSetSprite", [str("A"), num(0), num(0), num(1)]);
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    back.width = front.width = back.height = front.height = 1;
    const oldPerformance = globalThis.performance;
    const oldBitmap = globalThis.createImageBitmap;
    let now = 1000;
    let release;
    let entered;
    const gate = new Promise((resolve) => { release = resolve; });
    const started = new Promise((resolve) => { entered = resolve; });
    let first = true;
    Object.defineProperty(globalThis, "performance", { configurable: true, value: { now: () => now } });
    globalThis.createImageBitmap = async (...args) => {
      if (first) { first = false; entered(); await gate; }
      return oldBitmap(...args);
    };
    try {
      const pending = host.renderClientBackground(back.getContext("2d"), front.getContext("2d"), 1, 1, -1);
      await started;
      now = 1150;
      release();
      const delay = await pending;
      return { delay, pixel: [...back.getContext("2d").getImageData(0, 0, 1, 1).data] };
    } finally {
      Object.defineProperty(globalThis, "performance", { configurable: true, value: oldPerformance });
      globalThis.createImageBitmap = oldBitmap;
      host.dispose();
    }
  });
  assert.deepEqual(lateFrame, { delay: 50, pixel: [0, 0, 255, 255] });

  const busyFrames = await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(1, 1);
    canvas.getContext("2d").fillRect(0, 0, 1, 1);
    const png = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    const lines = ["A,ANIME,1,1", ...Array.from({ length: 40 }, (_value, index) => `A,${index}.png,0,0,1,1,0,0,100`)];
    const files = new Map([["resources/a.csv", new TextEncoder().encode(lines.join("\n"))], ...Array.from({ length: 40 }, (_value, index) => [`resources/${index}.png`, png])]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "busy-frames", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; } };
    const host = new BreraSpriteTest.ProjectHost(provider, () => true);
    const num = (value) => ({ type: "int", value });
    const str = (value) => ({ type: "string", value });
    await host.graphics("cbgSetSprite", [str("A"), num(0), num(0), num(1)]);
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    back.width = front.width = back.height = front.height = 1;
    const context = back.getContext("2d");
    context.fillStyle = "lime";
    context.fillRect(0, 0, 1, 1);
    const oldPerformance = globalThis.performance;
    const oldBitmap = globalThis.createImageBitmap;
    let now = 1000;
    let decodes = 0;
    Object.defineProperty(globalThis, "performance", { configurable: true, value: { now: () => now } });
    globalThis.createImageBitmap = async (...args) => { decodes += 1; now += 100; return oldBitmap(...args); };
    try {
      const delays = [];
      for (let index = 0; index < 12; index += 1) delays.push(await host.renderClientBackground(context, front.getContext("2d"), 1, 1, -1));
      return { delays, decodes, pixel: [...context.getImageData(0, 0, 1, 1).data] };
    } finally {
      Object.defineProperty(globalThis, "performance", { configurable: true, value: oldPerformance });
      globalThis.createImageBitmap = oldBitmap;
      host.dispose();
    }
  });
  assert.deepEqual(busyFrames, { delays: Array(12).fill(1), decodes: 48, pixel: [0, 0, 0, 255] });

  const lateDraw = await page.evaluate(async () => {
    const png = async (color) => {
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      return new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    };
    const files = new Map([["resources/a.csv", new TextEncoder().encode("A,ANIME,1,1\nA,red.png,0,0,1,1,0,0,100\nA,blue.png,0,0,1,1,0,0,100\n")], ["resources/red.png", await png("red")], ["resources/blue.png", await png("blue")]]);
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "late-draw", writable: false, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; } };
    const host = new BreraSpriteTest.ProjectHost(provider, () => true);
    const num = (value) => ({ type: "int", value });
    const str = (value) => ({ type: "string", value });
    await host.graphics("cbgSetSprite", [str("A"), num(0), num(0), num(1)]);
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    back.width = front.width = back.height = front.height = 1;
    const context = back.getContext("2d");
    const oldPerformance = globalThis.performance;
    const oldDraw = OffscreenCanvasRenderingContext2D.prototype.drawImage;
    let now = 1000;
    let first = true;
    Object.defineProperty(globalThis, "performance", { configurable: true, value: { now: () => now } });
    OffscreenCanvasRenderingContext2D.prototype.drawImage = function (...args) {
      const result = oldDraw.apply(this, args);
      if (first && args[0] instanceof ImageBitmap) { first = false; now = 1150; }
      return result;
    };
    try {
      const delay = await host.renderClientBackground(context, front.getContext("2d"), 1, 1, -1);
      const late = [...context.getImageData(0, 0, 1, 1).data];
      const nextDelay = await host.renderClientBackground(context, front.getContext("2d"), 1, 1, -1);
      const current = [...context.getImageData(0, 0, 1, 1).data];
      const planesHost = new BreraSpriteTest.ProjectHost(provider, () => true);
      try {
        await planesHost.graphics("cbgSetSprite", [str("A"), num(0), num(0), num(1)]);
        now = 1000;
        first = true;
        let plane;
        const renderPlane = () => planesHost.renderClientBackgroundPlanes([0], 1, -1, () => true, new AbortController().signal, { width: 1, height: 1, scale: 1 }, 0, (layers) => { plane = [...layers[0].canvas.getContext("2d").getImageData(0, 0, 1, 1).data]; });
        const planeDelay = await renderPlane();
        const latePlane = plane;
        const planeNextDelay = await renderPlane();
        return { delay, late, nextDelay, current, planeDelay, latePlane, planeNextDelay, currentPlane: plane };
      } finally { planesHost.dispose(); }
    } finally {
      Object.defineProperty(globalThis, "performance", { configurable: true, value: oldPerformance });
      OffscreenCanvasRenderingContext2D.prototype.drawImage = oldDraw;
      host.dispose();
    }
  });
  assert.deepEqual(lateDraw, { delay: 1, late: [255, 0, 0, 255], nextDelay: 50, current: [0, 0, 255, 255], planeDelay: 1, latePlane: [255, 0, 0, 255], planeNextDelay: 50, currentPlane: [0, 0, 255, 255] });

  const lateDynamicDraw = await page.evaluate(async () => {
    const provider = { kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "late-dynamic-draw", writable: false, async list() { return []; }, async readFile() { return null; } };
    const host = new BreraSpriteTest.ProjectHost(provider, () => true);
    const num = (value) => ({ type: "int", value });
    const str = (value) => ({ type: "string", value });
    for (const [id, color] of [[1, 0xffff0000], [2, 0xff0000ff]]) {
      await host.graphics("create", [num(id), num(1), num(1)]);
      await host.graphics("setColor", [num(id), num(color), num(0), num(0)]);
    }
    await host.graphics("spriteAnimeCreate", [str("A"), num(1), num(1)]);
    for (const id of [1, 2]) await host.graphics("spriteAnimeAddFrame", [str("A"), num(id), num(0), num(0), num(1), num(1), num(0), num(0), num(100)]);
    await host.graphics("cbgSetSprite", [str("A"), num(0), num(0), num(1)]);
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    back.width = front.width = back.height = front.height = 1;
    const context = back.getContext("2d");
    const oldPerformance = globalThis.performance;
    const oldDraw = OffscreenCanvasRenderingContext2D.prototype.drawImage;
    let now = 1000;
    let first = true;
    Object.defineProperty(globalThis, "performance", { configurable: true, value: { now: () => now } });
    OffscreenCanvasRenderingContext2D.prototype.drawImage = function (...args) {
      const result = oldDraw.apply(this, args);
      if (first && args[0] instanceof OffscreenCanvas) { first = false; now = 1150; }
      return result;
    };
    try {
      const delay = await host.renderClientBackground(context, front.getContext("2d"), 1, 1, -1);
      const late = [...context.getImageData(0, 0, 1, 1).data];
      const nextDelay = await host.renderClientBackground(context, front.getContext("2d"), 1, 1, -1);
      const current = [...context.getImageData(0, 0, 1, 1).data];
      return { delay, late, nextDelay, current };
    } finally {
      Object.defineProperty(globalThis, "performance", { configurable: true, value: oldPerformance });
      OffscreenCanvasRenderingContext2D.prototype.drawImage = oldDraw;
      host.dispose();
    }
  });
  assert.deepEqual(lateDynamicDraw, { delay: 1, late: [255, 0, 0, 255], nextDelay: 50, current: [0, 0, 255, 255] });
} finally {
  await browser.close();
}
console.log("sprite resources browser ok");
