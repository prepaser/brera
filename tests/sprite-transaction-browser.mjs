import assert from "node:assert/strict";
import { build } from "esbuild";
import { readFile } from "node:fs/promises";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents: 'export { ProjectHost, createMemoryWriteOverlay, replaceMemoryWriteOverlay } from "./web/runtime/project.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "iife",
  globalName: "SpriteTransactionTest",
  platform: "browser",
  write: false,
});

const { outputFiles: [{ text: limitedBundle }] } = await build({
  stdin: {
    contents: 'export { ProjectHost } from "./web/runtime/project.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "iife",
  globalName: "LimitedSpriteTest",
  platform: "browser",
  write: false,
  plugins: [{
    name: "limited-cache",
    setup(build) {
      build.onLoad({ filter: /project-image-map-cache\.ts$/ }, async ({ path }) => {
        const source = await readFile(path, "utf8");
        assert.ok(source.includes("rawLimit = 64 * 1024 * 1024"));
        return { contents: source.replace("rawLimit = 64 * 1024 * 1024", "rawLimit = 1500"), loader: "ts" };
      });
    },
  }],
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html>");
  await page.addScriptTag({ content: bundle });
  const result = await page.evaluate(async () => {
    const int = (value) => ({ type: "int", value });
    const str = (value) => ({ type: "string", value });
    const png = async (color) => {
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      return new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
    };
    const red = await png("#ff0000");
    const blue = await png("#0000ff");
    let providerId = 0;
    const makeProvider = (csv, data, delayed = false) => {
      let offline = false;
      let release;
      let start;
      let gated = delayed;
      let reads = 0;
      let failNext = false;
      let frozen = false;
      let thaw;
      const freezeGate = new Promise((resolve) => { thaw = resolve; });
      const gate = new Promise((resolve) => { release = resolve; });
      const started = new Promise((resolve) => { start = resolve; });
      const files = new Map([
        ["resources/images.csv", new TextEncoder().encode(csv)],
        ["resources/image.png", data],
      ]);
      return {
        provider: {
          kind: "http",
          identity: "sprite-test-" + ++providerId,
          capabilities: { list: true, read: true, write: false, delete: false },
          writable: false,
          async list(path) {
            if (frozen) await freezeGate;
            if (offline) throw new Error("offline");
            if (path === "") return [{ path: "resources", directory: true }];
            if (path === "resources") return [...files.keys()].map((name) => ({ path: name, directory: false }));
            return [];
          },
          async readFile(path) {
            if (offline) throw new Error("offline");
            const value = files.get(path) ?? null;
            if (path === "resources/image.png") {
              reads += 1;
              if (gated) {
                gated = false;
                start();
                await gate;
                if (failNext) { failNext = false; return null; }
              }
            }
            return value;
          },
          async writeFile() {},
          async deleteFile() {},
        },
        started,
        release: () => release(),
        failNext: () => { failNext = true; },
        offline: () => { offline = true; },
        replace: (value) => files.set("resources/image.png", value),
        freeze: () => { frozen = true; },
        thaw: () => thaw(),
        reads: () => reads,
      };
    };
    const pending = async (afterRollback) => {
      const fixture = makeProvider("still,image.png\n", red, true);
      const host = new SpriteTransactionTest.ProjectHost(fixture.provider, () => true);
      try {
        const image = host.spriteImage("still");
        await fixture.started;
        const transaction = await host.beginReplayGraphics();
        if (afterRollback) transaction.rollback();
        fixture.release();
        const loaded = await image;
        fixture.offline();
        if (!afterRollback) transaction.rollback();
        return { loaded: !!loaded, width: await host.spriteState("still", "width"), image: !!await host.spriteImage("still") };
      } finally {
        host.dispose();
      }
    };
    const pendingBefore = await pending(false);
    const pendingAfter = await pending(true);

    const mutate = makeProvider("still,image.png\n", red, true);
    const mutationHost = new SpriteTransactionTest.ProjectHost(mutate.provider, () => true);
    let mutation;
    try {
      const image = mutationHost.spriteImage("still");
      await mutate.started;
      const transaction = await mutationHost.beginReplayGraphics();
      await mutationHost.writeFile("resources/extra.txt", new Uint8Array([1]));
      mutate.release();
      mutate.offline();
      const early = await Promise.race([image.then(() => "settled"), new Promise((resolve) => setTimeout(() => resolve("pending"), 100))]);
      transaction.rollback();
      mutation = { early, loaded: !!await image, width: await mutationHost.spriteState("still", "width") };
    } finally {
      mutationHost.dispose();
    }

    const position = makeProvider("still,image.png\n", red, true);
    const positionHost = new SpriteTransactionTest.ProjectHost(position.provider, () => true);
    let positions;
    try {
      const original = positionHost.spriteImage("still");
      await position.started;
      const transaction = await positionHost.beginReplayGraphics();
      const moving = positionHost.graphics("spriteMove", [str("still"), int(7), int(3)]);
      position.release();
      const [oldImage, moved] = await Promise.all([original, moving]);
      const during = await positionHost.spriteState("still", "x");
      transaction.rollback();
      positions = { moved, during, after: await positionHost.spriteState("still", "x"), oldImage: oldImage?.x };
    } finally {
      positionHost.dispose();
    }

    const assets = makeProvider("still,image.png\nanim,ANIME,1,1\nanim,image.png,0,0,1,1,0,0,100\n", red);
    const assetHost = new SpriteTransactionTest.ProjectHost(assets.provider, () => true);
    let preserved;
    try {
      const [still, animated] = await Promise.all([assetHost.spriteImage("still"), assetHost.spriteImage("anim")]);
      const transaction = await assetHost.beginReplayGraphics();
      assets.offline();
      transaction.rollback();
      const [stillAfter, animatedAfter] = await Promise.all([assetHost.spriteImage("still"), assetHost.spriteImage("anim")]);
      preserved = {
        still: still === stillAfter,
        animated: animated === animatedAfter,
        imageAvailable: (await fetch(animatedAfter.frames[0].url)).ok,
      };
    } finally {
      assetHost.dispose();
    }

    const commitFixture = makeProvider("still,image.png\n", red);
    const commitHost = new SpriteTransactionTest.ProjectHost(commitFixture.provider, () => true);
    let committed;
    try {
      const original = await commitHost.spriteImage("still");
      const transaction = await commitHost.beginReplayGraphics();
      commitFixture.offline();
      const candidate = await commitHost.spriteImage("still");
      transaction.commit();
      committed = {
        separate: original.url !== candidate.url,
        same: candidate === await commitHost.spriteImage("still"),
        available: (await fetch(candidate.url)).ok,
        color: await candidate.sampleColor(0, 0),
      };
    } finally {
      commitHost.dispose();
    }

    const source = makeProvider("still,image.png\n", red);
    const sourceHost = new SpriteTransactionTest.ProjectHost(source.provider, () => true);
    let sourceLifetime;
    try {
      const image = await sourceHost.spriteImage("still");
      const before = source.reads();
      source.replace(blue);
      const map = await image.sampleColor(0, 0);
      const pixel = await sourceHost.graphics("spriteGetColor", [str("still"), int(0), int(0)]);
      await sourceHost.graphics("create", [int(1), int(1), int(1)]);
      await sourceHost.graphics("drawSprite", [int(1), str("still")]);
      const drawn = await sourceHost.graphics("getColor", [int(1), int(0), int(0)]);
      sourceLifetime = { before, after: source.reads(), map, pixel, drawn };
    } finally {
      sourceHost.dispose();
    }

    const transparent = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFUlEQVR4nGNctfsMAwMDAwMTAxQAACMkAjVuuoiGAAAAAElFTkSuQmCC"), (char) => char.charCodeAt(0));
    const alpha = makeProvider("pixel,image.png,0,0,1,1\nedge,image.png,-1,0,2,1\n", transparent);
    const alphaHost = new SpriteTransactionTest.ProjectHost(alpha.provider, () => true);
    let transparentColors;
    try {
      transparentColors = [
        await alphaHost.graphics("spriteGetColor", [str("pixel"), int(0), int(0)]),
        await alphaHost.graphics("spriteGetColor", [str("edge"), int(0), int(0)]),
      ];
    } finally {
      alphaHost.dispose();
    }

    const files = new Map();
    const csv = [];
    for (let index = 0; index < 33; index += 1) {
      const name = "s" + index;
      const path = "resources/" + name + ".png";
      csv.push(name + "," + name + ".png");
      files.set(path, red);
    }
    files.set("resources/images.csv", new TextEncoder().encode(csv.join("\n") + "\n"));
    const provider = {
      kind: "http",
      identity: "cbg-many",
      capabilities: { list: true, read: true, write: false, delete: false },
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [...files.keys()].map((name) => ({ path: name, directory: false }));
        return [];
      },
      async readFile(path) { return files.get(path) ?? null; },
      async writeFile() {},
      async deleteFile() {},
    };
    const cbgHost = new SpriteTransactionTest.ProjectHost(provider, () => true);
    let cbg;
    try {
      const accepted = [];
      for (let index = 0; index < 33; index += 1) {
        accepted.push(await cbgHost.graphics("cbgSetSprite", [str("s" + index), int(index), int(0), int(1)]));
      }
      const canvas = new OffscreenCanvas(33, 1);
      const context = canvas.getContext("2d");
      await cbgHost.renderClientBackground(context, context, 33, 1, -1);
      const pixels = context.getImageData(0, 0, 33, 1).data;
      cbg = { accepted, visible: Array.from({ length: 33 }, (_, index) => pixels[index * 4 + 3]) };
    } finally {
      cbgHost.dispose();
    }
    const removed = makeProvider("still,image.png\n", red);
    const overlay = SpriteTransactionTest.createMemoryWriteOverlay();
    const removedHost = new SpriteTransactionTest.ProjectHost(removed.provider, () => true, overlay);
    let retainedBackground;
    try {
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      await removedHost.graphics("cbgSetSprite", [str("still"), int(0), int(0), int(1)]);
      await removedHost.renderClientBackground(context, context, 1, 1, -1);
      const before = context.getImageData(0, 0, 1, 1).data[3];
      removed.freeze();
      SpriteTransactionTest.replaceMemoryWriteOverlay(overlay, new Map(), new Set(["resources/image.png"]));
      context.clearRect(0, 0, 1, 1);
      await removedHost.renderClientBackground(context, context, 1, 1, -1);
      retainedBackground = [before, context.getImageData(0, 0, 1, 1).data[3]];
    } finally {
      removed.thaw();
      removedHost.dispose();
    }
    const staged = makeProvider("still,image.png\n", red);
    const stagedHost = new SpriteTransactionTest.ProjectHost(staged.provider, () => true);
    let stagedBackground;
    try {
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      const draw = async () => {
        await stagedHost.renderClientBackground(context, context, 1, 1, -1);
        return [...context.getImageData(0, 0, 1, 1).data];
      };
      await stagedHost.graphics("cbgSetSprite", [str("still"), int(0), int(0), int(1)]);
      const before = await draw();
      staged.replace(blue);
      const transaction = await stagedHost.prepareResourceReload();
      const during = await draw();
      transaction.rollback();
      const rolledBack = await draw();
      const accepted = await stagedHost.prepareResourceReload();
      accepted.commit();
      const after = await draw();
      stagedBackground = { before, during, rolledBack, after };
    } finally { stagedHost.dispose(); }
    const retained = makeProvider("still,image.png,0,0,1,1\n", red);
    const retainedHost = new SpriteTransactionTest.ProjectHost(retained.provider, () => true);
    let disposedRefresh;
    try {
      const identity = (await retainedHost.spriteIdentity("still")).generation;
      await retainedHost.graphics("cbgSetSprite", [str("still"), int(0), int(0), int(1)], undefined, identity);
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      const draw = async () => {
        context.clearRect(0, 0, 1, 1);
        await retainedHost.renderClientBackground(context, context, 1, 1, -1);
        return [...context.getImageData(0, 0, 1, 1).data];
      };
      const before = await draw();
      await retainedHost.graphics("spriteDisposeAll", [int(1)]);
      retained.replace(blue);
      await retainedHost.reloadResources();
      disposedRefresh = [before, await draw()];
    } finally { retainedHost.dispose(); }

    let now = 1000;
    Object.defineProperty(globalThis, "performance", { configurable: true, value: { now: () => now } });
    const animated = makeProvider("walk,ANIME,1,1\nwalk,image.png,0,0,1,1,0,0,100\nwalk,image.png,0,0,1,1,0,0,100\n", red);
    const animatedHost = new SpriteTransactionTest.ProjectHost(animated.provider, () => true);
    let animationRefresh;
    try {
      await animatedHost.graphics("cbgSetSprite", [str("walk"), int(0), int(0), int(1)]);
      const transaction = await animatedHost.prepareResourceReload();
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      await animatedHost.renderClientBackground(context, context, 1, 1, -1);
      now = 1150;
      await animatedHost.renderClientBackground(context, context, 1, 1, -1);
      transaction.commit();
      const after = (await animatedHost.spriteImage("walk")).animationState();
      animationRefresh = after;
    } finally { animatedHost.dispose(); }
    const aliases = makeProvider("a,image.png,0,0,1,1\nb,IMAGE.PNG,0,0,1,1\n", red);
    const aliasHost = new SpriteTransactionTest.ProjectHost(aliases.provider, () => true);
    let aliasColor;
    try {
      await aliasHost.graphics("spriteGetColor", [str("a"), int(0), int(0)]);
      aliases.replace(blue);
      aliasColor = await aliasHost.graphics("spriteGetColor", [str("b"), int(0), int(0)]);
    } finally { aliasHost.dispose(); }
    const failed = makeProvider("still,image.png\n", red, true);
    const failedHost = new SpriteTransactionTest.ProjectHost(failed.provider, () => true);
    let failedRollback;
    try {
      const pending = failedHost.spriteImage("still");
      await failed.started;
      const transaction = await failedHost.prepareResourceReload();
      failed.failNext();
      failed.release();
      const first = await pending;
      transaction.rollback();
      await new Promise((resolve) => setTimeout(resolve, 0));
      const next = await failedHost.spriteImage("still");
      failedRollback = [first === null, next !== null];
    } finally { failed.release(); failedHost.dispose(); }
    return { pendingBefore, pendingAfter, mutation, positions, preserved, committed, sourceLifetime, transparentColors, cbg, retainedBackground, stagedBackground, disposedRefresh, animationRefresh, aliasColor, failedRollback };
  });

  assert.deepEqual(result.pendingBefore, { loaded: true, width: 1, image: true });
  assert.deepEqual(result.pendingAfter, { loaded: true, width: 1, image: true });
  assert.deepEqual(result.mutation, { early: "pending", loaded: true, width: 1 });
  assert.deepEqual(result.positions, { moved: 1, during: 7, after: 0, oldImage: 0 });
  assert.deepEqual(result.preserved, { still: true, animated: true, imageAvailable: true });
  assert.deepEqual(result.committed, { separate: true, same: true, available: true, color: 0xff0000 });
  assert.deepEqual(result.sourceLifetime, { before: 1, after: 1, map: 0xff0000, pixel: 0xffff0000, drawn: 0xffff0000 });
  assert.deepEqual(result.transparentColors, [0xaabbcc, 0xffffff]);
  assert.deepEqual(result.retainedBackground, [255, 255]);
  assert.deepEqual(result.disposedRefresh, [[255, 0, 0, 255], [255, 0, 0, 255]]);
  assert.deepEqual(result.animationRefresh, { index: 1, remaining: 50 });
  assert.equal(result.aliasColor, 0xffff0000);
  assert.deepEqual(result.failedRollback, [true, true]);
  assert.deepEqual(result.stagedBackground, {
    before: [255, 0, 0, 255], during: [255, 0, 0, 255],
    rolledBack: [255, 0, 0, 255], after: [0, 0, 255, 255],
  });
  assert.deepEqual(result.cbg.accepted, Array(33).fill(1));
  assert.deepEqual(result.cbg.visible, Array(33).fill(255));

  const limitedPage = await browser.newPage();
  await limitedPage.addScriptTag({ content: limitedBundle });
  const missingFrame = await limitedPage.evaluate(async () => {
    const originalNow = performance.now;
    let now = 1000;
    Object.defineProperty(performance, "now", { configurable: true, value: () => now });
    const image = async (color) => {
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      const data = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
      const padded = new Uint8Array(1000);
      padded.set(data);
      return padded;
    };
    const [red, yellow, blue] = await Promise.all([image("red"), image("yellow"), image("blue")]);
    const files = new Map([
      ["resources/sprites.csv", new TextEncoder().encode("AN,ANIME,1,1\nAN,one.png,0,0,1,1,0,0,100\nAN,two.png,0,0,1,1,0,0,100")],
      ["resources/one.png", red], ["resources/two.png", yellow],
    ]);
    const provider = {
      kind: "http", identity: "evicted-cbg-frame", writable: false,
      capabilities: { list: true, read: true, write: false, delete: false },
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") return [...files.keys()].map((name) => ({ path: name, directory: false }));
        return [];
      },
      async readFile(path) { return files.get(path) ?? null; },
      async writeFile() {}, async deleteFile() {},
    };
    const host = new LimitedSpriteTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const str = (value) => ({ type: "string", value });
    try {
      await host.graphics("cbgSetSprite", [str("AN"), int(0), int(0), int(-1)]);
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      await host.renderClientBackground(context, context, 1, 1, -1);
      const before = [...context.getImageData(0, 0, 1, 1).data];
      let planePublications = 0;
      const renderPlanes = () => host.renderClientBackgroundPlanes(
        [], 1, -1, () => true, new AbortController().signal,
        { width: 1, height: 1, scale: 1 }, 0, () => { planePublications += 1; },
      );
      await renderPlanes();
      files.set("resources/two.png", blue);
      const transaction = await host.prepareResourceReload();
      now += 150;
      const pendingDelay = await host.renderClientBackground(context, context, 1, 1, -1);
      const pending = [...context.getImageData(0, 0, 1, 1).data];
      const planeDelay = await renderPlanes();
      transaction.rollback();
      const rollbackDelay = await host.renderClientBackground(context, context, 1, 1, -1);
      const rollback = [...context.getImageData(0, 0, 1, 1).data];
      const accepted = await host.prepareResourceReload();
      accepted.commit();
      await host.renderClientBackground(context, context, 1, 1, -1);
      const after = [...context.getImageData(0, 0, 1, 1).data];
      return { before, pending, pendingDelay, rollback, rollbackDelay, after, planeDelay, planePublications };
    } finally {
      host.dispose();
      Object.defineProperty(performance, "now", { configurable: true, value: originalNow });
    }
  });
  assert.deepEqual(missingFrame, {
    before: [255, 0, 0, 255], pending: [255, 0, 0, 255], pendingDelay: 1000,
    rollback: [255, 0, 0, 255], rollbackDelay: 1000, after: [0, 0, 255, 255],
    planeDelay: 1000, planePublications: 1,
  });
} finally {
  await browser.close();
}
console.log("sprite transaction browser ok");
