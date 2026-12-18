import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  entryPoints: ["web/runtime/project-client-background-cache.ts"],
  bundle: true,
  format: "iife",
  globalName: "BackgroundCacheTest",
  platform: "browser",
  write: false,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html>");
  await page.addScriptTag({ content: bundle });
  const result = await page.evaluate(async () => {
    const source = new OffscreenCanvas(2, 1);
    const context = source.getContext("2d");
    context.fillStyle = "#ff0000";
    context.fillRect(0, 0, 1, 1);
    context.fillStyle = "#00ff00";
    context.fillRect(1, 0, 1, 1);
    const bytes = new Uint8Array(await (await source.convertToBlob()).arrayBuffer());
    const frame = (cropX = 0, cropWidth = 1) => ({
      path: "resources/source.png",
      sourceWidth: 2,
      sourceHeight: 1,
      cropX,
      cropY: 0,
      cropWidth,
      cropHeight: 1,
      width: cropWidth,
      height: 1,
      x: 0,
      y: 0,
      delay: 100,
    });
    const pixels = (bitmap) => {
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
      const drawing = canvas.getContext("2d");
      drawing.drawImage(bitmap, 0, 0);
      return [...drawing.getImageData(0, 0, bitmap.width, bitmap.height).data];
    };
    const painted = (lease, sprite, width = sprite.cropWidth, height = sprite.cropHeight, background = null) => {
      const canvas = new OffscreenCanvas(width, height);
      const drawing = canvas.getContext("2d");
      if (background) {
        drawing.fillStyle = background;
        drawing.fillRect(0, 0, width, height);
      }
      drawing.drawImage(lease.bitmap, lease.sourceX, lease.sourceY, sprite.cropWidth, sprite.cropHeight, 0, 0, width, height);
      return [...drawing.getImageData(0, 0, width, height).data];
    };
    const directPainted = (sprite, width, height, background) => {
      const reference = new OffscreenCanvas(2, 1);
      const sourceContext = reference.getContext("2d");
      sourceContext.fillStyle = "#ff0000";
      sourceContext.fillRect(0, 0, 1, 1);
      sourceContext.fillStyle = "#00ff00";
      sourceContext.fillRect(1, 0, 1, 1);
      const canvas = new OffscreenCanvas(width, height);
      const drawing = canvas.getContext("2d");
      drawing.fillStyle = background;
      drawing.fillRect(0, 0, width, height);
      drawing.drawImage(reference, sprite.cropX, sprite.cropY, sprite.cropWidth, sprite.cropHeight, 0, 0, width, height);
      return [...drawing.getImageData(0, 0, width, height).data];
    };
    const check = (condition, message) => {
      if (!condition) throw new Error(message);
    };
    const reader = async () => bytes;
    const smallCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(1, 1);
    const impossible = await Promise.race([
      smallCache.acquire(frame(0, 2), "large.png", reader).then((value) => value === null),
      new Promise((resolve) => setTimeout(() => resolve(false), 100)),
    ]);
    const onePixel = await smallCache.acquire(frame(1), "small.png", reader);
    const onePixelValue = painted(onePixel, frame(1));
    onePixel.release();
    const clippedWide = frame(-100, 101);
    const clippedFits = smallCache.canRender(clippedWide);
    const largeFits = smallCache.canRender(frame(0, 2));
    smallCache.dispose();
    const drawCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 6, () => [2, 1]);
    const draw = await drawCache.acquire(frame(), "draw.png", reader, undefined, true);
    draw.release();
    let backgroundReads = 0;
    const backgroundReader = async () => { backgroundReads += 1; return bytes; };
    const background = await drawCache.acquire(frame(), "background.png", backgroundReader);
    background.release();
    drawCache.retain(new Set());
    const retainedDraw = await drawCache.acquire(frame(), "draw.png", async () => {
      throw new Error("static draw should survive background pruning");
    }, undefined, true);
    retainedDraw.release();
    const releasedBackground = await drawCache.acquire(frame(), "background.png", backgroundReader);
    releasedBackground.release();
    check(backgroundReads === 2, "unused background must still be released");
    let releaseSlowDraw;
    const slowDraw = drawCache.acquire(frame(), "slow-draw.png", async () => {
      return await new Promise(resolve => { releaseSlowDraw = () => resolve(bytes); });
    }, undefined, true);
    while (!releaseSlowDraw) await new Promise(resolve => setTimeout(resolve, 0));
    for (const path of ["newer-draw-1.png", "newer-draw-2.png"]) {
      const lease = await drawCache.acquire(frame(), path, reader, undefined, true);
      lease.release();
    }
    drawCache.retain(new Set());
    releaseSlowDraw();
    const completedDraw = await slowDraw;
    check(completedDraw !== null, "background pruning must not cancel an active static draw");
    completedDraw.release();
    drawCache.dispose();
    const cache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 6);
    const first = await cache.acquire(frame(), "first.png", reader);
    const second = await cache.acquire(frame(1), "second.png", reader);
    second.release();
    const clipped = await cache.acquire(frame(-1, 2), "clipped.png", reader);
    const firstPixels = painted(first, frame());
    const clippedPixels = painted(clipped, frame(-1, 2));
    const scaledClippedPixels = painted(clipped, frame(-1, 2), 8, 1, "#0000ff");
    const scaledExpectedPixels = directPainted(frame(-1, 2), 8, 1, "#0000ff");
    const scaledInnerPixels = painted(first, frame(), 8, 1, "#0000ff");
    const scaledInnerExpectedPixels = directPainted(frame(), 8, 1, "#0000ff");
    let nextStarted = false;
    const nextPending = cache.acquire(frame(), "next.png", async () => {
      nextStarted = true;
      return bytes;
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    const waitedForPinned = !nextStarted;
    first.release();
    first.release();
    const next = await nextPending;
    cache.clear();
    const afterClearPixels = painted(clipped, frame(-1, 2));
    next.release();
    clipped.release();
    cache.dispose();

    const atlasCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 4, () => [2, 1]);
    let atlasReads = 0;
    const atlasReader = async () => { atlasReads += 1; return bytes; };
    const atlasFirst = await atlasCache.acquire(frame(), "atlas.png", atlasReader);
    const atlasWidth = atlasFirst.bitmap.width;
    atlasFirst.release();
    const atlasSecond = await atlasCache.acquire(frame(1), "atlas.png", async () => {
      throw new Error("cached parent should not be reread");
    });
    const atlasSecondX = atlasSecond.sourceX;
    const atlasPixels = pixels(atlasSecond.bitmap);
    atlasSecond.release();
    atlasCache.dispose();

    const trustedCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 4, () => null, true);
    let trustedReads = 0;
    const trustedReader = async () => { trustedReads += 1; return bytes; };
    const trustedFirst = await trustedCache.acquire(frame(), "trusted.avif", trustedReader);
    const trustedWidth = trustedFirst.bitmap.width;
    trustedFirst.release();
    const trustedSecond = await trustedCache.acquire(frame(1), "trusted.avif", trustedReader);
    const trustedSecondX = trustedSecond.sourceX;
    trustedSecond.release();
    trustedCache.dispose();

    const headerMismatchCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 4, () => [3, 1], true);
    const headerMismatch = await headerMismatchCache.acquire(frame(1), "header.png", reader);
    const headerMismatchWidth = headerMismatch.bitmap.width;
    const headerMismatchPixels = painted(headerMismatch, frame(1));
    headerMismatch.release();
    headerMismatchCache.dispose();

    const groupCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 4, () => [2, 1]);
    let groupReads = 0;
    let releaseGroup;
    let markGroup;
    const groupStarted = new Promise((resolve) => { markGroup = resolve; });
    const groupGate = new Promise((resolve) => { releaseGroup = resolve; });
    const groupReader = async () => { groupReads += 1; markGroup(); await groupGate; return bytes; };
    const groupFirstPending = groupCache.acquire(frame(), "group.png", groupReader);
    await groupStarted;
    const groupSecondPending = groupCache.acquire(frame(1), "group.png", groupReader);
    releaseGroup();
    const [groupFirst, groupSecond] = await Promise.all([groupFirstPending, groupSecondPending]);
    const groupShared = groupFirst.bitmap === groupSecond.bitmap;
    const groupSecondX = groupSecond.sourceX;
    groupCache.invalidate("group.png");
    const groupVisibleAfterInvalidation = pixels(groupFirst.bitmap);
    groupFirst.release();
    const groupOpenUntilLastRelease = groupSecond.bitmap.width === 2;
    const groupBitmap = groupSecond.bitmap;
    groupSecond.release();
    const groupClosedAfterLastRelease = groupBitmap.width === 0;
    groupCache.dispose();

    const wide = new OffscreenCanvas(3, 1);
    const wideContext = wide.getContext("2d");
    wideContext.fillStyle = "#ff0000";
    wideContext.fillRect(0, 0, 1, 1);
    wideContext.fillStyle = "#00ff00";
    wideContext.fillRect(1, 0, 1, 1);
    wideContext.fillStyle = "#0000ff";
    wideContext.fillRect(2, 0, 1, 1);
    const wideBytes = new Uint8Array(await (await wide.convertToBlob()).arrayBuffer());
    const wideFrame = { ...frame(), sourceWidth: 3 };
    const wideReader = async () => wideBytes;
    const constrainedCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 5, () => [3, 1]);
    const pinnedParent = await constrainedCache.acquire(wideFrame, "parent.png", wideReader);
    const boundedCrop = await constrainedCache.acquire(wideFrame, "other.png", wideReader);
    const boundedCropWidth = boundedCrop.bitmap.width;
    const boundedCropPixels = painted(boundedCrop, wideFrame);
    const boundedCropX = boundedCrop.sourceX;
    boundedCrop.release();
    pinnedParent.release();
    constrainedCache.dispose();

    const mismatchCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 4, () => [2, 1]);
    const originalHybridCreate = globalThis.createImageBitmap;
    let discardedParent;
    let mismatchDecodes = 0;
    let mismatchReads = 0;
    globalThis.createImageBitmap = async (...args) => {
      mismatchDecodes += 1;
      if (args.length <= 2) {
        const canvas = new OffscreenCanvas(1, 1);
        canvas.getContext("2d").fillRect(0, 0, 1, 1);
        const bitmap = await originalHybridCreate(canvas);
        discardedParent = bitmap;
        return bitmap;
      }
      return originalHybridCreate(...args);
    };
    let mismatchPixels;
    let mismatchSourceX;
    let discardedParentClosed;
    try {
      const recovered = await mismatchCache.acquire(frame(1), "mismatch.png", async () => {
        mismatchReads += 1;
        return bytes;
      });
      check(Boolean(recovered), JSON.stringify({ mismatchReads, mismatchDecodes, discardedParentWidth: discardedParent?.width }));
      mismatchPixels = painted(recovered, frame(1));
      mismatchSourceX = recovered.sourceX;
      discardedParentClosed = discardedParent.width === 0;
      recovered.release();
    } finally {
      globalThis.createImageBitmap = originalHybridCreate;
      mismatchCache.dispose();
    }

    const sharedCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(2, 2);
    let sharedReads = 0;
    let ownerSignal;
    let releaseRead;
    let markRead;
    const readStarted = new Promise((resolve) => { markRead = resolve; });
    const readGate = new Promise((resolve) => { releaseRead = resolve; });
    const sharedRead = async (signal) => {
      sharedReads += 1;
      ownerSignal = signal;
      markRead();
      await readGate;
      return bytes;
    };
    const aborter = new AbortController();
    const cancelled = sharedCache.acquire(frame(), "shared.png", sharedRead, aborter.signal)
      .then(() => "resolved", (error) => error.name);
    await readStarted;
    const other = sharedCache.acquire(frame(), "shared.png", sharedRead);
    aborter.abort();
    const cancellation = await cancelled;
    const peerUnaffected = !ownerSignal.aborted;
    releaseRead();
    const shared = await other;
    const sharedPixels = painted(shared, frame());
    shared.release();
    sharedCache.dispose();

    const pendingCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(1, 1);
    const tinyFrame = { ...frame(), sourceWidth: 1 };
    const originalCreate = globalThis.createImageBitmap;
    let openDecode;
    let markDecode;
    let cancelledBitmap;
    let decodes = 0;
    let reads = 0;
    const decodeStarted = new Promise((resolve) => { markDecode = resolve; });
    const decodeGate = new Promise((resolve) => { openDecode = resolve; });
    globalThis.createImageBitmap = async (...args) => {
      decodes += 1;
      const delayed = decodes === 1;
      if (delayed) {
        markDecode();
        await decodeGate;
      }
      const bitmap = await originalCreate(...args);
      if (delayed) cancelledBitmap = bitmap;
      return bitmap;
    };
    let reservedUntilSettled = false;
    let lateBitmapClosed = false;
    try {
      const pendingReader = async () => { reads += 1; return bytes; };
      const pendingAbort = new AbortController();
      const abandoned = pendingCache.acquire(tinyFrame, "pending.png", pendingReader, pendingAbort.signal)
        .then(() => "resolved", (error) => error.name);
      await decodeStarted;
      pendingAbort.abort();
      check(await abandoned === "AbortError", "cancelled pending decode did not reject");
      const replacementPending = pendingCache.acquire(tinyFrame, "replacement.png", pendingReader);
      await new Promise((resolve) => setTimeout(resolve, 20));
      reservedUntilSettled = reads === 1 && decodes === 1;
      openDecode();
      const replacement = await replacementPending;
      lateBitmapClosed = cancelledBitmap.width === 0;
      replacement.release();
    } finally {
      globalThis.createImageBitmap = originalCreate;
      pendingCache.dispose();
    }
    const clearedCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(1, 1);
    let beginClearDecode;
    let releaseClearDecode;
    let clearBitmap;
    let clearDecodes = 0;
    const clearStarted = new Promise((resolve) => { beginClearDecode = resolve; });
    const clearGate = new Promise((resolve) => { releaseClearDecode = resolve; });
    globalThis.createImageBitmap = async (...args) => {
      clearDecodes += 1;
      const delayed = clearDecodes === 1;
      if (delayed) {
        beginClearDecode();
        await clearGate;
      }
      const bitmap = await originalCreate(...args);
      if (delayed) clearBitmap = bitmap;
      return bitmap;
    };
    let clearReturnedPromptly = false;
    let clearKeptReservation = false;
    let clearedBitmapClosed = false;
    try {
      const pending = clearedCache.acquire(tinyFrame, "clear.png", reader);
      await clearStarted;
      clearedCache.clear();
      clearReturnedPromptly = await Promise.race([
        pending.then((value) => value === null),
        new Promise((resolve) => setTimeout(() => resolve(false), 100)),
      ]);
      const replacementPending = clearedCache.acquire(tinyFrame, "after-clear.png", reader);
      await new Promise((resolve) => setTimeout(resolve, 20));
      clearKeptReservation = clearDecodes === 1;
      releaseClearDecode();
      const replacement = await replacementPending;
      clearedBitmapClosed = clearBitmap.width === 0;
      replacement.release();
    } finally {
      globalThis.createImageBitmap = originalCreate;
      clearedCache.dispose();
    }

    const failureCache = new BackgroundCacheTest.ClientBackgroundBitmapCache(1, 1);
    let failedDecodes = 0;
    globalThis.createImageBitmap = async (...args) => {
      failedDecodes += 1;
      if (failedDecodes === 1) throw new Error("temporary image decode failure");
      return originalCreate(...args);
    };
    try {
      const failure = await failureCache.acquire(tinyFrame, "failed.png", reader)
        .then(() => "resolved", (error) => error.message);
      check(failure === "temporary image decode failure", "decode failure was treated as an empty sprite");
      const retry = await failureCache.acquire(tinyFrame, "failed.png", reader);
      check(retry !== null && failedDecodes === 2, "failed decode did not release its reservation for retry");
      retry.release();
      const missing = await failureCache.acquire(tinyFrame, "missing.png", async () => null);
      check(missing === null, "a missing source must remain an empty result");
    } finally {
      globalThis.createImageBitmap = originalCreate;
      failureCache.dispose();
    }
    return {
      impossible, onePixelValue, clippedFits, largeFits,
      firstPixels, clippedPixels, scaledClippedPixels, scaledExpectedPixels, scaledInnerPixels, scaledInnerExpectedPixels, waitedForPinned, afterClearPixels,
      atlasReads, atlasWidth, atlasSecondX, atlasPixels,
      trustedReads, trustedWidth, trustedSecondX, headerMismatchWidth, headerMismatchPixels,
      groupReads, groupShared, groupSecondX, groupVisibleAfterInvalidation, groupOpenUntilLastRelease, groupClosedAfterLastRelease,
      boundedCropWidth, boundedCropPixels, boundedCropX,
      mismatchPixels, mismatchSourceX, discardedParentClosed, mismatchDecodes, mismatchReads,
      sharedReads, cancellation, peerUnaffected, sharedPixels,
      reservedUntilSettled, lateBitmapClosed,
      clearReturnedPromptly, clearKeptReservation, clearedBitmapClosed,
    };
  });
  assert.equal(result.impossible, true);
  assert.deepEqual(result.onePixelValue, [0, 255, 0, 255]);
  assert.equal(result.clippedFits, true);
  assert.equal(result.largeFits, false);
  assert.deepEqual(result.firstPixels, [255, 0, 0, 255]);
  assert.deepEqual(result.clippedPixels, [0, 0, 0, 0, 255, 0, 0, 255]);
  assert.deepEqual(result.afterClearPixels, result.clippedPixels);
  assert.deepEqual(result.scaledClippedPixels, result.scaledExpectedPixels);
  assert.deepEqual(result.scaledInnerPixels, result.scaledInnerExpectedPixels);
  assert.equal(result.waitedForPinned, true);
  assert.equal(result.atlasReads, 1);
  assert.equal(result.atlasWidth, 2);
  assert.equal(result.atlasSecondX, 1);
  assert.deepEqual(result.atlasPixels, [255, 0, 0, 255, 0, 255, 0, 255]);
  assert.equal(result.trustedReads, 1);
  assert.equal(result.trustedWidth, 2);
  assert.equal(result.trustedSecondX, 1);
  assert.equal(result.headerMismatchWidth, 2);
  assert.deepEqual(result.headerMismatchPixels, [0, 255, 0, 255]);
  assert.equal(result.groupReads, 1);
  assert.equal(result.groupShared, true);
  assert.equal(result.groupSecondX, 1);
  assert.deepEqual(result.groupVisibleAfterInvalidation, result.atlasPixels);
  assert.equal(result.groupOpenUntilLastRelease, true);
  assert.equal(result.groupClosedAfterLastRelease, true);
  assert.equal(result.boundedCropWidth, 2);
  assert.equal(result.boundedCropX, 0);
  assert.deepEqual(result.boundedCropPixels, [255, 0, 0, 255]);
  assert.deepEqual(result.mismatchPixels, [0, 255, 0, 255]);
  assert.equal(result.mismatchSourceX, 1);
  assert.equal(result.discardedParentClosed, true);
  assert.equal(result.mismatchDecodes, 2);
  assert.equal(result.mismatchReads, 1);
  assert.equal(result.sharedReads, 1);
  assert.equal(result.cancellation, "AbortError");
  assert.equal(result.peerUnaffected, true);
  assert.deepEqual(result.sharedPixels, [255, 0, 0, 255]);
  assert.equal(result.reservedUntilSettled, true);
  assert.equal(result.lateBitmapClosed, true);
  assert.equal(result.clearReturnedPromptly, true);
  assert.equal(result.clearKeptReservation, true);
  assert.equal(result.clearedBitmapClosed, true);
} finally {
  await browser.close();
}

console.log("client background bitmap cache ok");
