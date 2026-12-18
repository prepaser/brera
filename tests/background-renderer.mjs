import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/background-test.mjs";
await build({
  stdin: {
    contents:
      'export { BackgroundRenderer } from "./web/runtime/background.ts"; export { HotReloadTransaction } from "./web/runtime/hot-reload-transaction.ts"; export { ClientBackgroundRenderer } from "./web/runtime/client-background.ts"; export { ClientBackgroundPlaneBudgetError } from "./web/runtime/project.ts";',
    resolveDir: process.cwd(),
    sourcefile: "background-test-entry.ts",
  },
  outfile,
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
});

const listeners = new Map();
globalThis.addEventListener = (name, listener) => listeners.set(name, listener);
globalThis.removeEventListener = (name, listener) => {
  if (listeners.get(name) === listener) listeners.delete(name);
};
globalThis.ResizeObserver = class {
  observe() {}
  disconnect() {}
};
const frames = new Map();
let frameId = 0;
globalThis.requestAnimationFrame = (callback) => {
  const id = ++frameId;
  frames.set(id, callback);
  queueMicrotask(() => {
    if (!frames.delete(id)) return;
    callback(performance.now());
  });
  return id;
};
globalThis.cancelAnimationFrame = (id) => frames.delete(id);
let bitmapId = 0;
const closed = [];
globalThis.fetch = async (url) => {
  if (url === "blob:unavailable") throw new TypeError("Failed to fetch");
  return { ok: true, blob: async () => new Blob() };
};
globalThis.createImageBitmap = async () => {
  const id = ++bitmapId;
  return { id, width: 1, height: 1, close: () => closed.push(id) };
};

const classes = new Set();
const consoleElement = {
  classList: {
    toggle(name, enabled) {
      if (enabled) classes.add(name);
      else classes.delete(name);
    },
  },
  getBoundingClientRect: () => ({ left: 10, top: 20, width: 200, height: 100 }),
};
const playfield = {
  getBoundingClientRect: () => ({ left: 0, top: 0, width: 300, height: 200 }),
};
const draws = [];
let alpha = 1;
const context = {
  setTransform() {},
  clearRect() {
    draws.length = 0;
  },
  save() {},
  restore() {},
  set globalAlpha(value) {
    alpha = value;
  },
  drawImage(bitmap, ...geometry) {
    draws.push({ id: bitmap.id, alpha, geometry });
  },
};
const canvas = {
  style: {},
  width: 0,
  height: 0,
  getContext: () => context,
};
const sprites = {
  A: {
    name: "A",
    url: "blob:a",
    baseWidth: 100,
    baseHeight: 100,
    x: 0,
    y: 0,
    width: 100,
    height: 100,
  },
  B: {
    name: "B",
    url: "blob:b",
    baseWidth: 100,
    baseHeight: 100,
    x: 10,
    y: 5,
    width: 50,
    height: 25,
  },
  unavailable: {
    name: "unavailable",
    url: "blob:unavailable",
    baseWidth: 100,
    baseHeight: 100,
    x: 0,
    y: 0,
    width: 100,
    height: 100,
  },
};

const { BackgroundRenderer, HotReloadTransaction, ClientBackgroundRenderer, ClientBackgroundPlaneBudgetError } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`
);
const renderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async (name) => sprites[name.toUpperCase()] ?? null,
);
await renderer.set("a", 1n, 128n);
await renderer.set("B", 2n, 255n);
await renderer.set("A", 0n, -1n);
await renderer.set("missing", 9n, 255n);
await renderer.set("unavailable", 9n, 255n);

assert.equal(classes.has("has-background-images"), true);
assert.deepEqual(
  draws.map(({ id, alpha: value }) => [id, value]),
  [
    [2, 1],
    [1, 128 / 255],
    [3, 0],
  ],
);
assert.deepEqual(draws[0].geometry, [20, 10, 100, 50]);
assert.deepEqual(draws[1].geometry, [0, 0, 200, 200]);
assert.deepEqual(canvas.style, {
  left: "10px",
  top: "20px",
  width: "200px",
  height: "100px",
});

renderer.remove("a");
assert.deepEqual(closed, [1]);
assert.deepEqual(
  draws.map(({ id }) => id),
  [2, 3],
);
assert.throws(() => renderer.remove("missing"), /not active/);
renderer.clear();
assert.deepEqual(closed, [1, 2, 3]);
assert.equal(classes.has("has-background-images"), false);
assert.deepEqual(draws, []);
renderer.dispose();
assert.equal(listeners.size, 0);

const priorBitmapId = bitmapId;
const priorClosed = [...closed];
const replayAbortRenderer = new BackgroundRenderer(canvas, consoleElement, playfield, async () => sprites.A);
await replayAbortRenderer.set("A", 0n, 255n);
const originalBitmap = globalThis.createImageBitmap;
let releaseReplayBitmap;
let lateReplayBitmapClosed = false;
globalThis.createImageBitmap = () => new Promise((resolve) => {
  releaseReplayBitmap = () => resolve({ close: () => { lateReplayBitmapClosed = true; } });
});
const replayAbort = new AbortController();
const pendingReplay = replayAbortRenderer.beginReplay(replayAbort.signal);
const replayAbortReason = new Error("background replay cancelled");
replayAbort.abort(replayAbortReason);
await assert.rejects(pendingReplay, (error) => error === replayAbortReason);
releaseReplayBitmap();
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(lateReplayBitmapClosed, true);
assert.equal(classes.has("has-background-images"), true);
globalThis.createImageBitmap = originalBitmap;
replayAbortRenderer.dispose();
bitmapId = priorBitmapId;
closed.splice(0, closed.length, ...priorClosed);

let releaseFetch;
const callerAbortRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async () => sprites.A,
);
const previousFetch = globalThis.fetch;
globalThis.fetch = (_url, { signal } = {}) => new Promise((resolve, reject) => {
  releaseFetch = () => resolve({ ok: true, blob: async () => new Blob() });
  signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
});
const callerAbort = new AbortController();
const callerAbortSet = callerAbortRenderer.set(
  "A",
  0n,
  255n,
  () => true,
  callerAbort.signal,
);
while (!releaseFetch) await new Promise((resolve) => setTimeout(resolve, 0));
const callerAbortReason = new Error("background caller aborted");
callerAbort.abort(callerAbortReason);
await assert.rejects(callerAbortSet, (error) => error === callerAbortReason);
releaseFetch();
callerAbortRenderer.dispose();
globalThis.fetch = previousFetch;

let resolveLate;
const lateSprite = new Promise((resolve) => {
  resolveLate = resolve;
});
const lateRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  () => lateSprite,
);
const lateSet = lateRenderer.set("late", 0n, 255n);
lateRenderer.dispose();
resolveLate({
  name: "late",
  url: "blob:late",
  baseWidth: 1,
  baseHeight: 1,
  x: 0,
  y: 0,
  width: 1,
  height: 1,
});
await lateSet;
assert.equal(classes.has("has-background-images"), false);
assert.equal(bitmapId, 3);

let finishBitmap;
globalThis.createImageBitmap = () =>
  new Promise((resolve) => {
    finishBitmap = () => {
      const id = ++bitmapId;
      resolve({ id, width: 1, height: 1, close: () => closed.push(id) });
    };
  });
const decodingRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async () => ({
    name: "decoding",
    url: "blob:decoding",
    baseWidth: 1,
    baseHeight: 1,
    x: 0,
    y: 0,
    width: 1,
    height: 1,
  }),
);
const decodingSet = decodingRenderer.set("decoding", 0n, 255n);
while (!finishBitmap) await new Promise((resolve) => setTimeout(resolve, 0));
decodingRenderer.dispose();
finishBitmap();
await decodingSet;
assert.equal(classes.has("has-background-images"), false);
assert.deepEqual(closed, [1, 2, 3, 4]);

globalThis.createImageBitmap = async () => {
  const id = ++bitmapId;
  return { id, width: 1, height: 1, close: () => closed.push(id) };
};
const reloadRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async (name) => sprites[name.toUpperCase()] ?? null,
);
await reloadRenderer.set("A", 0n, 255n);
let finishReloadBitmap;
globalThis.createImageBitmap = () => new Promise((resolve) => {
  finishReloadBitmap = () => {
    const id = ++bitmapId;
    resolve({ id, width: 1, height: 1, close: () => closed.push(id) });
  };
});
const racingReload = reloadRenderer.reloadResources();
while (!finishReloadBitmap) await new Promise((resolve) => setTimeout(resolve, 0));
reloadRenderer.clear();
finishReloadBitmap();
assert.equal(await racingReload, false);
assert.deepEqual(closed.slice(-2), [5, 6]);
reloadRenderer.dispose();

globalThis.createImageBitmap = async () => {
  const id = ++bitmapId;
  return { id, width: 1, height: 1, close: () => closed.push(id) };
};
const transactionalRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async () => sprites.A,
);
await transactionalRenderer.set("A", 0n, 255n);
const previousBitmap = draws.at(-1).id;
const resourceTransaction = new HotReloadTransaction();
const host = {
  async prepareResourceReload() {
    return {
      current: () => true,
      commit() { throw new Error("font registration failed"); },
      rollback() {},
    };
  },
};
assert.ok(await resourceTransaction.prepareResources({ host, backgrounds: transactionalRenderer }, {}, new AbortController().signal));
assert.equal(draws.at(-1).id, previousBitmap);
const closedBeforeRollback = closed.length;
assert.throws(() => resourceTransaction.commitResources(), /font registration failed/);
await resourceTransaction.rollback();
assert.equal(closed.length, closedBeforeRollback + 1);
assert.equal(closed.includes(previousBitmap), false);
assert.equal(draws.at(-1).id, previousBitmap);
transactionalRenderer.dispose();
assert.equal(closed.includes(previousBitmap), true);

const postPrepareRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async () => sprites.A,
);
await postPrepareRenderer.set("A", 0n, 255n);
const postPrepareController = new AbortController();
const postPrepareTransaction = await postPrepareRenderer.prepareResourceReload(
  postPrepareController.signal,
);
postPrepareController.abort(new Error("background reload committed too late"));
assert.equal(postPrepareTransaction?.current(), false);
assert.equal(postPrepareTransaction?.commit(), false);
postPrepareRenderer.dispose();

let finishCancelledReloadBitmap;
const cancelledReloadRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async () => sprites.A,
);
globalThis.createImageBitmap = async () => {
  const id = ++bitmapId;
  return { id, width: 1, height: 1, close: () => closed.push(id) };
};
await cancelledReloadRenderer.set("A", 0n, 255n);
const cancelledReloadBitmap = draws.at(-1).id;
globalThis.createImageBitmap = () => new Promise((resolve) => {
  finishCancelledReloadBitmap = () => {
    const id = ++bitmapId;
    resolve({ id, width: 1, height: 1, close: () => closed.push(id) });
  };
});
const cancelledReloadController = new AbortController();
const cancelledReloadReason = new Error("background reload cancelled");
const cancelledReloadPromise = cancelledReloadRenderer.prepareResourceReload(
  cancelledReloadController.signal,
);
while (!finishCancelledReloadBitmap) await new Promise((resolve) => setTimeout(resolve, 0));
cancelledReloadController.abort(cancelledReloadReason);
await assert.rejects(
  cancelledReloadPromise,
  (error) => error === cancelledReloadReason,
);
finishCancelledReloadBitmap();
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(draws.at(-1).id, cancelledReloadBitmap);
assert.ok(closed.includes(bitmapId));
cancelledReloadRenderer.dispose();

let finishInvalidBitmap;
globalThis.createImageBitmap = () => new Promise((resolve) => {
  finishInvalidBitmap = () => {
    const id = ++bitmapId;
    resolve({ id, width: 1, height: 1, close: () => closed.push(id) });
  };
});
const invalidRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async () => sprites.A,
);
let current = true;
const invalidSet = invalidRenderer.set("A", 0n, 255n, () => current);
while (!finishInvalidBitmap) await new Promise((resolve) => setTimeout(resolve, 0));
current = false;
const closedBeforeInvalidation = closed.length;
finishInvalidBitmap();
await invalidSet;
assert.equal(closed.length, closedBeforeInvalidation + 1);
assert.equal(classes.has("has-background-images"), false);
invalidRenderer.dispose();

globalThis.createImageBitmap = async () => {
  const id = ++bitmapId;
  return { id, width: 1, height: 1, close: () => closed.push(id) };
};
const replayRenderer = new BackgroundRenderer(canvas, consoleElement, playfield, async (name) => sprites[name.toUpperCase()] ?? null);
await replayRenderer.set("A", 2n, 128n);
await replayRenderer.set("B", 1n, 255n);
const originalDrawing = draws.map(({ alpha, geometry }) => ({ alpha, geometry }));
const replayTransaction = await replayRenderer.beginReplay();
replayRenderer.clear();
await replayRenderer.set("B", 0n, 255n);
const replayBitmap = draws[0].id;
replayTransaction.rollback();
assert.equal(closed.includes(replayBitmap), true);
assert.deepEqual(draws.map(({ alpha, geometry }) => ({ alpha, geometry })), originalDrawing);
const restoredBitmaps = draws.map(({ id }) => id);
const committedReplay = await replayRenderer.beginReplay();
const pendingCopies = bitmapId;
committedReplay.commit();
assert.ok(closed.includes(pendingCopies));
assert.ok(restoredBitmaps.every((id) => !closed.includes(id)));
replayRenderer.dispose();
assert.ok(restoredBitmaps.every((id) => closed.includes(id)));

let finishClientRender;
const clientClasses = new Set();
const islandStyle = {};
const clientConsole = {
  clientWidth: 200,
  clientHeight: 100,
  clientLeft: 2,
  clientTop: 3,
  dataset: {},
  title: "",
  parentElement: {
    querySelector: (selector) => selector === ".console-island" ? { style: islandStyle } : null,
  },
  getBoundingClientRect: () => ({ left: 25, top: 37, width: 204, height: 106 }),
  classList: {
    toggle(name, enabled) {
      if (enabled) clientClasses.add(name);
      else clientClasses.delete(name);
    },
    remove(name) {
      clientClasses.delete(name);
    },
  },
  removeAttribute(name) {
    if (name === "title") this.title = "";
  },
};
const clientContext = {
  setTransform() {},
  clearRect() {},
  drawImage() {
    clientDraws += 1;
  },
};
let clientDraws = 0;
const clientCanvasParent = {
  getBoundingClientRect: () => ({ left: 5, top: 7 }),
};
const clientCanvas = {
  style: {},
  parentElement: clientCanvasParent,
  width: 0,
  height: 0,
  getContext: () => clientContext,
};
globalThis.getComputedStyle = () => ({
  padding: "0px",
  fontFamily: "Configured Mono",
  fontSize: "23px",
  fontStyle: "normal",
  fontWeight: "400",
  lineHeight: "29px",
  letterSpacing: "1px",
  color: "rgb(1, 2, 3)",
});
const clientHost = {
  setClientBackgroundInvalidator() {},
  clientBackgroundTooltip: (button) => `button ${button}`,
  clientBackgroundButtonAt: () => 42,
  renderClientBackground: (_back, _front, _width, _height, _selected, current) =>
    new Promise((resolve) => {
      finishClientRender = () => {
        if (current()) clientContext.drawImage();
        resolve(null);
      };
    }),
  hasClientBackgroundBehind: () => true,
  hasClientBackground: () => true,
};
const clientRenderer = new ClientBackgroundRenderer(
  clientCanvas,
  clientCanvas,
  clientConsole,
  clientHost,
);
clientRenderer.select(7);
assert.equal(clientRenderer.buttonAt(-1, 5), -1);
assert.equal(clientRenderer.buttonAt(200, 5), -1);
assert.equal(clientRenderer.buttonAt(5, 100), -1);
assert.equal(clientRenderer.buttonAt(199, 99), 42);
const clientReplay = clientRenderer.beginReplay();
clientRenderer.select(9);
clientReplay.rollback();
assert.equal(clientConsole.title, "button 7");
assert.deepEqual(clientCanvas.style, {
  left: "22px",
  top: "33px",
  right: "auto",
  bottom: "auto",
  width: "200px",
  height: "100px",
});
assert.deepEqual(islandStyle, {
  left: "22px",
  top: "33px",
  right: "auto",
  bottom: "auto",
  width: "200px",
  height: "100px",
  boxSizing: "border-box",
  padding: "0px",
  fontFamily: "Configured Mono",
  fontSize: "23px",
  fontStyle: "normal",
  fontWeight: "400",
  lineHeight: "29px",
  letterSpacing: "1px",
  color: "rgb(1, 2, 3)",
});
while (!finishClientRender) await new Promise((resolve) => setTimeout(resolve, 0));
clientRenderer.dispose();
finishClientRender();
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(clientClasses.has("has-client-background"), false);
assert.equal(clientConsole.dataset.clientBackgroundActive, undefined);
assert.equal(clientDraws, 0);

let invalidateStaleClient;
let finishStaleClientRender;
let staleClientDraws = 0;
let staleClientRenders = 0;
const staleClientHost = {
  setClientBackgroundInvalidator(callback) {
    invalidateStaleClient = callback;
  },
  clientBackgroundTooltip: () => "",
  clientBackgroundButtonAt: () => -1,
  renderClientBackground: (_back, _front, _width, _height, _selected, current) => {
    staleClientRenders += 1;
    if (staleClientRenders > 1) return Promise.resolve(null);
    return new Promise((resolve) => {
      finishStaleClientRender = () => {
        if (current()) staleClientDraws += 1;
        resolve(null);
      };
    });
  },
  hasClientBackgroundBehind: () => false,
  hasClientBackground: () => false,
};
const staleClientRenderer = new ClientBackgroundRenderer(
  clientCanvas,
  clientCanvas,
  clientConsole,
  staleClientHost,
);
while (!finishStaleClientRender) await new Promise((resolve) => setTimeout(resolve, 0));
invalidateStaleClient(true);
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(staleClientRenders, 2);
finishStaleClientRender();
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(staleClientDraws, 0);
assert.equal(staleClientRenders, 2);
staleClientRenderer.dispose();

const originalSetTimeout = globalThis.setTimeout;
const originalClearTimeout = globalThis.clearTimeout;
const timers = new Map();
let timerId = 0;
globalThis.setTimeout = (callback, delay) => {
  const id = ++timerId;
  timers.set(id, { callback, delay });
  return id;
};
globalThis.clearTimeout = (id) => timers.delete(id);
let invalidateClient;
let timedRenders = 0;
const timedHost = {
  setClientBackgroundInvalidator(callback) {
    invalidateClient = callback;
  },
  clientBackgroundTooltip: () => "",
  clientBackgroundButtonAt: () => -1,
  renderClientBackground: async () => { timedRenders += 1; return 125; },
  hasClientBackgroundBehind: () => false,
  hasClientBackground: () => true,
};
const timedRenderer = new ClientBackgroundRenderer(
  clientCanvas,
  clientCanvas,
  clientConsole,
  timedHost,
);
await Promise.resolve();
await Promise.resolve();
assert.deepEqual([...timers.values()].map(({ delay }) => delay), [125]);
invalidateClient();
await Promise.resolve();
await Promise.resolve();
assert.deepEqual([...timers.values()].map(({ delay }) => delay), [125]);
timedRenderer.setRedraw(false);
timedRenderer.setInputWait(true, null);
await timedRenderer.present();
assert.equal(timers.size, 0);
const beforeHover = timedRenders;
timedRenderer.select(7);
await Promise.resolve();
await Promise.resolve();
assert.equal(timedRenders, beforeHover + 1);
assert.equal(timers.size, 0);
timedRenderer.setInputWait(true, 25);
await timedRenderer.present();
assert.deepEqual([...timers.values()].map(({ delay }) => delay), [25]);
invalidateClient();
assert.deepEqual([...timers.values()].map(({ delay }) => delay), [25]);
const [animationId, animation] = [...timers.entries()][0];
const beforeAnimation = timedRenders;
timers.delete(animationId);
animation.callback();
await Promise.resolve();
await Promise.resolve();
assert.equal(timedRenders, beforeAnimation + 1);
assert.deepEqual([...timers.values()].map(({ delay }) => delay), [25]);
timedRenderer.setInputWait(false);
assert.equal(timers.size, 0);
timedRenderer.setInputWait(true, null);
const beforeExit = timedRenders;
timedRenderer.select(8);
timedRenderer.setInputWait(false);
await Promise.resolve();
await Promise.resolve();
assert.equal(timedRenders, beforeExit);
timedRenderer.dispose();
assert.equal(timers.size, 0);
const retryRenderer = new ClientBackgroundRenderer(clientCanvas, clientCanvas, clientConsole, {
  ...timedHost,
  renderClientBackground: async () => -1,
  hasClientBackgroundBehind: () => true,
});
await Promise.resolve();
await Promise.resolve();
assert.deepEqual([...timers.values()].map(({ delay }) => delay), [1]);
assert.equal(clientClasses.has("has-client-background"), false);
assert.equal(clientConsole.dataset.clientBackgroundActive, undefined);
retryRenderer.dispose();
assert.equal(timers.size, 0);
globalThis.setTimeout = originalSetTimeout;
globalThis.clearTimeout = originalClearTimeout;

const division = { dataset: { depth: "-1" }, style: {} };
const budgetConsole = { ...clientConsole, querySelectorAll: () => [division] };
const scales = [];
let presentationFailure = false;
const presentationErrors = [];
const budgetRenderer = new ClientBackgroundRenderer(clientCanvas, clientCanvas, budgetConsole, {
  ...timedHost,
  renderClientBackgroundPlanes: async (_depths, _width, _height, _selected, _current, _signal, frame) => {
    scales.push(frame.scale);
    if (presentationFailure) throw new Error("decode failed");
    if (frame.scale > 0.8) throw new ClientBackgroundPlaneBudgetError();
    return null;
  },
}, (error) => presentationErrors.push(error.message));
await new Promise((resolve) => setImmediate(resolve));
assert.deepEqual(scales, [1, 0.8]);
await budgetRenderer.present();
assert.equal(scales.at(-1), 0.8);
presentationFailure = true;
await assert.rejects(budgetRenderer.present(), /decode failed/);
assert.deepEqual(presentationErrors, ["decode failed"]);
budgetRenderer.dispose();

let invalidateFailedClient;
let failClientRender = false;
let hasBehind = true;
const failureHost = {
  setClientBackgroundInvalidator(callback) {
    invalidateFailedClient = callback;
  },
  clientBackgroundTooltip: () => "",
  clientBackgroundButtonAt: () => -1,
  renderClientBackground: async () => {
    if (failClientRender) throw new Error("temporary image decode failure");
    return null;
  },
  hasClientBackgroundBehind: () => hasBehind,
  hasClientBackground: () => hasBehind,
};
const failureRenderer = new ClientBackgroundRenderer(clientCanvas, clientCanvas, clientConsole, failureHost);
await new Promise((resolve) => setImmediate(resolve));
assert.equal(clientClasses.has("has-client-background"), true);
assert.equal(clientConsole.dataset.clientBackgroundActive, "true");
hasBehind = false;
failClientRender = true;
invalidateFailedClient();
await new Promise((resolve) => setImmediate(resolve));
assert.equal(clientClasses.has("has-client-background"), true);
assert.equal(clientConsole.dataset.clientBackgroundActive, "true");
failClientRender = false;
invalidateFailedClient();
await new Promise((resolve) => setImmediate(resolve));
assert.equal(clientClasses.has("has-client-background"), false);
assert.equal(clientConsole.dataset.clientBackgroundActive, undefined);
failureRenderer.dispose();

globalThis.createImageBitmap = async () => {
  const id = ++bitmapId;
  return { id, width: 1, height: 1, close: () => closed.push(id) };
};
const boundedRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async () => sprites.A,
);
for (let index = 0; index < 64; index += 1) {
  await boundedRenderer.set("A", index, 255);
}
await assert.rejects(
  boundedRenderer.set("A", 65, 255),
  /background image layer limit/,
);
const closedBeforeBoundedDispose = closed.length;
boundedRenderer.dispose();
assert.equal(closed.length, closedBeforeBoundedDispose + 64);

globalThis.createImageBitmap = async () => {
  const id = ++bitmapId;
  return { id, width: 8192, height: 8192, close: () => closed.push(id) };
};
const oversizedRenderer = new BackgroundRenderer(
  canvas,
  consoleElement,
  playfield,
  async () => sprites.A,
);
const closedBeforeOversized = closed.length;
await assert.rejects(
  oversizedRenderer.set("A", 0, 255),
  /background image pixel limit/,
);
assert.equal(closed.length, closedBeforeOversized + 1);
assert.equal(classes.has("has-background-images"), false);
oversizedRenderer.dispose();
console.log("background renderer ok");
