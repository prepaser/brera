import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents: 'export { ProjectHost } from "./web/runtime/project.ts"; export { sampleImageColor, decodeImageColors } from "./web/runtime/project-image-map.ts"; export { ImageMapCache } from "./web/runtime/project-image-map-cache.ts"; export { ConsoleRenderer } from "./web/runtime/console-renderer.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "iife",
  globalName: "BreraImageMapTest",
  platform: "browser",
  write: false,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html><title>image map test</title>");
  await page.addScriptTag({ content: bundle });
  const result = await page.evaluate(async () => {
    const decode = (value) => Uint8Array.from(atob(value), (char) => char.charCodeAt(0));
    const rgba = decode("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAG0lEQVR4nGNYtfsMg6CS8X8GEQ2bhv////8HAEEyCIv96tmwAAAAAElFTkSuQmCC");
    const palette = decode("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACAQMAAABIeJ9nAAAABlBMVEWqu8wRIjND6g2NAAAAAnRSTlMA/1uRIrUAAAAMSURBVHicY3BgcgAAAQgAgxiGi84AAAAASUVORK5CYII=");
    const gray = decode("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAAAAABX3VL4AAAADklEQVR4nGNgCGVY9R8AA60B/2f7ygkAAAAASUVORK5CYII=");
    const filters = decode("iVBORw0KGgoAAAANSUhEUgAAAAQAAAAFCAIAAADtz9qMAAAAKElEQVR4nGNg4BZT1DF38o1IzqtkFJRRV4QBJkEkwKykoSsJAyzIMgAedwdOEsjqHwAAAABJRU5ErkJggg==");
    const sixteenBit = decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABEAYAAABPhRjKAAAAEUlEQVR4nGNYffbs+/dCDAwAGGcENmC8hykAAAAASUVORK5CYII=");
    const interlaced = decode("iVBORw0KGgoAAAANSUhEUgAAAAUAAAAFCAYAAAH6aBZzAAAAPklEQVR4nB3KQRUAQAhCQc6GMAlJSEL8/e5hfIJKGqk31FEhX/Jt8sgotNS505LyG37y/3a0MILulaGEERQPj28Ms4BFMosAAAAASUVORK5CYII=");
    const bmp = decode("Qk1GAAAAAAAAADYAAAAoAAAAAgAAAAIAAAABABgAAAAAABAAAADEDgAAxA4AAAAAAAAAAAAAPCgU////AADMu6ozIhEAAA==");
    const gif = decode("R0lGODlhAQABAIEAAKq7zAAAAAAAAAAAACH5BAEAAAAALAAAAAABAAEAAAgEAAEEBAA7");
    const interlacedGif = decode("R0lGODlhIAAgAPMAAAAAAAEHDQIOGgMVJwQcNAUjQQYqTgcxWwg4aAk/dQpGggtNjwxUnA1bqQ5itg9pwyH5BAEAAAMALAAAAAAgACAAQAT/0Kj1wGFAOOzKO0OSGIPyPIyjFI1BHEWgSICTEY/QCMhG1gTDYmJADAgjxwPRYBgSAYEgMagyGAqCwGAoOAiIBSKhBDwKt4AydtgdCA6NC2BwIgTmwsAAGCoUdCQSPUECZwsOOwoXBlsvARVaDQcAFg0FCQwLGgVgCQtgMwkCe5CADmIDeQhsDVQDDQFUAgwJBEOfB7JLDgcSWQqjHQIEDSthLy4OASFLB3iqCzAhF6QMA0YtCQcjCssCaAl5A7VQD7mIDA8BCAaUAQbMeg2xlEtH8AviCjIPQboNpBmgx6ABAScO4mRhwI4CPQRnXthQYwLAAHYJChB7hogAAQAJ/xoAYCAFBbgABOA5UCUh5ToEKdXUSbnNQcYAFwooQAAAEiV1AQLoa7Eg4LMJD2bKgkWqAh5SBAbMcydGU5NYzBAgYIAJQyYcQTEGuLKhwAFQWk6oeWCDD7+KFAq6q8EtVhUFBgGEASdg6IEOAMD07OEAYtQNrELiGbGgCKq5lQogCIZhARo0t3oENetFBgYBBz6Q+dLjQDsQJSeFydTJI6uR2BhoDdqLR5gFR7TywSJG2qgBcciRkGJxZC83e+ios7gVAbsOuLERUFAL3gDi15IWedBCT0qD7TRCKrGuyZ8hlnHooIK0CbyCjdsRKKATTrEzIkbVumDZS48sSijAQ54M8ACwgmUOGJCUGDgV0EVhiUjlIGjiDHCOBaGN5AUfW7nDDlcFWdCJgmIs4Qo57DyBW1AgWbjBALoEYEwjCly3REEJ3lKANCkIsAgZGUBSSwZiCKCGLJ+A4mAC/x0wwW/wFIDBBSO0gZMaOnhRTAMfrODEjkzcAoBOOGVSx1l3LMDAdLYksIIxBbVwywgMxbDSDNxMB44xwLlJnwERAAA7");
    const getContext = OffscreenCanvas.prototype.getContext;
    OffscreenCanvas.prototype.getContext = function (type, ...args) {
      return type === "webgl" ? null : getContext.call(this, type, ...args);
    };
    try {
      const samples = await Promise.all([
        BreraImageMapTest.sampleImageColor(rgba, "rgba.png", 0, 0),
        BreraImageMapTest.sampleImageColor(rgba, "rgba.png", 1, 0),
        BreraImageMapTest.sampleImageColor(rgba, "rgba.png", 0, 1),
        BreraImageMapTest.sampleImageColor(palette, "palette.png", 0, 0),
        BreraImageMapTest.sampleImageColor(palette, "palette.png", 1, 0),
        BreraImageMapTest.sampleImageColor(gray, "gray.png", 0, 1),
        ...Array.from({ length: 5 }, (_, y) => BreraImageMapTest.sampleImageColor(filters, "filters.png", 2, y)),
        BreraImageMapTest.sampleImageColor(sixteenBit, "16bit.png", 0, 0),
        BreraImageMapTest.sampleImageColor(interlaced, "interlaced.png", 3, 4),
        BreraImageMapTest.sampleImageColor(gif, "transparent.gif", 0, 0),
        BreraImageMapTest.sampleImageColor(interlacedGif, "interlaced.gif", 25, 31),
      ]);
      const points = [
        [rgba, "rgba.png", 0, 0], [rgba, "rgba.png", 1, 0], [rgba, "rgba.png", 0, 1],
        [palette, "palette.png", 0, 0], [palette, "palette.png", 1, 0], [gray, "gray.png", 0, 1],
        ...Array.from({ length: 5 }, (_, y) => [filters, "filters.png", 2, y]),
        [sixteenBit, "16bit.png", 0, 0], [interlaced, "interlaced.png", 3, 4],
        [gif, "transparent.gif", 0, 0], [interlacedGif, "interlaced.gif", 25, 31],
      ];
      const planes = new Map();
      const decodedSamples = [];
      for (const [bytes, name, x, y] of points) {
        if (!planes.has(name)) planes.set(name, await BreraImageMapTest.decodeImageColors(bytes, name, 2048));
        const plane = planes.get(name);
        if (!plane) throw new Error(`no decoded image map: ${name}`);
        decodedSamples.push(plane.pixels[y * plane.width + x]);
      }
      const files = new Map([
        ["resources/sprites.csv", new TextEncoder().encode("map,rgba.png,0,0,2,2,0,0,1000,4,2\n")],
        ["resources/rgba.png", rgba],
      ]);
      let providerReads = 0;
      const provider = {
        kind: "http",
        capabilities: { list: true, read: true, write: false, delete: false },
        identity: "image-map-test",
        writable: false,
        async list(path) {
          if (path === "") return [{ path: "resources", directory: true }];
          if (path === "resources") return [...files.keys()].map((name) => ({ path: name, directory: false }));
          return [];
        },
        async readFile(path) { if (path === "resources/rgba.png") providerReads += 1; return files.get(path) ?? null; },
        async writeFile() {},
        async deleteFile() {},
      };
      const host = new BreraImageMapTest.ProjectHost(provider, () => true);
      const sprite = await host.spriteImage("map");
      const beforeSamples = providerReads;
      const changed = new OffscreenCanvas(2, 2);
      const changedContext = changed.getContext("2d");
      changedContext.fillStyle = "#112233";
      changedContext.fillRect(0, 0, 2, 2);
      const replacement = new Uint8Array(await (await changed.convertToBlob({ type: "image/png" })).arrayBuffer());
      files.set("resources/rgba.png", replacement);
      const mapped = [
        await sprite.sampleColor(0, 0),
        await sprite.sampleColor(1, 0),
        await sprite.sampleColor(3, 0),
      ];
      const extraReads = providerReads - beforeSamples;
      const size = [sprite.width, sprite.height];
      await host.reloadResources();
      const freshSprite = await host.spriteImage("map");
      const freshColor = await freshSprite.sampleColor(0, 0);
      host.dispose();

      const cacheFiles = new Map([["first.png", rgba], ["second.png", palette]]);
      let gated = false;
      let observedAbort = false;
      let signalStarted;
      const readStarted = new Promise((resolve) => { signalStarted = resolve; });
      const cache = new BreraImageMapTest.ImageMapCache(async (path, signal) => {
        if (gated && path === "first.png") {
          return new Promise((_resolve, reject) => {
            signal.addEventListener("abort", () => { observedAbort = true; reject(signal.reason); }, { once: true });
            signalStarted();
          });
        }
        return cacheFiles.get(path) ?? null;
      }, Math.max(rgba.length, palette.length) + 1, 16);
      const first = await cache.capture("first.png", 0, 2, 2);
      await cache.sample(first.source, 0, 0);
      const second = await cache.capture("second.png", 0, 2, 2);
      await cache.sample(second.source, 0, 0);
      gated = true;
      const controller = new AbortController();
      const pending = cache.sample(first.source, 0, 0, controller.signal).catch((error) => error.name);
      await readStarted;
      controller.abort();
      const abortName = await pending;
      gated = false;
      const recovered = await cache.sample(first.source, 0, 0);
      await cache.capture("second.png", 0, 2, 2);
      await cache.sample(second.source, 0, 0);
      cacheFiles.set("first.png", replacement);
      const changedError = await cache.sample(first.source, 0, 0).then(() => "", (error) => error.message);
      cache.clear();
      const rollback = [];
      for (const colorLimit of [0, 16]) {
        let unavailable = false;
        let releaseRead;
        const delayed = new Promise((resolve) => { releaseRead = resolve; });
        const rollbackCache = new BreraImageMapTest.ImageMapCache(async (path) => {
          if (path === "pending.png") return delayed;
          return path === "first.png" ? (unavailable ? null : rgba) : palette;
        }, Math.max(rgba.length, palette.length) + 1, colorLimit);
        const original = await rollbackCache.capture("first.png", 0, 2, 2);
        await rollbackCache.sample(original.source, 0, 0);
        const snapshot = rollbackCache.checkpoint(0);
        const pendingCapture = rollbackCache.capture("pending.png", 0, 2, 2).then(() => "", (error) => error.name);
        const replay = await rollbackCache.capture("second.png", 0, 2, 2);
        await rollbackCache.sample(replay.source, 0, 0);
        unavailable = true;
        rollbackCache.restore(snapshot, 1);
        releaseRead(palette);
        rollback.push([await rollbackCache.sample(original.source, 0, 0), await pendingCapture]);
        rollbackCache.clear();
      }
      const boundedCache = new BreraImageMapTest.ImageMapCache(async () => rgba, 1024 * 1024, 1024 * 1024);
      let oldest;
      for (let i = 0; i < 4100; i++) {
        const captured = await boundedCache.capture(`${i}.png`, 0, 2, 2);
        oldest ??= captured.source;
        await boundedCache.sample(captured.source, 0, 0);
      }
      const oldestColor = await boundedCache.sample(oldest, 0, 0);
      const boundedSnapshot = boundedCache.checkpoint(0);
      const bounded = [boundedSnapshot.sources.length, boundedSnapshot.raw.length, boundedSnapshot.colors.length, oldestColor];
      boundedCache.clear();
      OffscreenCanvas.prototype.getContext = getContext;
      const otherFormat = await Promise.all([
        BreraImageMapTest.sampleImageColor(bmp, "color.bmp", 0, 0),
        BreraImageMapTest.sampleImageColor(bmp, "color.bmp", 1, 0),
        BreraImageMapTest.sampleImageColor(bmp, "color.bmp", 0, 1),
      ]);
      return { samples, decodedSamples, mapped, size, otherFormat, observedAbort, abortName, extraReads, freshColor, recovered, changedError, rollback, bounded };
    } finally {
      OffscreenCanvas.prototype.getContext = getContext;
    }
  });
  assert.deepEqual(result.samples, [0xaabbcc, 0x112233, 0x14283c, 0xaabbcc, 0x112233, 0xaaaaaa, 0x424d58, 0x535e69, 0x646f7a, 0x75808b, 0x86919c, 0xabcdef, 0x5a780a, 0xaabbcc, 0x031527]);
  assert.deepEqual(result.decodedSamples, result.samples);
  assert.deepEqual(result.size, [4, 2]);
  assert.deepEqual(result.mapped, [0xaabbcc, 0x112233, 0xffffff]);
  assert.deepEqual(result.otherFormat, [0xaabbcc, 0x112233, 0x14283c]);
  assert.equal(result.observedAbort, true);
  assert.equal(result.abortName, "AbortError");
  assert.equal(result.extraReads, 0);
  assert.equal(result.freshColor, 0x112233);
  assert.equal(result.recovered, 0xaabbcc);
  assert.match(result.changedError, /source changed; reload resources/);
  assert.deepEqual(result.rollback, [[0xaabbcc, "AbortError"], [0xaabbcc, "AbortError"]]);
  assert.deepEqual(result.bounded, [4096, 4096, 4096, 0xaabbcc]);

  const metadata = await page.evaluate(async () => {
    const decode = (value) => Uint8Array.from(atob(value), (char) => char.charCodeAt(0));
    const files = new Map([
      ["resources/sprites.csv", new TextEncoder().encode("oriented,oriented.png\ngamma,gamma.png\nwebp,webp.webp\n")],
      ["resources/oriented.png", decode("iVBORw0KGgoAAAANSUhEUgAAAAQAAAACCAIAAADwyuo0AAAAGmVYSWZNTQAqAAAACAABARIAAwAAAAEABgAAAAAAANZnS2kAAAAZSURBVHicY/zPwMDAwMDI8J+BgYGJAQkAACo3AgOUFhbVAAAAAElFTkSuQmCC")],
      ["resources/gamma.png", decode("iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAABGdBTUEAA1tgnZ470wAAAA9JREFUeJxjbGhoYGBgAAAHjgGC5aZ1RAAAAABJRU5ErkJggg==")],
      ["resources/webp.webp", decode("UklGRnAAAABXRUJQVlA4WAoAAAAIAAAAAwAAAQAAVlA4IDAAAADQAQCdASoEAAIAAUAmJaACdLoB+AADsAD+8ut//NgVzXPv9//S4P0uD9Lg/9KQAABFWElGGgAAAE1NACoAAAAIAAEBEgADAAAAAQAGAAAAAAAA")],
    ]);
    const provider = { kind: "http", identity: "metadata", writable: false, capabilities: { list: true, read: true, write: false, delete: false }, async list(path) { return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : []; }, async readFile(path) { return files.get(path) ?? null; } };
    const host = new BreraImageMapTest.ProjectHost(provider, () => true);
    const num = (value) => ({ type: "int", value });
    const str = (value) => ({ type: "string", value });
    try {
      const result = [];
      for (const [index, name] of ["oriented", "gamma", "webp"].entries()) {
        const width = await host.spriteState(name, "width");
        const height = await host.spriteState(name, "height");
        const image = await host.spriteImage(name);
        await host.graphics("createFromFile", [num(index), str(`${name}.${name === "webp" ? "webp" : "png"}`)]);
        await host.graphics("cbgClear", []);
        await host.graphics("cbgSetSprite", [str(name), num(0), num(0), num(1)]);
        const back = document.createElement("canvas");
        const front = document.createElement("canvas");
        back.width = front.width = width;
        back.height = front.height = height;
        const context = back.getContext("2d");
        await host.renderClientBackground(context, front.getContext("2d"), width, height, -1);
        const colors = [];
        for (let y = 0; y < height; y += 1) {
          for (let x = 0; x < width; x += 1) {
            const sprite = await host.graphics("spriteGetColor", [str(name), num(x), num(y)]);
            const graphics = await host.graphics("getColor", [num(index), num(x), num(y)]);
            const [red, green, blue, alpha] = context.getImageData(x, y, 1, 1).data;
            colors.push([sprite, graphics, await image.sampleColor(x, y), (alpha * 0x1000000 + red * 0x10000 + green * 0x100 + blue) >>> 0]);
          }
        }
        result.push({ width, height, colors });
      }
      return result;
    } finally { host.dispose(); }
  });
  assert.deepEqual(metadata.map(({ width, height }) => [width, height]), [[4, 2], [2, 1], [4, 2]]);
  for (const { colors } of metadata) {
    for (const [sprite, graphics, mapped, background] of colors) {
      assert.equal(sprite, graphics);
      assert.equal(sprite & 0xffffff, mapped);
      assert.equal(sprite, background);
    }
  }

  const movedColor = await page.evaluate(async () => {
    const root = document.createElement("div");
    root.style.cssText = "width:240px;font:16px/20px monospace";
    document.body.append(root);
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 2;
    const context = canvas.getContext("2d");
    context.fillStyle = "#112233";
    context.fillRect(0, 0, 1, 2);
    context.fillStyle = "#aabbcc";
    context.fillRect(1, 0, 1, 2);
    const image = { url: canvas.toDataURL(), width: 2, height: 2, x: 0, y: 0 };
    let releaseMap;
    const gate = new Promise((resolve) => { releaseMap = resolve; });
    const colors = [];
    const renderer = new BreraImageMapTest.ConsoleRenderer(root, {
      onInput: (_value, _event, color) => { colors.push(color); return true; },
    });
    renderer.setImageResolver((name) => name === "map" ? gate.then(() => image) : Promise.resolve(image));
    renderer.render([{
      id: 1, text: "", alignment: "LEFT", noBreak: false, single: false, transient: false,
      segments: [{
        text: "", input: { type: "int", value: 1n }, inputGeneration: "map",
        image: { source: "image", mappingSource: "map", height: 40, heightPx: true, width: 40, widthPx: true, y: 0, yPx: true },
      }],
    }], "map", true, "integer");
    for (let i = 0; i < 20 && !root.querySelector("img")?.complete; i += 1) {
      await new Promise(requestAnimationFrame);
    }
    const element = root.querySelector("img");
    if (!element) throw new Error("image missing");
    const rect = element.getBoundingClientRect();
    element.dispatchEvent(new MouseEvent("click", {
      bubbles: true, clientX: rect.left + rect.width * 0.75, clientY: rect.top + rect.height * 0.5,
    }));
    root.style.transform = "translateY(100px)";
    releaseMap();
    const color = await colors[0];
    root.remove();
    return color;
  });
  assert.equal(movedColor, 0xaabbcc);
} finally {
  await browser.close();
}
console.log("image map browser ok");
