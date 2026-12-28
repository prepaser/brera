import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { createServer } from "node:http";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const settingsBundle = "build/runtime/settings-store-browser.js";
const settingsControllerBundle = "build/runtime/settings-controller-browser.js";
await build({
  stdin: {
    contents: 'export * from "./web/runtime/settings-store.ts";',
    resolveDir: process.cwd(),
    sourcefile: "settings-store-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraSettingsStoreTest",
  platform: "browser",
  outfile: settingsBundle,
});
await build({
  stdin: {
    contents: 'export * from "./web/runtime/settings-ui.ts"; export { flushSettingsWrites } from "./web/runtime/settings-store.ts";',
    resolveDir: process.cwd(),
    sourcefile: "settings-controller-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraSettingsControllerTest",
  platform: "browser",
  outfile: settingsControllerBundle,
});

const browser = await launchChromium();
try {
  const nativeValues = new Map();
  let nativeEpoch = 0;
  const nativeSequences = new Map();
  const nativeHold = { value: null, entered: null, release: null };
  const html = await readFile("brera.html");
  const servers = [0, 1].map(() => createServer((_request, response) => {
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    response.end(html);
  }));
  await Promise.all(servers.map((server) => new Promise((resolve) => server.listen(0, "127.0.0.1", resolve))));
  const nativeUrls = servers.map((server) => `http://127.0.0.1:${server.address().port}/`);
  const nativePage = await browser.newPage();
  await nativePage.exposeFunction("breraNativeReadSettings", async (key, nonce) => {
    assert.match(nonce, /^native-/);
    return nativeValues.get(key) ?? "";
  });
  await nativePage.exposeFunction("breraNativeBeginSettingsWriter", async (nonce) => {
    assert.match(nonce, /^native-/);
    nativeEpoch += 1;
    return nativeEpoch;
  });
  await nativePage.exposeFunction("breraNativeWriteSettings", async (key, value, epoch, sequence, nonce) => {
    assert.match(nonce, /^native-/);
    if (value === nativeHold.value) {
      nativeHold.entered?.();
      await new Promise(resolve => { nativeHold.release = resolve; });
    }
    const current = nativeSequences.get(key) ?? { epoch: 0, sequence: 0 };
    if (epoch > current.epoch || epoch === current.epoch && sequence > current.sequence) {
      nativeSequences.set(key, { epoch, sequence });
      nativeValues.set(key, value);
    }
  });
  await nativePage.exposeFunction("breraNativeCompareSettings", async (key, expected, value, epoch, sequence, nonce) => {
    assert.match(nonce, /^native-/);
    if ((nativeValues.get(key) ?? "") !== expected) return false;
    const current = nativeSequences.get(key) ?? { epoch: 0, sequence: 0 };
    if (epoch < current.epoch || epoch === current.epoch && sequence <= current.sequence) return false;
    nativeSequences.set(key, { epoch, sequence });
    nativeValues.set(key, value);
    return true;
  });
  async function installNativeSettings(page, nonce) {
    await page.evaluate((currentNonce) => {
      globalThis.__BRERA_DESKTOP_NONCE__ = currentNonce;
      globalThis.breraDesktopReadSettings = (key, valueNonce) =>
        globalThis.breraNativeReadSettings(key, valueNonce);
      globalThis.breraDesktopBeginSettingsWriter = (valueNonce) =>
        globalThis.breraNativeBeginSettingsWriter(valueNonce);
      globalThis.breraDesktopWriteSettings = (key, value, epoch, sequence, valueNonce) =>
        globalThis.breraNativeWriteSettings(key, value, epoch, sequence, valueNonce);
      globalThis.breraDesktopCompareSettings = (key, expected, value, epoch, sequence, valueNonce) =>
        globalThis.breraNativeCompareSettings(key, expected, value, epoch, sequence, valueNonce);
    }, nonce);
    await page.addScriptTag({ path: settingsBundle });
  }
  await nativePage.goto(nativeUrls[0]);
  await installNativeSettings(nativePage, "native-a");
  const nativeWrite = await nativePage.evaluate(async () => {
    const data = Uint8Array.of(1, 2, 3, 4).buffer;
    await BreraSettingsStoreTest.writeSettings({ mode: "file", file: { name: "font.ttf", data } }, "font");
    await BreraSettingsStoreTest.writeSettings({ quickSaveMode: "browser", showConsoleSize: true }, "runtime");
    return true;
  });
  assert.equal(nativeWrite, true);
  nativeValues.set("font-legacy", JSON.stringify({ mode: "file", file: { name: "font.ttf", data: { __breraArrayBuffer: "AQIDBA==" } } }));
  const retainedFont = await nativePage.evaluate(async () => {
    const original = globalThis.btoa;
    let encodes = 0;
    globalThis.btoa = (data) => { encodes += 1; return original(data); };
    try {
      const restored = await BreraSettingsStoreTest.readSettingsStrict("font-legacy");
      BreraSettingsStoreTest.cacheImmutableNativeSettingsBuffer(restored.file.data);
      await BreraSettingsStoreTest.writeSettings({ ...restored, mode: "game" }, "font-legacy");
      await BreraSettingsStoreTest.writeSettings({ ...restored, mode: "builtin" }, "font-legacy");
      const legacyEncodes = encodes;
      const fresh = Uint8Array.of(5, 6, 7).buffer;
      BreraSettingsStoreTest.cacheImmutableNativeSettingsBuffer(fresh);
      await BreraSettingsStoreTest.writeSettings({ data: fresh }, "font-new");
      await BreraSettingsStoreTest.writeSettings({ data: fresh, mode: "game" }, "font-new");
      const freshEncodes = encodes - legacyEncodes;
      const mutable = Uint8Array.of(1).buffer;
      await BreraSettingsStoreTest.writeSettings({ data: mutable }, "mutable");
      new Uint8Array(mutable)[0] = 2;
      await BreraSettingsStoreTest.writeSettings({ data: mutable }, "mutable");
      const read = await BreraSettingsStoreTest.readSettingsStrict("mutable");
      return { legacyEncodes, freshEncodes, mutableByte: new Uint8Array(read.data)[0] };
    } finally { globalThis.btoa = original; }
  });
  assert.deepEqual(retainedFont, { legacyEncodes: 0, freshEncodes: 1, mutableByte: 2 });
  assert.equal(JSON.parse(nativeValues.get("font-legacy")).file.data.__breraArrayBuffer, "AQIDBA==");
  const ordering = await nativePage.evaluate(async () => {
    const original = globalThis.breraDesktopWriteSettings;
    const writes = [];
    const dispatched = [];
    let release;
    let entered;
    const started = new Promise(resolve => { entered = resolve; });
    globalThis.breraDesktopWriteSettings = async (key, encoded) => {
      const value = JSON.parse(encoded);
      dispatched.push([key, value]);
      if (value === "first") {
        entered();
        await new Promise(resolve => { release = resolve; });
      }
      if (value === "reject") throw new Error("forced write failure");
      writes.push([key, value]);
    };
    try {
      const first = BreraSettingsStoreTest.writeSettings("first", "ordered");
      await started;
      const second = BreraSettingsStoreTest.writeSettings("second", "ordered");
      await BreraSettingsStoreTest.writeSettings("independent", "other");
      const whileHeld = [...writes];
      release();
      await Promise.all([first, second]);
      const rejected = BreraSettingsStoreTest.writeSettings("reject", "ordered").catch(() => "rejected");
      await BreraSettingsStoreTest.writeSettings("recovered", "ordered");
      return { whileHeld, dispatched, writes, rejected: await rejected };
    } finally {
      globalThis.breraDesktopWriteSettings = original;
    }
  });
  assert.deepEqual(ordering.dispatched, [["ordered", "first"], ["ordered", "second"], ["other", "independent"], ["ordered", "reject"], ["ordered", "recovered"]]);
  assert.deepEqual(ordering.whileHeld, [["ordered", "second"], ["other", "independent"]]);
  assert.deepEqual(ordering.writes, [["ordered", "second"], ["other", "independent"], ["ordered", "first"], ["ordered", "recovered"]]);
  assert.equal(ordering.rejected, "rejected");
  const flushed = await nativePage.evaluate(async () => {
    const original = globalThis.breraDesktopWriteSettings;
    const writes = [];
    let release;
    let enteredResolve;
    const entered = new Promise((resolve) => { enteredResolve = resolve; });
    globalThis.breraDesktopWriteSettings = async (key, encoded) => {
      const value = JSON.parse(encoded);
      writes.push([key, value]);
      if (value === "held") {
        enteredResolve();
        await new Promise((resolve) => { release = resolve; });
      }
    };
    try {
      const first = BreraSettingsStoreTest.writeSettings("held", "flush");
      await entered;
      const second = BreraSettingsStoreTest.writeSettings("queued", "flush");
      const draining = BreraSettingsStoreTest.flushSettingsWrites();
      await Promise.resolve();
      const whileHeld = [...writes];
      release();
      await Promise.all([first, second, draining]);
      return { whileHeld, writes };
    } finally {
      globalThis.breraDesktopWriteSettings = original;
    }
  });
  assert.deepEqual(flushed.whileHeld, [["flush", "held"], ["flush", "queued"]]);
  assert.deepEqual(flushed.writes, [["flush", "held"], ["flush", "queued"]]);
  const flushFailure = await nativePage.evaluate(async () => {
    const original = globalThis.breraDesktopWriteSettings;
    globalThis.breraDesktopWriteSettings = async () => { throw new Error("forced flush failure"); };
    try {
      BreraSettingsStoreTest.writeSettings("failure", "flush-failure");
      await BreraSettingsStoreTest.flushSettingsWrites();
      return "resolved";
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    } finally {
      globalThis.breraDesktopWriteSettings = original;
    }
  });
  assert.equal(flushFailure, "forced flush failure");
  nativeHold.value = JSON.stringify("old");
  const enteredNativeHold = new Promise(resolve => { nativeHold.entered = resolve; });
  const oldPageWrite = nativePage.evaluate(() => {
    globalThis.__oldSettingsWrite = BreraSettingsStoreTest.writeSettings("old", "reload");
  });
  await enteredNativeHold;
  await nativePage.goto(nativeUrls[1]);
  await installNativeSettings(nativePage, "native-b");
  await nativePage.evaluate(() => BreraSettingsStoreTest.writeSettings("latest", "reload"));
  nativeHold.release?.();
  await oldPageWrite.catch(() => undefined);
  nativeHold.value = null;
  assert.equal(JSON.parse(nativeValues.get("reload")), "latest");
  assert.deepEqual(
    await nativePage.evaluate(async () => {
      const value = await BreraSettingsStoreTest.readSettings("font");
      const runtime = await BreraSettingsStoreTest.readSettings("runtime");
      return {
        mode: value?.mode,
        name: value?.file?.name,
        data: [...new Uint8Array(value.file.data)],
        quickSaveMode: runtime?.quickSaveMode,
        showConsoleSize: runtime?.showConsoleSize,
      };
    }),
    { mode: "file", name: "font.ttf", data: [1, 2, 3, 4], quickSaveMode: "browser", showConsoleSize: true },
  );
  nativeValues.set("brera.settings", JSON.stringify({ quickSaveMode: "browser" }));
  await nativePage.evaluate(() => localStorage.setItem("brera.settings", JSON.stringify({ quickSaveMode: "session" })));
  await nativePage.addScriptTag({ path: settingsControllerBundle });
  assert.equal(
    await nativePage.evaluate(async () => {
      const quickMode = document.createElement("select");
      for (const value of ["auto", "project", "session", "browser"]) {
        const option = document.createElement("option");
        option.value = value;
        quickMode.append(option);
      }
      document.body.append(quickMode);
      const controller = BreraSettingsControllerTest.createSettingsController(
        { quickMode, memoryOnly: null, debugMode: null, maxConsoleLines: null,
          rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
          inputCollapsed: null, maximizeConsoleHeight: null, showConsoleSize: null },
        { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
          applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
          getInputCollapsed() { return false; }, setInputCollapsed() {} },
      );
      await controller.restore();
      return quickMode.value;
    }),
    "browser",
  );
  const nativeClock = await nativePage.evaluate(async () => {
    const original = {
      read: globalThis.breraDesktopReadSettings,
      write: globalThis.breraDesktopWriteSettings,
      compare: globalThis.breraDesktopCompareSettings,
      now: Date.now,
    };
    let stored = JSON.stringify({ savedAt: 1000, quickSaveMode: "auto" });
    let sequence = 0;
    let compareCalls = 0;
    let readGate = null;
    let compareGate = null;
    const within = async (promise) => {
      let timer;
      try {
        return await Promise.race([promise, new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("settings operation timed out")), 5000); })]);
      } finally {
        clearTimeout(timer);
      }
    };
    const gate = () => {
      let release;
      let signal;
      const wait = new Promise(resolve => { release = resolve; });
      const entered = new Promise(resolve => { signal = resolve; });
      return { wait, entered, release, signal };
    };
    globalThis.breraDesktopReadSettings = async () => {
      const held = readGate;
      const observed = stored;
      readGate = null;
      if (held) { held.signal(); await held.wait; }
      return observed;
    };
    globalThis.breraDesktopWriteSettings = async (_key, value) => { stored = value; };
    globalThis.breraDesktopCompareSettings = async (_key, expected, value, _epoch, nextSequence) => {
      compareCalls += 1;
      const held = compareGate;
      compareGate = null;
      if (held) { held.signal(); await held.wait; }
      if (stored !== expected || nextSequence <= sequence) return false;
      sequence = nextSequence;
      stored = value;
      return true;
    };
    const create = () => {
      const quickMode = document.createElement("select");
      for (const value of ["auto", "project", "session", "browser"]) {
        const option = document.createElement("option");
        option.value = value;
        quickMode.append(option);
      }
      const controller = BreraSettingsControllerTest.createSettingsController(
        { quickMode, memoryOnly: null, debugMode: null, maxConsoleLines: null,
          rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
          maximizeConsoleHeight: null, showConsoleSize: null },
        { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
          applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
          getInputCollapsed() { return false; }, setInputCollapsed() {} },
      );
      return { quickMode, controller };
    };
    try {
      const first = create();
      const second = create();
      await Promise.all([first.controller.restore(), second.controller.restore()]);
      Date.now = () => 1200;
      first.quickMode.value = "browser";
      await first.controller.persist();
      Date.now = () => 900;
      second.quickMode.value = "session";
      await second.controller.persist();
      const afterClockReversal = JSON.parse(stored);

      const heldRead = gate();
      readGate = heldRead;
      first.quickMode.value = "project";
      const earlierRead = first.controller.persist();
      await within(heldRead.entered);
      first.quickMode.value = "browser";
      await within(first.controller.persist());
      const draining = BreraSettingsControllerTest.flushSettingsWrites();
      heldRead.release();
      await within(Promise.all([earlierRead, draining]));
      const afterDelayedRead = JSON.parse(stored);

      const heldCompare = gate();
      compareGate = heldCompare;
      first.quickMode.value = "project";
      const earlierCompare = first.controller.persist();
      await within(heldCompare.entered);
      first.quickMode.value = "session";
      await within(first.controller.persist());
      heldCompare.release();
      await within(earlierCompare);
      const afterDelayedCompare = JSON.parse(stored);

      const staleReads = [];
      for (const mode of ["auto", "project", "session", "project"]) {
        const held = gate();
        readGate = held;
        first.quickMode.value = mode;
        const pending = first.controller.persist();
        await within(held.entered);
        staleReads.push({ held, pending });
      }
      const newestCompare = gate();
      compareGate = newestCompare;
      first.quickMode.value = "browser";
      const newest = first.controller.persist();
      await within(newestCompare.entered);
      const callsBeforeStale = compareCalls;
      for (const { held } of staleReads) held.release();
      await within(Promise.all(staleReads.map(({ pending }) => pending)));
      const obsoleteCompareCalls = compareCalls - callsBeforeStale;
      newestCompare.release();
      await within(newest);
      const afterManyStale = JSON.parse(stored);
      const newestExtraAttempts = compareCalls - callsBeforeStale;

      first.quickMode.value = "project";
      await first.controller.persist();
      stored = JSON.stringify({ savedAt: Number.MAX_SAFE_INTEGER, quickSaveMode: "auto" });
      first.quickMode.value = "browser";
      await first.controller.persist();
      const atLimit = JSON.parse(stored);
      return { afterClockReversal, afterDelayedRead, afterDelayedCompare, afterManyStale, obsoleteCompareCalls, newestExtraAttempts, atLimit };
    } finally {
      globalThis.breraDesktopReadSettings = original.read;
      globalThis.breraDesktopWriteSettings = original.write;
      globalThis.breraDesktopCompareSettings = original.compare;
      Date.now = original.now;
    }
  });
  assert.equal(nativeClock.afterClockReversal.quickSaveMode, "session");
  assert.equal(nativeClock.afterClockReversal.savedAt, 1201);
  assert.equal(nativeClock.afterDelayedRead.quickSaveMode, "browser");
  assert.equal(nativeClock.afterDelayedCompare.quickSaveMode, "session");
  assert.equal(nativeClock.afterManyStale.quickSaveMode, "browser");
  assert.equal(nativeClock.obsoleteCompareCalls, 0);
  assert.equal(nativeClock.newestExtraAttempts, 0);
  assert.equal(nativeClock.atLimit.savedAt, Number.MAX_SAFE_INTEGER);
  assert.equal(nativeClock.atLimit.quickSaveMode, "browser");
  const nativeSkippedUpdate = await nativePage.evaluate(async () => {
    const original = globalThis.breraDesktopWriteSettings;
    let writes = 0;
    globalThis.breraDesktopWriteSettings = async () => { writes += 1; };
    try {
      const value = await BreraSettingsStoreTest.updateSettings("missing-skip-test", () => BreraSettingsStoreTest.SKIP_SETTINGS_UPDATE);
      await BreraSettingsStoreTest.flushSettingsWrites();
      return { value, writes };
    } finally {
      globalThis.breraDesktopWriteSettings = original;
    }
  });
  assert.deepEqual(nativeSkippedUpdate, { value: null, writes: 0 });
  await assert.rejects(
    nativePage.evaluate(() => globalThis.breraDesktopReadSettings("font", "wrong-nonce")),
  );
  await nativePage.close();
  await Promise.all(servers.map((server) => new Promise((resolve, reject) =>
    server.close((error) => error ? reject(error) : resolve()),
  )));

  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ path: settingsBundle });
  await page.addScriptTag({ path: settingsControllerBundle });

  const skippedUpdate = await page.evaluate(async () => {
    const key = "skip-settings-test";
    await BreraSettingsStoreTest.writeSettings({ value: 1 }, key);
    const result = await BreraSettingsStoreTest.updateSettings(key, () => BreraSettingsStoreTest.SKIP_SETTINGS_UPDATE);
    const stored = await BreraSettingsStoreTest.readSettings(key);
    const failure = BreraSettingsStoreTest.updateSettings(key, () => { throw new Error("forced update failure"); });
    const handled = failure.catch(() => undefined);
    let flushError = "";
    try { await BreraSettingsStoreTest.flushSettingsWrites(); } catch (error) { flushError = error.message; }
    await handled;
    return { result, stored, flushError };
  });
  assert.deepEqual(skippedUpdate, { result: { value: 1 }, stored: { value: 1 }, flushError: "forced update failure" });

  const closedFailures = await page.evaluate(async () => {
    const originalTransaction = IDBDatabase.prototype.transaction;
    const originalClose = IDBDatabase.prototype.close;
    let closes = 0;
    Object.defineProperty(IDBDatabase.prototype, "close", {
      configurable: true,
      value(...args) {
        closes += 1;
        return originalClose.apply(this, args);
      },
    });
    Object.defineProperty(IDBDatabase.prototype, "transaction", {
      configurable: true,
      value() { throw new Error("forced transaction failure"); },
    });
    const read = await BreraSettingsStoreTest.readSettings();
    const afterRead = closes;
    let writeFailed = false;
    try {
      await BreraSettingsStoreTest.writeSettings({ value: 1 });
    } catch {
      writeFailed = true;
    }
    Object.defineProperty(IDBDatabase.prototype, "transaction", {
      configurable: true,
      value: originalTransaction,
    });
    Object.defineProperty(IDBDatabase.prototype, "close", {
      configurable: true,
      value: originalClose,
    });
    return { read, afterRead, writeFailed, afterWrite: closes };
  });
  assert.deepEqual(closedFailures, {
    read: null,
    afterRead: 1,
    writeFailed: true,
    afterWrite: 2,
  });

  const failedRestore = await page.evaluate(async () => {
    await BreraSettingsStoreTest.writeSettings({
      savedAt: 200,
      quickSaveMode: "browser",
    });
    localStorage.setItem("brera.settings", JSON.stringify({
      savedAt: 100,
      quickSaveMode: "session",
    }));
    const quickMode = document.createElement("select");
    for (const value of ["auto", "project", "session", "browser"]) {
      const option = document.createElement("option");
      option.value = value;
      quickMode.append(option);
    }
    document.body.append(quickMode);
    const controller = BreraSettingsControllerTest.createSettingsController(
      { quickMode, memoryOnly: null, debugMode: null, maxConsoleLines: null,
        rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
        maximizeConsoleHeight: null, showConsoleSize: null },
      { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
        applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
        getInputCollapsed() { return false; }, setInputCollapsed() {} },
    );
    const originalTransaction = IDBDatabase.prototype.transaction;
    IDBDatabase.prototype.transaction = function () {
      throw new Error("forced settings read failure");
    };
    let restored;
    try {
      await controller.restore();
      restored = quickMode.value;
      quickMode.value = "project";
      await controller.persist();
    } finally {
      IDBDatabase.prototype.transaction = originalTransaction;
    }
    const local = JSON.parse(localStorage.getItem("brera.settings"));
    quickMode.value = "session";
    await controller.persist();
    return {
      restored,
      local,
      stored: await BreraSettingsStoreTest.readSettings(),
    };
  });
  assert.equal(failedRestore.restored, "session");
  assert.equal(failedRestore.local.quickSaveMode, "project");
  assert.equal(failedRestore.stored.quickSaveMode, "session");
  assert.ok(failedRestore.stored.savedAt > 200);

  const bothStoresFail = await page.evaluate(async () => {
    const statuses = [];
    const controller = BreraSettingsControllerTest.createSettingsController(
      { quickMode: null, memoryOnly: null, debugMode: null, maxConsoleLines: null,
        rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
        maximizeConsoleHeight: null, showConsoleSize: null },
      { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
        applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
        getInputCollapsed() { return false; }, setInputCollapsed() {},
        storageStatus(message) { statuses.push(message); } },
    );
    const transaction = IDBDatabase.prototype.transaction;
    const getItem = Storage.prototype.getItem;
    IDBDatabase.prototype.transaction = () => { throw new Error("forced IDB failure"); };
    Storage.prototype.getItem = () => { throw new Error("forced local failure"); };
    try { await controller.restore(); } finally {
      IDBDatabase.prototype.transaction = transaction;
      Storage.prototype.getItem = getItem;
    }
    return statuses.at(-1);
  });
  assert.match(bothStoresFail, /could not be loaded/);

  const pendingRestore = await page.evaluate(async () => {
    let resolveRead;
    const writes = [];
    const status = [];
    globalThis.__BRERA_DESKTOP_NONCE__ = "pending-settings";
    globalThis.breraDesktopBeginSettingsWriter = async () => 1;
    let stored;
    globalThis.breraDesktopReadSettings = () => stored === undefined
      ? new Promise((resolve) => { resolveRead = (value) => { stored = value; resolve(value); }; })
      : Promise.resolve(stored);
    globalThis.breraDesktopWriteSettings = async (_key, value) => { stored = value; writes.push(JSON.parse(value)); };
    globalThis.breraDesktopCompareSettings = async (_key, expected, value) => {
      if ((stored ?? "") !== expected) return false;
      stored = value;
      writes.push(JSON.parse(value));
      return true;
    };
    const quickMode = document.createElement("select");
    for (const value of ["auto", "project", "session", "browser"]) {
      const option = document.createElement("option");
      option.value = value;
      quickMode.append(option);
    }
    const controller = BreraSettingsControllerTest.createSettingsController(
      { quickMode, memoryOnly: null, debugMode: null, maxConsoleLines: null,
        rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
        maximizeConsoleHeight: null, showConsoleSize: null },
      { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
        applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
        getInputCollapsed() { return false; }, setInputCollapsed() {},
        storageStatus: (message) => status.push(message) },
    );
    const restoring = controller.restore();
    while (!resolveRead) await new Promise(resolve => setTimeout(resolve, 0));
    quickMode.value = "session";
    const firstPersist = controller.persist();
    quickMode.value = "auto";
    const lastPersist = controller.persist();
    resolveRead(JSON.stringify({ savedAt: 10, quickSaveMode: "browser" }));
    await Promise.all([restoring, firstPersist, lastPersist]);
    const value = quickMode.value;
    globalThis.breraDesktopCompareSettings = async () => false;
    quickMode.value = "project";
    await controller.persist();
    delete globalThis.__BRERA_DESKTOP_NONCE__;
    delete globalThis.breraDesktopBeginSettingsWriter;
    delete globalThis.breraDesktopReadSettings;
    delete globalThis.breraDesktopWriteSettings;
    delete globalThis.breraDesktopCompareSettings;
    return { value, writes, failure: status.at(-1) };
  });
  assert.equal(pendingRestore.value, "auto");
  assert.equal(pendingRestore.writes.length, 1);
  assert.equal(pendingRestore.writes[0].quickSaveMode, "auto");
  assert.ok(pendingRestore.writes[0].savedAt > 10);
  assert.match(pendingRestore.failure, /could not be saved/);

  const nativeConcurrentFields = await page.evaluate(async () => {
    let stored = JSON.stringify({ quickSaveMode: "auto", debugMode: false });
    let release;
    let entered;
    const reading = new Promise(resolve => { entered = resolve; });
    let hold = false;
    globalThis.__BRERA_DESKTOP_NONCE__ = "concurrent-settings";
    globalThis.breraDesktopBeginSettingsWriter = async () => 1;
    globalThis.breraDesktopReadSettings = async () => {
      const value = stored;
      if (hold) {
        hold = false;
        entered();
        await new Promise(resolve => { release = resolve; });
      }
      return value;
    };
    globalThis.breraDesktopWriteSettings = async (_key, value) => { stored = value; };
    globalThis.breraDesktopCompareSettings = async (_key, expected, value) => {
      if (stored !== expected) return false;
      stored = value;
      return true;
    };
    const quickMode = document.createElement("select");
    for (const value of ["auto", "browser"]) {
      const option = document.createElement("option");
      option.value = value;
      quickMode.append(option);
    }
    const debugMode = document.createElement("input");
    debugMode.type = "checkbox";
    const controller = BreraSettingsControllerTest.createSettingsController(
      { quickMode, memoryOnly: null, debugMode, maxConsoleLines: null,
        rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
        maximizeConsoleHeight: null, showConsoleSize: null },
      { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
        applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
        getInputCollapsed() { return false; }, setInputCollapsed() {} },
    );
    try {
      await controller.restore();
      hold = true;
      quickMode.value = "browser";
      const first = controller.persist();
      await reading;
      debugMode.checked = true;
      await controller.persist();
      release();
      await first;
      return JSON.parse(stored);
    } finally {
      delete globalThis.__BRERA_DESKTOP_NONCE__;
      delete globalThis.breraDesktopBeginSettingsWriter;
      delete globalThis.breraDesktopReadSettings;
      delete globalThis.breraDesktopWriteSettings;
      delete globalThis.breraDesktopCompareSettings;
    }
  });
  assert.equal(nativeConcurrentFields.quickSaveMode, "browser");
  assert.equal(nativeConcurrentFields.debugMode, true);

  const quotaFallback = await page.evaluate(async () => {
    localStorage.setItem("brera.settings", JSON.stringify({
      quickSaveMode: "session",
      savedAt: 100,
    }));
    await BreraSettingsStoreTest.writeSettings({
      quickSaveMode: "session",
      savedAt: 100,
    }, "runtime");
    const quickMode = document.createElement("select");
    for (const value of ["auto", "project", "session", "browser"]) {
      const option = document.createElement("option");
      option.value = value;
      quickMode.append(option);
    }
    quickMode.value = "browser";
    document.body.append(quickMode);
    const controller = BreraSettingsControllerTest.createSettingsController(
      { quickMode, memoryOnly: null, debugMode: null, maxConsoleLines: null,
        rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
        maximizeConsoleHeight: null, showConsoleSize: null },
      { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
        applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
        getInputCollapsed() { return false; }, setInputCollapsed() {} },
    );
    const originalSetItem = Storage.prototype.setItem;
    Storage.prototype.setItem = function () {
      throw new DOMException("quota", "QuotaExceededError");
    };
    try {
      await controller.persist();
    } finally {
      Storage.prototype.setItem = originalSetItem;
    }
    quickMode.value = "auto";
    await controller.restore();
    return quickMode.value;
  });
  assert.equal(quotaFallback, "browser", "new IndexedDB settings must beat stale localStorage after quota failure");

  const acknowledgedPending = await page.evaluate(async () => {
    await BreraSettingsStoreTest.writeSettings({ savedAt: Date.now() + 100000, quickSaveMode: "session" });
    localStorage.setItem("brera.settings", JSON.stringify({
      savedAt: 1, quickSaveMode: "browser", pending: { quickSaveMode: "browser" },
    }));
    const quickMode = document.createElement("select");
    for (const value of ["auto", "session", "browser", "project"]) {
      const option = document.createElement("option");
      option.value = value;
      quickMode.append(option);
    }
    const controller = BreraSettingsControllerTest.createSettingsController(
      { quickMode, memoryOnly: null, debugMode: null, maxConsoleLines: null,
        rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
        maximizeConsoleHeight: null, showConsoleSize: null },
      { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
        applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
        getInputCollapsed() { return false; }, setInputCollapsed() {} },
    );
    const setItem = Storage.prototype.setItem;
    Storage.prototype.setItem = () => { throw new DOMException("quota", "QuotaExceededError"); };
    try {
      await controller.restore();
      const recovered = quickMode.value;
      quickMode.value = "project";
      await controller.persist();
      await controller.restore();
      return { recovered, latest: quickMode.value };
    } finally { Storage.prototype.setItem = setItem; }
  });
  assert.deepEqual(acknowledgedPending, { recovered: "browser", latest: "project" });

  const fallbackContext = await browser.newContext();
  const fallbackPage = await fallbackContext.newPage();
  await fallbackPage.goto(new URL("../brera.html", import.meta.url).href);
  await fallbackPage.addScriptTag({ path: settingsBundle });
  await fallbackPage.addScriptTag({ path: settingsControllerBundle });
  const emptyFallback = await fallbackPage.evaluate(async () => {
    await BreraSettingsStoreTest.writeSettings({ savedAt: 9_000_000_000_000, quickSaveMode: "session", debugMode: true });
    localStorage.removeItem("brera.settings");
    const create = () => {
      const quickMode = document.createElement("select");
      for (const value of ["auto", "session", "browser"]) {
        const option = document.createElement("option");
        option.value = value;
        quickMode.append(option);
      }
      const debugMode = document.createElement("input");
      debugMode.type = "checkbox";
      const status = [];
      const controller = BreraSettingsControllerTest.createSettingsController(
        { quickMode, debugMode, memoryOnly: null, maxConsoleLines: null,
          rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
          maximizeConsoleHeight: null, showConsoleSize: null },
        { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
          applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
          getInputCollapsed() { return false; }, setInputCollapsed() {},
          storageStatus(message) { status.push(message); } },
      );
      return { quickMode, debugMode, controller, status };
    };
    const first = create();
    const transaction = IDBDatabase.prototype.transaction;
    IDBDatabase.prototype.transaction = () => { throw new Error("IDB unavailable"); };
    let local;
    try {
      await first.controller.restore();
      first.quickMode.value = "browser";
      await first.controller.persist();
      local = JSON.parse(localStorage.getItem("brera.settings"));
    } finally { IDBDatabase.prototype.transaction = transaction; }
    const second = create();
    await second.controller.restore();
    return { local, status: first.status, mode: second.quickMode.value,
      debug: second.debugMode.checked, stored: await BreraSettingsStoreTest.readSettings() };
  });
  assert.equal(emptyFallback.local.pending.quickSaveMode, "browser");
  assert.deepEqual(Object.keys(emptyFallback.local.pending), ["quickSaveMode"]);
  assert.match(emptyFallback.status.at(-1), /could not be loaded/);
  assert.equal(emptyFallback.mode, "browser");
  assert.equal(emptyFallback.debug, true);
  assert.equal(emptyFallback.stored.debugMode, true);
  assert.ok(emptyFallback.stored.savedAt > 9_000_000_000_000);
  await fallbackContext.close();

  for (const failure of ["malformed", "blocked"]) {
    const context = await browser.newContext();
    const settingsPage = await context.newPage();
    await settingsPage.goto(new URL("../brera.html", import.meta.url).href);
    await settingsPage.addScriptTag({ path: settingsBundle });
    await settingsPage.addScriptTag({ path: settingsControllerBundle });
    const result = await settingsPage.evaluate(async failure => {
      if (failure === "malformed") localStorage.setItem("brera.settings", "{broken");
      const originalGetItem = Storage.prototype.getItem;
      if (failure === "blocked") {
        Storage.prototype.getItem = function(key) {
          if (key === "brera.settings") throw new DOMException("blocked", "SecurityError");
          return originalGetItem.call(this, key);
        };
      }
      const create = () => {
        const quickMode = document.createElement("select");
        for (const value of ["auto", "browser"]) quickMode.add(new Option(value, value));
        const status = [];
        const controller = BreraSettingsControllerTest.createSettingsController(
          { quickMode, debugMode: null, memoryOnly: null, maxConsoleLines: null,
            rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
            maximizeConsoleHeight: null, showConsoleSize: null },
          { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
            applyConsoleSizeVisibility() {}, consoleLimit: () => 0, getInputCollapsed: () => false,
            setInputCollapsed() {}, storageStatus: value => status.push(value) },
        );
        return { quickMode, controller, status };
      };
      try {
        const first = create();
        await first.controller.restore();
        first.quickMode.value = "browser";
        await first.controller.persist();
        const stored = await BreraSettingsStoreTest.readSettings();
        const second = create();
        await second.controller.restore();
        return { stored, restored: second.quickMode.value, status: first.status.at(-1) };
      } finally {
        Storage.prototype.getItem = originalGetItem;
      }
    }, failure);
    assert.equal(result.stored.quickSaveMode, "browser", failure);
    assert.equal(result.restored, "browser", failure);
    assert.equal(result.status, "", failure);
    await context.close();
  }

  const settingsContext = await browser.newContext();
  const firstSettingsPage = await settingsContext.newPage();
  const secondSettingsPage = await settingsContext.newPage();
  for (const settingsPage of [firstSettingsPage, secondSettingsPage]) {
    await settingsPage.goto(new URL("../brera.html", import.meta.url).href);
    await settingsPage.addScriptTag({ path: settingsBundle });
    await settingsPage.addScriptTag({ path: settingsControllerBundle });
  }
  const crossContextSettings = 2;
  await firstSettingsPage.evaluate((savedAt) => BreraSettingsStoreTest.writeSettings({
    savedAt,
    quickSaveMode: "browser",
  }), crossContextSettings);
  await secondSettingsPage.evaluate((savedAt) => BreraSettingsStoreTest.writeSettings({
    savedAt: savedAt - 1,
    quickSaveMode: "session",
  }), crossContextSettings);
  assert.deepEqual(await firstSettingsPage.evaluate(() => BreraSettingsStoreTest.readSettings()), {
    savedAt: crossContextSettings,
    quickSaveMode: "browser",
  });
  await firstSettingsPage.evaluate(() => BreraSettingsStoreTest.writeSettings({ quickSaveMode: "auto" }, "runtime-legacy"));
  await secondSettingsPage.evaluate(() => BreraSettingsStoreTest.writeSettings({ quickSaveMode: "session" }, "runtime-legacy"));
  assert.deepEqual(await firstSettingsPage.evaluate(() => BreraSettingsStoreTest.readSettings("runtime-legacy")), {
    quickSaveMode: "session",
  });
  for (const settingsPage of [firstSettingsPage, secondSettingsPage]) {
    await settingsPage.evaluate(async () => {
      const quickMode = document.createElement("select");
      for (const value of ["auto", "project", "session", "browser"]) {
        const option = document.createElement("option");
        option.value = value;
        quickMode.append(option);
      }
      document.body.append(quickMode);
      globalThis.testQuickMode = quickMode;
      globalThis.testSettingsController = BreraSettingsControllerTest.createSettingsController(
        { quickMode, memoryOnly: null, debugMode: null, maxConsoleLines: null,
          rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
          maximizeConsoleHeight: null, showConsoleSize: null },
        { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
          applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
          getInputCollapsed() { return false; }, setInputCollapsed() {} },
      );
      await globalThis.testSettingsController.restore();
    });
  }
  await firstSettingsPage.evaluate(async () => {
    globalThis.testQuickMode.value = "project";
    await globalThis.testSettingsController.persist();
  });
  const immediateSettings = await firstSettingsPage.evaluate(async () => {
    Date.now = () => 1_800_000_001_000;
    globalThis.testQuickMode.value = "browser";
    const pending = globalThis.testSettingsController.persist();
    const saved = JSON.parse(localStorage.getItem("brera.settings"));
    await pending;
    return saved.quickSaveMode;
  });
  assert.equal(immediateSettings, "browser");
  const firstTimestamp = await firstSettingsPage.evaluate(async () => (await BreraSettingsStoreTest.readSettings()).savedAt);
  await secondSettingsPage.evaluate(async () => {
    Date.now = () => 1_800_000_000_000;
    globalThis.testQuickMode.value = "session";
    await globalThis.testSettingsController.persist();
  });
  const clockReversal = await firstSettingsPage.evaluate(async () => BreraSettingsStoreTest.readSettings());
  assert.equal(clockReversal.quickSaveMode, "session");
  assert.ok(clockReversal.savedAt > firstTimestamp);
  const canGateLock = await firstSettingsPage.evaluate(() => {
    if (!navigator.locks) return false;
    const locks = navigator.locks;
    const request = locks.request.bind(locks);
    Object.defineProperty(locks, "request", { configurable: true, value: (...args) => {
      globalThis.releaseSettingsLock = () => request(...args);
      return new Promise((resolve, reject) => {
        globalThis.continueSettingsWrite = () => globalThis.releaseSettingsLock().then(resolve, reject);
      });
    } });
    globalThis.testQuickMode.value = "project";
    globalThis.pendingSettingsWrite = globalThis.testSettingsController.persist();
    return true;
  });
  if (canGateLock) {
    await firstSettingsPage.waitForFunction(() => typeof globalThis.continueSettingsWrite === "function");
    await secondSettingsPage.evaluate(async () => {
      globalThis.testQuickMode.value = "browser";
      await globalThis.testSettingsController.persist();
    });
    await firstSettingsPage.evaluate(async () => {
      globalThis.continueSettingsWrite();
      await globalThis.pendingSettingsWrite;
      delete navigator.locks.request;
    });
    assert.equal((await secondSettingsPage.evaluate(async () => BreraSettingsStoreTest.readSettings())).quickSaveMode, "browser");

    await firstSettingsPage.evaluate(() => {
      const locks = navigator.locks;
      const request = locks.request.bind(locks);
      const transaction = IDBDatabase.prototype.transaction;
      Object.defineProperty(locks, "request", { configurable: true, value: (...args) => new Promise((resolve, reject) => {
        globalThis.continueSettingsWrite = () => request(...args).then(resolve, reject);
      }) });
      IDBDatabase.prototype.transaction = () => { throw new Error("storage unavailable"); };
      globalThis.restoreSettingsStorage = () => {
        IDBDatabase.prototype.transaction = transaction;
        delete locks.request;
      };
      globalThis.continueSettingsWrite = null;
      globalThis.testQuickMode.value = "project";
      globalThis.pendingSettingsWrite = globalThis.testSettingsController.persist();
    });
    await firstSettingsPage.waitForFunction(() => typeof globalThis.continueSettingsWrite === "function");
    await secondSettingsPage.evaluate(async () => {
      globalThis.testQuickMode.value = "session";
      await globalThis.testSettingsController.persist();
    });
    await firstSettingsPage.evaluate(async () => {
      globalThis.continueSettingsWrite();
      await globalThis.pendingSettingsWrite;
      globalThis.restoreSettingsStorage();
    });
    assert.equal(await secondSettingsPage.evaluate(() => JSON.parse(localStorage.getItem("brera.settings")).quickSaveMode), "session");
    assert.equal((await secondSettingsPage.evaluate(async () => BreraSettingsStoreTest.readSettings())).quickSaveMode, "session");
  }
  for (const settingsPage of [firstSettingsPage, secondSettingsPage]) {
    await settingsPage.evaluate(async () => {
      globalThis.testDebugMode = document.createElement("input");
      globalThis.testDebugMode.type = "checkbox";
      globalThis.testSettingsController = BreraSettingsControllerTest.createSettingsController(
        { quickMode: globalThis.testQuickMode, memoryOnly: null, debugMode: globalThis.testDebugMode,
          maxConsoleLines: null, rollingReplay: null, hotReloadSetting: null, hotReloadPoll: null,
          maximizeConsoleHeight: null, showConsoleSize: null },
        { applyConsoleLimit() {}, applyInputBarState() {}, applyConsoleHeightMode() {},
          applyConsoleSizeVisibility() {}, consoleLimit() { return 0; },
          getInputCollapsed() { return false; }, setInputCollapsed() {} },
      );
      await globalThis.testSettingsController.restore();
    });
  }
  await firstSettingsPage.evaluate(async () => {
    globalThis.testQuickMode.value = "auto";
    await globalThis.testSettingsController.persist();
    globalThis.testQuickMode.value = "project";
    await globalThis.testSettingsController.persist();
  });
  await secondSettingsPage.evaluate(async () => {
    globalThis.testDebugMode.checked = true;
    await globalThis.testSettingsController.persist();
  });
  const merged = await firstSettingsPage.evaluate(() => BreraSettingsStoreTest.readSettings());
  assert.equal(merged.quickSaveMode, "project");
  assert.equal(merged.debugMode, true);

  await firstSettingsPage.evaluate(async () => {
    await BreraSettingsStoreTest.writeSettings({ savedAt: 9_000_000_000_000, quickSaveMode: "session", debugMode: true });
    localStorage.setItem("brera.settings", JSON.stringify({ savedAt: 1, quickSaveMode: "session", debugMode: true }));
    const transaction = IDBDatabase.prototype.transaction;
    IDBDatabase.prototype.transaction = () => { throw new Error("forced IDB failure"); };
    try {
      await globalThis.testSettingsController.restore();
      globalThis.testQuickMode.value = "browser";
      await globalThis.testSettingsController.persist();
    } finally { IDBDatabase.prototype.transaction = transaction; }
  });
  await secondSettingsPage.evaluate(() => globalThis.testSettingsController.restore());
  const recovered = await secondSettingsPage.evaluate(async () => ({
    mode: globalThis.testQuickMode.value,
    stored: await BreraSettingsStoreTest.readSettings(),
  }));
  assert.equal(recovered.mode, "browser");
  assert.equal(recovered.stored.quickSaveMode, "browser");
  assert.equal(recovered.stored.debugMode, true);
  assert.ok(recovered.stored.savedAt > 9_000_000_000_000);
  await settingsContext.close();

  const settings = page.locator("#settings-panel");
  assert.equal(await settings.isHidden(), true);
  await page.locator("#open-settings").click();
  assert.equal(await settings.isVisible(), true);
  assert.equal(
    await page.evaluate(() => {
      const toolbar = document.querySelector(".toolbar")?.getBoundingClientRect();
      const panel = document.querySelector("#settings-panel")?.getBoundingClientRect();
      return Boolean(toolbar && panel && panel.top >= toolbar.bottom + 8);
    }),
    true,
  );
  const brandColors = selector => page.locator(selector).evaluate(element =>
    [...element.children].map(part => getComputedStyle(part).color));
  assert.equal(await page.locator(".settings-head h2").textContent(), "BRERA://SETTINGS");
  assert.deepEqual(await brandColors(".settings-head h2"), await brandColors(".toolbar h1"));
  assert.equal(
    await page.locator("#open-settings").getAttribute("aria-expanded"),
    "true",
  );
  assert.equal(
    await page.locator("#setting-maximize-console-height").isChecked(),
    true,
  );
  assert.equal(await page.locator("#setting-show-console-size").isChecked(), false);
  assert.equal(await page.locator("#setting-jit-enabled").isChecked(), false);

  await page.locator("#setting-quick-save-mode").selectOption("browser");
  await page.locator("#setting-memory-only-writes").check();
  await page.locator("#setting-debug-mode").check();
  await page.locator("#setting-jit-enabled").check();
  await page.locator("#setting-hot-reload").check();
  await page.locator("#setting-hot-reload-poll").fill("7");
  await page.locator("#setting-local-resource-poll").fill("37");
  assert.equal(await page.locator("#setting-rolling-replay").isChecked(), false);
  await page.locator("#setting-rolling-replay").check();
  await page.locator("#setting-max-console-lines").fill("123");
  await page.locator("#setting-maximize-console-height").uncheck();
  await page.locator("#setting-show-console-size").check();
  await page.locator("#setting-max-console-lines").dispatchEvent("change");
  await page.waitForTimeout(50);
  assert.equal(await page.locator("#setting-auto-choice").isDisabled(), true);
  assert.equal(await page.locator("#setting-hot-reload").isDisabled(), false);

  await page.reload();
  await page.locator("#open-settings").click();
  await page.waitForFunction(
    () => document.querySelector("#setting-quick-save-mode")?.value === "browser",
  );
  assert.equal(await page.locator("#setting-quick-save-mode").inputValue(), "browser");
  assert.equal(await page.locator("#setting-memory-only-writes").isChecked(), true);
  assert.equal(await page.locator("#setting-debug-mode").isChecked(), true);
  assert.equal(await page.locator("#setting-jit-enabled").isChecked(), true);
  assert.equal(await page.locator("#setting-hot-reload").isChecked(), true);
  assert.equal(await page.locator("#setting-hot-reload-poll").inputValue(), "7");
  assert.equal(await page.locator("#setting-local-resource-poll").inputValue(), "37");
  assert.equal(await page.locator("#setting-rolling-replay").isChecked(), true);
  assert.equal(await page.locator("#setting-max-console-lines").inputValue(), "123");
  assert.equal(
    await page.locator("#setting-maximize-console-height").isChecked(),
    false,
  );
  assert.equal(await page.locator("#setting-show-console-size").isChecked(), true);
  await page.locator("#setting-jit-enabled").uncheck();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("brera.settings") ?? "{}").jitEnabled === false);
  await page.reload();
  await page.locator("#open-settings").click();
  assert.equal(await page.locator("#setting-jit-enabled").isChecked(), false);
} finally {
  await browser.close();
}

console.log("settings browser ok");
