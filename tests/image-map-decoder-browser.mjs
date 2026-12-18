import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents: 'export { decodeImageArgbRegion, decodePngArgbRegion, sampleImageArgb, sampleImageColor } from "./web/runtime/project-image-map.ts"; export { ImageMapCache } from "./web/runtime/project-image-map-cache.ts"; export { transformedRegion } from "./web/runtime/project-graphics.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "iife",
  globalName: "BreraImageDecoderTest",
  platform: "browser",
  write: false,
});

const fixtures = {
  rgba8: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEUlEQVR4nGNYtfsMg6CScQMAEM4DGJcRC0gAAAAASUVORK5CYII=",
  rgb8: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAABnRSTlMAqgC7AMwP6B/MAAAAD0lEQVR4nGNYtfuMS2gaAAy2AzFoRT6RAAAAAElFTkSuQmCC",
  rgb16: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABEAIAAAAr0DSeAAAABnRSTlOqAbsCzAPc8MikAAAAE0lEQVR4nGNYxbib6QzzKiYQCQAeeARwMWgNNAAAAABJRU5ErkJggg==",
  gray4: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABBAAAAAAUuc1XAAAAAnRSTlMAA++anIIAAAAKSURBVHicYzABAAA2ADWi8CeaAAAAAElFTkSuQmCC",
  gray16: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABEAAAAACB2fwVAAAAAnRSTlMSNC/TSV4AAAANSURBVHicYxAyETIFAAFCAI47CDOaAAAAAElFTkSuQmCC",
  palette: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAMAAADD/I+4AAAABlBMVEWqu8wRIjND6g2NAAAAAnRSTlMAgJsrThgAAAALSURBVHicY2BgBAAABAACv3o/SgAAAABJRU5ErkJggg==",
  grayAlpha16: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABEAQAAADljNBBAAAADUlEQVR4nGMQMmkIBQACPgEcAOq+UAAAAABJRU5ErkJggg==",
  rgba16: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABEAYAAACksqPJAAAAF0lEQVR4nGNYxbib6Qwzg8MqJhD9/z8AMQUGrgroVmAAAAAASUVORK5CYII=",
  adam7: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAAEFsT2yAAAAG0lEQVR4nGNYtfsMA4OgkrEDg0toWkN5x8z/ADtUBu5X9JfRAAAAAElFTkSuQmCC",
  opaqueWhite: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGP4DwQACfsD/fteaysAAAAASUVORK5CYII=",
};

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html><title>image decoder test</title>");
  await page.addScriptTag({ content: bundle });
  const result = await page.evaluate(async (encoded) => {
    const decode = (value) => Uint8Array.from(atob(value), (char) => char.charCodeAt(0));
    const values = {};
    const regions = {};
    for (const [name, content] of Object.entries(encoded)) {
      const bytes = decode(content);
      const points = name === "grayAlpha16" || name === "opaqueWhite" ? [[0, 0]] : name === "adam7" ? [[0, 0], [1, 0], [0, 1], [1, 1]] : [[0, 0], [1, 0]];
      values[name] = await Promise.all(points.map(([x, y]) => BreraImageDecoderTest.sampleImageArgb(bytes, "image.png", x, y)));
      const region = await BreraImageDecoderTest.decodePngArgbRegion(bytes, 0, 0, 2, 2);
      regions[name] = points.map(([x, y]) => {
        const offset = (y * region.width + x) * 4;
        return region.pixels[offset + 3] * 0x1000000 + region.pixels[offset] * 0x10000 + region.pixels[offset + 1] * 0x100 + region.pixels[offset + 2];
      });
    }
    const rgba = decode(encoded.rgba8);
    const rgb = await Promise.all([0, 1].map((x) => BreraImageDecoderTest.sampleImageColor(rgba, "image.png", x, 0)));
    const outside = await BreraImageDecoderTest.sampleImageArgb(rgba, "image.png", -1, 0);
    const clipped = await BreraImageDecoderTest.decodePngArgbRegion(rgba, -1, 0, 2, 1);
    const reversed = await BreraImageDecoderTest.decodePngArgbRegion(rgba, 2, 0, -1, 1);
    const interlacedCrop = await BreraImageDecoderTest.decodePngArgbRegion(decode(encoded.adam7), 1, 0, 1, 2);
    const regionOutside = await BreraImageDecoderTest.decodePngArgbRegion(rgba, 4, 4, 1, 1);
    const nonPng = await BreraImageDecoderTest.decodePngArgbRegion(Uint8Array.of(1, 2, 3), 0, 0, 1, 1);
    const oversized = rgba.slice();
    const view = new DataView(oversized.buffer);
    view.setUint32(16, 5000);
    view.setUint32(20, 5000);
    const overBudget = await BreraImageDecoderTest.decodePngArgbRegion(oversized, 0, 0, 5000, 5000);
    const regionAbortController = new AbortController();
    regionAbortController.abort();
    let regionAborted = false;
    try { await BreraImageDecoderTest.decodePngArgbRegion(rgba, 0, 0, 2, 1, regionAbortController.signal); }
    catch (error) { regionAborted = error.name === "AbortError"; }
    const image = await createImageBitmap(new Blob([rgba], { type: "image/png" }));
    const raw = await BreraImageDecoderTest.decodePngArgbRegion(rgba, 0, 0, 2, 1);
    const matrix = Array(25).fill(0);
    for (const index of [0, 6, 12, 18, 24]) matrix[index] = 256;
    matrix[23] = 256;
    const transformed = BreraImageDecoderTest.transformedRegion(image, 0, 0, 2, 1, matrix, raw);
    const transformedPixels = Array.from(transformed.canvas.getContext("2d").getImageData(0, 0, 2, 1).data);
    image.close();

    const originalContext = OffscreenCanvas.prototype.getContext;
    const originalBitmap = globalThis.createImageBitmap;
    let bitmaps = 0;
    OffscreenCanvas.prototype.getContext = function (type, ...args) {
      return type === "webgl" ? null : originalContext.call(this, type, ...args);
    };
    globalThis.createImageBitmap = (...args) => { bitmaps += 1; return originalBitmap(...args); };
    let fallback;
    try {
      const canvas = new OffscreenCanvas(32, 32);
      const context = canvas.getContext("2d");
      context.fillStyle = "#4477aa";
      context.fillRect(0, 0, 32, 32);
      const jpeg = new Uint8Array(await (await canvas.convertToBlob({ type: "image/jpeg", quality: 0.9 })).arrayBuffer());
      const cache = new BreraImageDecoderTest.ImageMapCache(async () => jpeg);
      const { source } = await cache.capture("image.jpg", 1, 32, 32);
      const samples = [];
      for (let index = 0; index < 8; index += 1) samples.push(await cache.sample(source, index, 0));
      const planeBitmaps = bitmaps;
      const direct = await BreraImageDecoderTest.sampleImageColor(jpeg, "image.jpg", 0, 0);
      const argb = await BreraImageDecoderTest.sampleImageArgb(jpeg, "image.jpg", 0, 0);
      fallback = { planeBitmaps, cached: source.colors !== null, samples, direct, argb };
    } finally {
      OffscreenCanvas.prototype.getContext = originalContext;
      globalThis.createImageBitmap = originalBitmap;
    }

    const canvas = new OffscreenCanvas(512, 512);
    canvas.getContext("2d");
    const large = new Uint8Array(await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer());
    const controller = new AbortController();
    const pending = BreraImageDecoderTest.sampleImageArgb(large, "large.png", 511, 511, controller.signal);
    controller.abort();
    let aborted = false;
    try { await pending; } catch (error) { aborted = error.name === "AbortError"; }
    return { values, regions, rgb, outside, clipped: { x: clipped.x, y: clipped.y, pixels: Array.from(clipped.pixels) }, reversed: { x: reversed.x, pixels: Array.from(reversed.pixels) }, interlacedCrop: Array.from(interlacedCrop.pixels), regionOutside, nonPng, overBudget, regionAborted, transformedPixels, fallback, aborted };
  }, fixtures);

  assert.deepEqual(result.values, {
    rgba8: [0x00aabbcc, 0x80112233],
    rgb8: [0x00aabbcc, 0xff445566],
    rgb16: [0x00aabbcc, 0xffaabbcc],
    gray4: [0x00333333, 0xff444444],
    gray16: [0x00121212, 0xff121212],
    palette: [0x00aabbcc, 0x80112233],
    grayAlpha16: [0x80121212],
    rgba16: [0x00aabbcc, 0xffaabbcc],
    adam7: [0x00aabbcc, 0x40112233, 0x80445566, 0xff778899],
    opaqueWhite: [0xffffffff],
  });
  assert.deepEqual(result.rgb, [0xaabbcc, 0x112233]);
  assert.equal(result.outside, 0xffffff);
  assert.deepEqual(result.regions, result.values);
  assert.deepEqual(result.clipped, { x: 0, y: 0, pixels: [170, 187, 204, 0] });
  assert.deepEqual(result.reversed, { x: 1, pixels: [17, 34, 51, 128] });
  assert.deepEqual(result.interlacedCrop, [17, 34, 51, 64, 119, 136, 153, 255]);
  assert.equal(result.regionOutside, null);
  assert.equal(result.nonPng, null);
  assert.equal(result.overBudget, null);
  assert.equal(result.regionAborted, true);
  assert.deepEqual(result.transformedPixels, [170, 187, 204, 255, 17, 34, 51, 255]);
  assert.equal(result.fallback.planeBitmaps, 1);
  assert.equal(result.fallback.cached, true);
  assert.ok(result.fallback.samples.every((value) => value === result.fallback.direct));
  assert.equal(result.fallback.argb, 0xff000000 + result.fallback.direct);
  assert.equal(result.aborted, true);

  const retainedArgb = await page.evaluate(async (encoded) => {
    const bytes = (value) => Uint8Array.from(atob(value), (char) => char.charCodeAt(0));
    const png = bytes(encoded.rgba8);
    const gif = bytes("R0lGODlhAQABAIEAAKq7zAAAAAAAAAAAACH5BAEAAAAALAAAAAABAAEAAAgEAAEEBAA7");
    const partial = bytes("R0lGODdhAAQABIEAAP8AAAAAAAAAAAAAACwAAAAAAQABAAAIBAABBAQAOw==");
    const white = bytes(encoded.opaqueWhite);
    const original = globalThis.DecompressionStream;
    let inflates = 0;
    globalThis.DecompressionStream = class extends original {
      constructor(...args) { super(...args); inflates += 1; }
    };
    try {
      const cache = new BreraImageDecoderTest.ImageMapCache(async () => png);
      const { source } = await cache.capture("image.png", 1, 2, 1);
      const pngSamples = [];
      for (let index = 0; index < 8; index += 1) pngSamples.push(await cache.sampleArgb(source, index % 2, 0));
      const rgb = await cache.sample(source, 0, 0);
      const gifCache = new BreraImageDecoderTest.ImageMapCache(async () => gif);
      const gifSource = (await gifCache.capture("image.gif", 1, 1, 1)).source;
      const gifArgb = await gifCache.sampleArgb(gifSource, 0, 0);
      const gifRgb = await gifCache.sample(gifSource, 0, 0);
      const gifRegion = await BreraImageDecoderTest.decodeImageArgbRegion(gif, 0, 0, 1, 1);
      const partialRegion = await BreraImageDecoderTest.decodeImageArgbRegion(partial, 0, 0, 2, 1);
      const opaqueGif = gif.slice();
      opaqueGif.set([255, 255, 255], 13);
      const gce = opaqueGif.findIndex((value, index) => value === 0x21 && opaqueGif[index + 1] === 0xf9);
      opaqueGif[gce + 3] = 0;
      const opaqueGifCache = new BreraImageDecoderTest.ImageMapCache(async () => opaqueGif);
      const opaqueGifSource = (await opaqueGifCache.capture("white.gif", 1, 1, 1)).source;
      const opaqueGifArgb = await opaqueGifCache.sampleArgb(opaqueGifSource, 0, 0);
      const opaqueGifKnown = opaqueGifSource.colors.known[0];
      const whiteCache = new BreraImageDecoderTest.ImageMapCache(async () => white);
      const whiteSource = (await whiteCache.capture("white.png", 1, 1, 1)).source;
      const whiteArgb = await whiteCache.sampleArgb(whiteSource, 0, 0);
      const limited = new BreraImageDecoderTest.ImageMapCache(async () => gif, 64, 4);
      const limitedSource = (await limited.capture("small.gif", 1, 1, 1)).source;
      const limitedArgb = await limited.sampleArgb(limitedSource, 0, 0);
      const ordinaryInflates = inflates;
      const lazy = new BreraImageDecoderTest.ImageMapCache(async () => png, 64, 64);
      const lazySource = (await lazy.capture("large.png", 1, 2, 1)).source;
      const first = await lazy.sampleArgb(lazySource, 0, 0);
      const firstCached = lazySource.colors !== null;
      const repeated = await lazy.sampleArgb(lazySource, 0, 0);
      const other = await lazy.sampleArgb(lazySource, 1, 0);
      const secondCached = lazySource.colors !== null;
      const third = await lazy.sampleArgb(lazySource, 0, 0);
      return { pngSamples, rgb, inflates: ordinaryInflates, gifArgb, gifRgb, gifPixels: Array.from(gifRegion.pixels), gifKnown: Array.from(gifRegion.known), partialPixels: Array.from(partialRegion.pixels), partialKnown: Array.from(partialRegion.known), opaqueGifArgb, opaqueGifKnown, whiteArgb, limitedArgb, limitedCached: limitedSource.colors !== null, lazy: { first, repeated, other, third, firstCached, secondCached, cached: lazySource.colors !== null, inflates: inflates - ordinaryInflates } };
    } finally {
      globalThis.DecompressionStream = original;
    }
  }, fixtures);
  assert.deepEqual(retainedArgb.pngSamples, Array.from({ length: 8 }, (_, index) => index % 2 ? 0x80112233 : 0x00aabbcc));
  assert.equal(retainedArgb.rgb, 0xaabbcc);
  assert.equal(retainedArgb.inflates, 2);
  assert.equal(retainedArgb.gifArgb, 0x00aabbcc);
  assert.equal(retainedArgb.gifRgb, 0xaabbcc);
  assert.deepEqual(retainedArgb.gifPixels, [170, 187, 204, 0]);
  assert.deepEqual(retainedArgb.gifKnown, [1]);
  assert.deepEqual(retainedArgb.partialPixels, [255, 0, 0, 255, 0, 0, 0, 0]);
  assert.deepEqual(retainedArgb.partialKnown, [1]);
  assert.equal(retainedArgb.opaqueGifArgb, 0xffffffff);
  assert.equal(retainedArgb.opaqueGifKnown, 1);
  assert.deepEqual(retainedArgb.lazy, { first: 0x00aabbcc, repeated: 0x00aabbcc, other: 0x80112233, third: 0x00aabbcc, firstCached: false, secondCached: false, cached: true, inflates: 3 });
  assert.equal(retainedArgb.whiteArgb, 0xffffffff);
  assert.equal(retainedArgb.limitedArgb, 0x00aabbcc);
  assert.equal(retainedArgb.limitedCached, false);

  const partialGif = await page.evaluate(async (encoded) => {
    const bytes = Uint8Array.from(atob(encoded), (char) => char.charCodeAt(0));
    const cache = new BreraImageDecoderTest.ImageMapCache(async () => bytes);
    const source = (await cache.capture("partial.gif", 1, 1024, 1024)).source;
    const inside = await cache.sample(source, 0, 0);
    const checkpoint = cache.checkpoint(1);
    const fork = cache.fork(1, 2);
    const candidate = (await fork.capture("partial.gif", 2, 1024, 1024)).source;
    const sharedPlane = source.colors.pixels === candidate.colors.pixels;
    const originalBitmap = globalThis.createImageBitmap;
    let release;
    let started;
    let releaseLate;
    let decodes = 0;
    const gate = new Promise((resolve) => { release = resolve; });
    const entered = new Promise((resolve) => { started = resolve; });
    globalThis.createImageBitmap = async (...args) => {
      decodes += 1;
      started();
      await gate;
      return originalBitmap(...args);
    };
    try {
      const controller = new AbortController();
      const cancelled = fork.sample(candidate, 1, 1, controller.signal).then(() => "ok", (error) => error.name);
      const retained = fork.sample(candidate, 1, 1);
      await Promise.race([entered, new Promise((_, reject) => setTimeout(() => reject(new Error("image decode did not start")), 5000))]);
      controller.abort();
      const cancelledResult = await cancelled;
      release();
      const retainedResult = await retained;
      const original = await cache.sample(source, 1, 1);
      cache.restore(checkpoint, 3);
      const restored = (await cache.capture("partial.gif", 3, 1024, 1024)).source;
      const restoredResult = await cache.sample(restored, 1, 1);
      const stale = (await cache.capture("stale.gif", 3, 1024, 1024)).source;
      await cache.sample(stale, 0, 0);
      const stalePixels = stale.colors.pixels;
      let lateStarted;
      const lateEntered = new Promise((resolve) => { lateStarted = resolve; });
      const lateGate = new Promise((resolve) => { releaseLate = resolve; });
      globalThis.createImageBitmap = async (...args) => {
        lateStarted();
        await lateGate;
        return originalBitmap(...args);
      };
      const staleSample = cache.sample(stale, 2, 2).then(() => "ok", (error) => error.name);
      await Promise.race([lateEntered, new Promise((_, reject) => setTimeout(() => reject(new Error("late image decode did not start")), 5000))]);
      cache.clear();
      const staleResult = await staleSample;
      releaseLate();
      await new Promise((resolve) => setTimeout(resolve, 20));
      const unchanged = stalePixels[2 * 1024 + 2] === 0xffffffff;
      const result = { inside, sharedPlane, cancelledResult, retainedResult, original, restoredResult, decodes, staleResult, unchanged };
      fork.clear();
      return result;
    } finally {
      release();
      releaseLate?.();
      globalThis.createImageBitmap = originalBitmap;
    }
  }, "R0lGODdhAAQABIEAAP8AAAAAAAAAAAAAACwAAAAAAQABAAAIBAABBAQAOw==");
  assert.deepEqual(partialGif, {
    inside: 0xff0000,
    sharedPlane: true,
    cancelledResult: "AbortError",
    retainedResult: 0,
    original: 0,
    restoredResult: 0,
    decodes: 1,
    staleResult: "AbortError",
    unchanged: true,
  });

  const forkState = await page.evaluate(async (encoded) => {
    const bytes = Uint8Array.from(atob(encoded), (char) => char.charCodeAt(0));
    let reads = 0;
    let offline = false;
    const cache = new BreraImageDecoderTest.ImageMapCache(async () => {
      reads += 1;
      return offline ? null : bytes;
    }, bytes.length * 2, 16);
    const first = (await cache.capture("first.png", 1, 2, 1)).source;
    const second = (await cache.capture("second.png", 1, 2, 1)).source;
    await cache.sample(first, 0, 0);
    await cache.sample(second, 0, 0);
    const fork = cache.fork(1, 2);
    const clone = (await fork.capture("first.png", 2, 2, 1)).source;
    const alias = (await fork.capture("first.png", 1, 2, 1)).source;
    const other = (await fork.capture("second.png", 2, 2, 1)).source;
    const hasAliases = fork.has("first.png", 1) && fork.has("first.png", 2) && !fork.has("first.png", 3);
    const shared = clone !== first && clone === alias && clone.data === first.data && clone.colors !== first.colors && clone.colors.pixels === first.colors.pixels;
    fork.restore(cache.checkpoint(1), 3);
    const foreignCheckpointIgnored = (await fork.capture("first.png", 2, 2, 1)).source === clone;
    let foreign = "";
    try { await fork.sample(first, 0, 0); } catch (error) { foreign = error.name; }
    await fork.capture("second.png", 2, 2, 1);
    const originalData = first.data;
    await fork.capture("third.png", 2, 2, 1);
    const evictionIsolated = clone.data === null && first.data === originalData;
    cache.clear();
    offline = true;
    const retained = await fork.sample(other, 0, 0);
    return { shared, hasAliases, foreignCheckpointIgnored, foreign, evictionIsolated, retained, reads };
  }, fixtures.rgba8);
  assert.deepEqual(forkState, { shared: true, hasAliases: true, foreignCheckpointIgnored: true, foreign: "AbortError", evictionIsolated: true, retained: 0xaabbcc, reads: 3 });

  const pendingFork = await page.evaluate(async (encoded) => {
    const bytes = Uint8Array.from(atob(encoded), (char) => char.charCodeAt(0));
    const requests = [];
    const cache = new BreraImageDecoderTest.ImageMapCache((_path, signal) => new Promise((resolve, reject) => {
      requests.push({ resolve, signal });
      signal.addEventListener("abort", () => reject(signal.reason), { once: true });
    }));
    const original = cache.capture("pending.png", 1, 2, 1);
    while (requests.length < 1) await Promise.resolve();
    const originalPending = cache.has("pending.png", 1);
    const fork = cache.fork(1, 2);
    const controller = new AbortController();
    const candidate = fork.capture("pending.png", 2, 2, 1, controller.signal).then(() => "ok", (error) => error.name);
    while (requests.length < 2) await Promise.resolve();
    const candidatePending = fork.has("pending.png", 2);
    controller.abort();
    const cancelled = await candidate;
    const candidateCancelled = !fork.has("pending.png", 2);
    const originalAborted = requests[0].signal.aborted;
    requests[0].resolve(bytes);
    const retained = await original;
    const originalRetained = cache.has("pending.png", 1);
    cache.clear();
    fork.clear();
    return { reads: requests.length, originalPending, candidatePending, candidateCancelled, cancelled, originalAborted, retained: retained !== null, originalRetained, cleared: !cache.has("pending.png", 1) };
  }, fixtures.rgba8);
  assert.deepEqual(pendingFork, { reads: 2, originalPending: true, candidatePending: true, candidateCancelled: true, cancelled: "AbortError", originalAborted: false, retained: true, originalRetained: true, cleared: true });

  const clearedPending = await page.evaluate(async (encoded) => {
    const bytes = Uint8Array.from(atob(encoded), (char) => char.charCodeAt(0));
    let release;
    let started;
    const entered = new Promise((resolve) => { started = resolve; });
    const cache = new BreraImageDecoderTest.ImageMapCache(() => new Promise((resolve) => {
      release = resolve;
      started();
    }));
    const pending = cache.capture("pending.png", 1, 2, 1).then(() => "ok", (error) => error.name);
    await entered;
    cache.clear();
    const outcome = await Promise.race([pending, new Promise((resolve) => setTimeout(() => resolve("blocked"), 1000))]);
    release(bytes);
    await Promise.resolve();
    return { outcome, sources: cache.checkpoint(1).sources.length };
  }, fixtures.rgba8);
  assert.deepEqual(clearedPending, { outcome: "AbortError", sources: 0 });

  const boundedFork = await page.evaluate(async (encoded) => {
    const bytes = Uint8Array.from(atob(encoded), (char) => char.charCodeAt(0));
    let reads = 0;
    let changed = false;
    const replacement = bytes.slice();
    replacement[replacement.length - 1] ^= 1;
    const cache = new BreraImageDecoderTest.ImageMapCache(async () => { reads += 1; return changed ? replacement : bytes; }, 64 * 1024 * 1024, 64);
    let firstSource, last;
    for (let index = 0; index < 4096; index += 1) {
      last = (await cache.capture(`${index}.png`, 1, 2, 1)).source;
      if (index === 0) {
        firstSource = last;
        await cache.sampleArgb(firstSource, 0, 0);
      }
    }
    const fork = cache.fork(1, 2);
    const snapshot = fork.checkpoint(2);
    const first = await fork.capture("0.png", 2, 2, 1);
    const copiedLast = await fork.capture("4095.png", 2, 2, 1);
    fork.clear();
    await cache.capture("4096.png", 1, 2, 1);
    changed = true;
    let retiredChanged = false;
    try { await cache.sampleArgb(firstSource, 0, 0); } catch (error) { retiredChanged = error.message.includes("source changed"); }
    const retained = await cache.sample(last, 0, 0);
    return { sources: snapshot.sources.length, raw: snapshot.raw.length, reads, copied: copiedLast.source !== last, first: first !== null, retiredChanged, retained };
  }, fixtures.rgba8);
  assert.deepEqual(boundedFork, { sources: 4096, raw: 4096, reads: 4098, copied: true, first: true, retiredChanged: true, retained: 0xaabbcc });
} finally {
  await browser.close();
}

console.log("image map decoder browser ok");
