import assert from "node:assert/strict";
import { createServer } from "node:http";

import { build, stop } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents: [
      'export * from "./web/runtime/quick-store.ts";',
      'export * from "./web/runtime/continuation.ts";',
      'export { LocalFileProvider, OverlayFileProvider, ScopedFileProvider, WebDavFileProvider, persistentProviderIdentity } from "./web/runtime/provider.ts";',
      'export { ConditionalWriteUnsupportedError, markWriteUncertain } from "./web/runtime/provider-types.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
    sourcefile: "quick-store-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraQuickStoreTest",
  platform: "browser",
  write: false,
});
stop();

const browser = await launchChromium();
const server = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  response.end("<!doctype html><title>quick store test</title>");
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const nativeServer = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  response.end("<!doctype html><title>native quick store test</title>");
});
await new Promise((resolve) => nativeServer.listen(0, "127.0.0.1", resolve));
try {
  const nativeQuickValues = new Map();
  const nativeQuickJournals = new Map();
  const nativePage = await browser.newPage();
  const nativePeer = await browser.newPage();
  const nativeQuickLocks = new Map();
  let nativeLockSequence = 0;
  const ownsNativeQuickLock = (key, token, pageId, nonce) => {
    const lock = nativeQuickLocks.get(key);
    assert.ok(lock && lock.token === token && lock.pageId === pageId && lock.nonce === nonce);
  };
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeTryLockQuickSave", async (key, pageId, nonce) => {
    if (nativeQuickLocks.has(key)) return "";
    if (nativeQuickLocks.size >= 1024) throw new Error("desktop page session has changed or exceeded its quick-save limit");
    const token = String(++nativeLockSequence);
    nativeQuickLocks.set(key, { token, pageId, nonce });
    return token;
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeUnlockQuickSave", async (token, pageId, nonce) => {
    for (const [key, lock] of nativeQuickLocks) {
      if (lock.token === token && lock.pageId === pageId && lock.nonce === nonce) nativeQuickLocks.delete(key);
    }
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeCheckQuickSaveLock", async (key, token, pageId, nonce) => {
    const lock = nativeQuickLocks.get(key);
    return Boolean(lock && lock.token === token && lock.pageId === pageId && lock.nonce === nonce);
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeReadQuickSave", async (key, nonce) => {
    assert.match(nonce, /^native-/);
    return nativeQuickValues.get(key)?.data ?? "";
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeWriteQuickSave", async (key, value, authoritative, token, pageId, nonce) => {
    assert.match(nonce, /^native-/);
    ownsNativeQuickLock(key, token, pageId, nonce);
    nativeQuickValues.set(key, { data: value, authoritative });
    nativeQuickJournals.delete(key);
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeQuickSaveAuthoritative", async (key, nonce) => {
    assert.match(nonce, /^native-/);
    return nativeQuickValues.get(key)?.authoritative === true;
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeClearQuickSaveAuthority", async (key, token, pageId, nonce) => {
    assert.match(nonce, /^native-/);
    ownsNativeQuickLock(key, token, pageId, nonce);
    const value = nativeQuickValues.get(key);
    if (value) value.authoritative = false;
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeReadQuickSaveJournal", async (key, nonce) => {
    assert.match(nonce, /^native-/);
    return nativeQuickJournals.get(key) ?? "";
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeWriteQuickSaveJournal", async (key, value, token, pageId, nonce) => {
    assert.match(nonce, /^native-/);
    ownsNativeQuickLock(key, token, pageId, nonce);
    if (value) nativeQuickJournals.set(key, value);
    else nativeQuickJournals.delete(key);
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeFinalizeQuickSave", async (key, expected, token, pageId, nonce) => {
    assert.match(nonce, /^native-/);
    ownsNativeQuickLock(key, token, pageId, nonce);
    if (nativeQuickJournals.get(key) !== expected) return false;
    nativeQuickJournals.delete(key);
    const value = nativeQuickValues.get(key);
    if (value) value.authoritative = false;
    return true;
  });
  for (const page of [nativePage, nativePeer]) await page.exposeFunction("breraNativeDiscardQuickSaveJournal", async (key, expected, token, pageId, nonce) => {
    assert.match(nonce, /^native-/);
    ownsNativeQuickLock(key, token, pageId, nonce);
    if (nativeQuickJournals.get(key) !== expected) return false;
    nativeQuickJournals.delete(key);
    return true;
  });
  async function installNativeQuick(page, nonce) {
    await page.evaluate((currentNonce) => {
      globalThis.__BRERA_DESKTOP_NONCE__ = currentNonce;
      globalThis.__BRERA_DESKTOP_PAGE_ID__ = currentNonce + "-page";
      globalThis.breraDesktopTryLockQuickSave = (key, pageId, valueNonce) =>
        globalThis.breraNativeTryLockQuickSave(key, pageId, valueNonce);
      globalThis.breraDesktopUnlockQuickSave = (token, pageId, valueNonce) =>
        globalThis.breraNativeUnlockQuickSave(token, pageId, valueNonce);
      globalThis.breraDesktopCheckQuickSaveLock = (key, token, pageId, valueNonce) =>
        globalThis.breraNativeCheckQuickSaveLock(key, token, pageId, valueNonce);
      globalThis.breraDesktopReadQuickSave = (key, valueNonce) =>
        globalThis.breraNativeReadQuickSave(key, valueNonce);
      globalThis.breraDesktopWriteQuickSave = (key, value, authoritative, token, pageId, valueNonce) =>
        globalThis.breraNativeWriteQuickSave(key, value, authoritative, token, pageId, valueNonce);
      globalThis.breraDesktopQuickSaveAuthoritative = (key, valueNonce) =>
        globalThis.breraNativeQuickSaveAuthoritative(key, valueNonce);
      globalThis.breraDesktopClearQuickSaveAuthority = (key, token, pageId, valueNonce) =>
        globalThis.breraNativeClearQuickSaveAuthority(key, token, pageId, valueNonce);
      globalThis.breraDesktopReadQuickSaveJournal = (key, valueNonce) =>
        globalThis.breraNativeReadQuickSaveJournal(key, valueNonce);
      globalThis.breraDesktopWriteQuickSaveJournal = (key, value, token, pageId, valueNonce) =>
        globalThis.breraNativeWriteQuickSaveJournal(key, value, token, pageId, valueNonce);
      globalThis.breraDesktopFinalizeQuickSave = (key, expected, token, pageId, valueNonce) =>
        globalThis.breraNativeFinalizeQuickSave(key, expected, token, pageId, valueNonce);
      globalThis.breraDesktopDiscardQuickSaveJournal = (key, expected, token, pageId, valueNonce) =>
        globalThis.breraNativeDiscardQuickSaveJournal(key, expected, token, pageId, valueNonce);
    }, nonce);
    await page.addScriptTag({ content: bundle });
    await page.evaluate(() => {
      globalThis.fixtureProvider = (_writes, data) => ({
        kind: "local",
        identity: "native-fixture",
        writable: true,
        capabilities: { list: true, read: true, write: true, delete: true },
        async list() { return []; },
        async readFile() { return data.slice(); },
        async writeFile() {},
        async writeFileIfUnchanged() { return false; },
        async writeFileIfMissing() { return false; },
        async deleteFile() {},
      });
    });
  }
  const nativeKey = "c".repeat(64);
  const nativeAutoKey = "d".repeat(64);
  await nativePage.goto(`http://127.0.0.1:${(server.address()).port}/`);
  await installNativeQuick(nativePage, "native-a");
  assert.equal(
    await nativePage.evaluate(async (key) => {
      const provider = fixtureProvider([], Uint8Array.of(9));
      return new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(7, 8), "browser", false);
    }, nativeKey),
    "browser",
  );
  await nativePage.goto(`http://127.0.0.1:${(nativeServer.address()).port}/`);
  await installNativeQuick(nativePage, "native-b");
  await checkEqualProjectRecovery(nativePage, true);
  const nativeWithoutBrowserLocks = await nativePage.evaluate(async () => {
    const api = BreraQuickStoreTest;
    const key = "41".repeat(32);
    const alternateKey = "42".repeat(32);
    const fallbackKey = "43".repeat(32);
    const provider = { ...fixtureProvider([], Uint8Array.of(9)), identity: "native-path-a", writable: false };
    const alternate = { ...provider, identity: "native-path-b" };
    const options = { nativePhysicalAliases: ["native-directory"] };
    const firstStore = new api.QuickStore(provider, key, "", [], options);
    const secondStore = new api.QuickStore(alternate, alternateKey, "", [], options);
    const fallbackStore = new api.QuickStore(provider, fallbackKey);
    const firstPayload = Uint8Array.from({ length: 3 * 32768 + 2 }, (_, index) => index % 251);
    const original = globalThis.breraDesktopWriteQuickSave;
    const descriptors = [
      [navigator, "locks"],
      [globalThis, "indexedDB"],
      [Uint8Array.prototype, "toBase64"],
      [Uint8Array.prototype, "setFromBase64"],
    ].map(([target, name]) => [target, name, Object.getOwnPropertyDescriptor(target, name)]);
    let ready, release;
    const started = new Promise(resolve => { ready = resolve; });
    const hold = new Promise(resolve => { release = resolve; });
    try {
      for (const [target, name] of descriptors) Object.defineProperty(target, name, { configurable: true, value: undefined });
      globalThis.breraDesktopWriteQuickSave = async (...args) => {
        if (args[0] === key) { ready(); await hold; }
        return original(...args);
      };
      const first = firstStore.write(firstPayload, "browser", false);
      await started;
      let secondDispatched = false;
      const second = secondStore.write(Uint8Array.of(2), "browser", false).then(() => { secondDispatched = true; });
      await new Promise(resolve => setTimeout(resolve, 200));
      const serialized = !secondDispatched;
      release();
      await Promise.all([first, second]);
      const restored = await firstStore.read("browser", false);
      const auto = await fallbackStore.write(Uint8Array.of(3), "auto", false);
      return {
        serialized,
        roundTrip: restored?.length === firstPayload.length && restored.every((value, index) => value === firstPayload[index]),
        second: [...await secondStore.read("browser", false)],
        auto,
        fallback: [...await fallbackStore.read("auto", false)],
      };
    } finally {
      release();
      globalThis.breraDesktopWriteQuickSave = original;
      for (const [target, name, descriptor] of descriptors) {
        if (descriptor) Object.defineProperty(target, name, descriptor);
        else delete target[name];
      }
    }
  });
  assert.deepEqual(nativeWithoutBrowserLocks, { serialized: true, roundTrip: true, second: [2], auto: "browser", fallback: [3] });
  const stalledProjectRead = await nativePage.evaluate(async () => {
    let release;
    let readSignal;
    const provider = { ...fixtureProvider([], Uint8Array.of(9)), async readFile(_path, signal) {
      readSignal = signal;
      return new Promise(resolve => { release = resolve; });
    } };
    const store = new BreraQuickStoreTest.QuickStore(provider, "44".repeat(32), "", [], { operationTimeoutMs: 50 });
    try {
      await store.read("project", false);
      return null;
    } catch (error) {
      return { message: error.message, aborted: readSignal?.aborted };
    } finally {
      release?.(Uint8Array.of(9));
    }
  });
  assert.deepEqual(stalledProjectRead, { message: "Quick Load operation timed out. Retry.", aborted: true });
  const nativeReadTimeout = await nativePage.evaluate(async () => {
    const provider = fixtureProvider([], Uint8Array.of(9));
    const key = "45".repeat(32);
    const reader = new BreraQuickStoreTest.QuickStore(provider, key, "", [], { operationTimeoutMs: 75 });
    const writer = new BreraQuickStoreTest.QuickStore(provider, key);
    const original = globalThis.breraDesktopReadQuickSave;
    let finishRead;
    globalThis.breraDesktopReadQuickSave = () => new Promise(resolve => { finishRead = resolve; });
    try {
      const result = await reader.read("browser", false).then(() => "", error => error.name);
      const saved = await writer.write(Uint8Array.of(7, 8), "browser", false, AbortSignal.timeout(3000));
      return { result, entered: !!finishRead, saved };
    } finally {
      globalThis.breraDesktopReadQuickSave = original;
      finishRead?.("CQ==");
    }
  });
  assert.deepEqual(nativeReadTimeout, { result: "QuickSaveTimeoutError", entered: true, saved: "browser" });
  for (const blocked of ["listing", "file", "receipt"]) {
    const outcome = await nativePage.evaluate(async (blocked) => {
      const key = await BreraQuickStoreTest.projectQuickKey(`native-read-timeout-${blocked}`);
      let finishRead;
      const held = () => new Promise(resolve => { finishRead = resolve; });
      const provider = {
        ...fixtureProvider([], Uint8Array.of(9)),
        async list() { return blocked === "listing" ? held() : []; },
        async readFile() { return blocked === "file" ? held() : Uint8Array.of(9); },
        ...(blocked === "receipt" ? { async readFileForWriteWithReceipt() { return held(); } } : {}),
      };
      const reader = new BreraQuickStoreTest.QuickStore(provider, key, "", [], { operationTimeoutMs: 75 });
      const writer = new BreraQuickStoreTest.QuickStore(provider, key);
      try {
        const result = await (blocked === "receipt" ? reader.write(Uint8Array.of(1), "project", false) : reader.read("auto", false))
          .then(() => "", error => error.name);
        const entered = !!finishRead;
        const saved = await writer.write(Uint8Array.of(7, 8), "browser", false, AbortSignal.timeout(3000));
        return { result, entered, saved };
      } finally {
        finishRead?.(blocked === "listing" ? [] : blocked === "receipt" ? { data: Uint8Array.of(9) } : Uint8Array.of(9));
      }
    }, blocked);
    assert.deepEqual(outcome, { result: "QuickSaveTimeoutError", entered: true, saved: "browser" }, blocked);
  }
  const remountedSaves = await nativePage.evaluate(async () => {
    const api = BreraQuickStoreTest;
    const provider = fixtureProvider([], Uint8Array.of(9));
    const a = "scoped:native-path-test-a\0nested/project";
    const b = "scoped:native-path-test-b\0nested/project";
    const canonical = "scoped:native-directory-test\0nested/project";
    const legacy = await api.projectQuickKey(a);
    await new api.QuickStore(provider, legacy).write(Uint8Array.of(4), "browser", false);
    const first = await api.projectQuickKeys(a, "", [b], canonical);
    const second = await api.projectQuickKeys(b, "", [a], canonical);
    const firstStore = new api.QuickStore(provider, first.primary, "", first.aliases);
    const secondStore = new api.QuickStore(provider, second.primary, "", second.aliases);
    const migratedRead = [...await secondStore.read("browser", false)];
    const alternateLegacy = new api.QuickStore(provider, await api.projectQuickKey(b));
    await alternateLegacy.write(Uint8Array.of(6), "browser", false);
    const conflicting = await secondStore.read("browser", false).then(() => false, error => /conflicting quick saves/.test(error.message));
    await alternateLegacy.write(Uint8Array.of(4), "browser", false);
    await secondStore.write(Uint8Array.of(5), "browser", false);
    return { canonical: first.primary === second.primary, migratedRead, conflicting, shared: [...await firstStore.read("browser", false)] };
  });
  assert.deepEqual(remountedSaves, { canonical: true, migratedRead: [4], conflicting: true, shared: [5] });
  const reusedPath = await nativePage.evaluate(async () => {
    const api = BreraQuickStoreTest;
    const oldPath = "native-path:" + "a".repeat(64);
    const movedPath = "native-path:" + "b".repeat(64);
    const original = "native-physical:" + "c".repeat(64);
    const replacement = "native-physical:" + "d".repeat(64);
    const legacy = await api.projectQuickKeys(oldPath);
    const moved = await api.projectQuickKeys(movedPath, "", [oldPath], original);
    const reused = await api.projectQuickKeys(oldPath, "", [], replacement, [oldPath]);
    const provider = { ...fixtureProvider([], null), writable: false };
    const legacyStore = new api.QuickStore(provider, legacy.primary);
    const originalStore = new api.QuickStore(provider, moved.primary, "", moved.aliases, { nativePhysicalAliases: [original] });
    const newStore = new api.QuickStore(provider, reused.primary, "", reused.aliases, { nativePhysicalAliases: [replacement], ambiguousAliases: reused.ambiguous });
    await legacyStore.write(Uint8Array.of(42), "browser", false);
    const previous = [...await originalStore.read("browser", false)];
    const conflict = await newStore.read("browser", false).then(() => false, error => /reused project path/.test(error.message));
    await newStore.write(Uint8Array.of(33), "browser", false);
    return { previous, conflict, current: [...await newStore.read("browser", false)], original: [...await originalStore.read("browser", false)] };
  });
  assert.deepEqual(reusedPath, { previous: [42], conflict: true, current: [33], original: [42] });
  const manyNativeAliases = await nativePage.evaluate(async () => {
    const api = BreraQuickStoreTest;
    const identity = "native-path:" + "e".repeat(64);
    const canonical = "native-physical:" + "f".repeat(64);
    const aliases = Array.from({ length: 511 }, (_, index) => `native-path:${index.toString(16).padStart(64, "0")}`);
    const keys = await api.projectQuickKeys(identity, "", aliases, canonical);
    const provider = { ...fixtureProvider([], null), identity, writable: false };
    const store = new api.QuickStore(provider, keys.primary, "", keys.aliases, { nativePhysicalAliases: [canonical] });
    await store.write(Uint8Array.of(31), "browser", false);
    return [...await store.read("browser", false)];
  });
  assert.deepEqual(manyNativeAliases, [31]);
  assert.deepEqual(
    await nativePage.evaluate(async (key) => {
      const provider = fixtureProvider([], Uint8Array.of(9));
      return {
        browser: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("browser", false))],
        auto: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))],
      };
    }, nativeKey),
    { browser: [7, 8], auto: [9] },
  );
  assert.equal(
    await nativePage.evaluate(async (key) => {
      const provider = {
        ...fixtureProvider([], Uint8Array.of(9)),
        async writeFileIfUnchanged() { throw new Error("offline"); },
      };
      return new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(6, 7), "auto", false);
    }, nativeAutoKey),
    "browser",
  );
  assert.deepEqual(
    await nativePage.evaluate(async (key) => {
      const provider = fixtureProvider([], Uint8Array.of(9));
      return [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))];
    }, nativeAutoKey),
    [6, 7],
  );
  const nativeTransition = await nativePage.evaluate(async (key) => {
    let project = null;
    const provider = {
      kind: "local",
      identity: "native-transition",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() { return project?.slice() ?? null; },
      async writeFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (!project || project.some((value, index) => value !== expected[index])) return false;
        project = data.slice();
        return true;
      },
      async writeFileIfMissing(_path, data) {
        if (project) return false;
        project = data.slice();
        return true;
      },
      async deleteFile() {},
    };
    const offline = { ...provider, writable: false };
    await new BreraQuickStoreTest.QuickStore(offline, key).write(Uint8Array.of(1), "auto", false);
    await new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(2), "auto", false);
    return [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))];
  }, "e".repeat(64));
  assert.deepEqual(nativeTransition, [2]);
  const nativeCasRace = await nativePage.evaluate(async (key) => {
    let project = null;
    let release;
    let started;
    const paused = new Promise((resolve) => { release = resolve; });
    const firstStarted = new Promise((resolve) => { started = resolve; });
    const provider = {
      kind: "local",
      identity: "native-cas-race",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() { return project?.slice() ?? null; },
      async writeFile() {},
      async writeFileIfMissing(_path, data) {
        started();
        await paused;
        project = data.slice();
        return true;
      },
      async writeFileIfUnchanged() { return false; },
      async deleteFile() {},
    };
    const first = new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(1), "auto", false);
    await firstStarted;
    let secondDone = false;
    const second = new BreraQuickStoreTest.QuickStore({ ...provider, identity: "native-cas-other", writable: false }, key)
      .write(Uint8Array.of(2), "auto", false).finally(() => { secondDone = true; });
    await new Promise((resolve) => setTimeout(resolve, 150));
    const blocked = !secondDone;
    release();
    await first;
    await second;
    return { blocked, data: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))] };
  }, "f".repeat(64));
  assert.deepEqual(nativeCasRace, { blocked: true, data: [2] });
  const nativeProjectConflict = await nativePage.evaluate(async key => {
    let project = null;
    let releaseFirst, releaseSecond, firstStarted, secondStarted;
    const firstGate = new Promise(resolve => { releaseFirst = resolve; });
    const secondGate = new Promise(resolve => { releaseSecond = resolve; });
    const firstReady = new Promise(resolve => { firstStarted = resolve; });
    let secondReached = false;
    const secondReady = new Promise(resolve => { secondStarted = () => { secondReached = true; resolve(); }; });
    const provider = {
      kind: "local", identity: "native-project-first", writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() { return project?.slice() ?? null; },
      async writeFile() {}, async deleteFile() {},
      async writeFileIfMissing(_path, data) {
        firstStarted();
        await firstGate;
        project = data.slice();
        return true;
      },
    };
    await new BreraQuickStoreTest.QuickStore({ ...provider, writable: false }, key)
      .write(Uint8Array.of(0), "auto", false);
    const first = new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(1), "auto", false);
    await firstReady;
    const second = new BreraQuickStoreTest.QuickStore({
      ...provider, identity: "native-project-second",
      async writeFileIfUnchanged() { secondStarted(); await secondGate; return false; },
    }, key).write(Uint8Array.of(2), "auto", false).then(() => false, error => /changed outside/.test(error.message));
    await new Promise(resolve => setTimeout(resolve, 150));
    const blocked = !secondReached;
    releaseFirst();
    await first;
    await secondReady;
    releaseSecond();
    const conflicted = await second;
    return { blocked, conflicted, data: [...await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false)] };
  }, "9".repeat(64));
  assert.deepEqual(nativeProjectConflict, { blocked: true, conflicted: true, data: [1] });
  nativeQuickValues.set(nativeKey, { data: "%", authoritative: false });
  await assert.rejects(
    nativePage.evaluate(async (key) => new BreraQuickStoreTest.QuickStore(
      fixtureProvider([], Uint8Array.of(9)), key,
    ).read("browser", false), nativeKey),
  );
  nativeQuickJournals.set(nativeAutoKey, "{}");
  await assert.rejects(
    nativePage.evaluate(async (key) => new BreraQuickStoreTest.QuickStore(
      fixtureProvider([], Uint8Array.of(9)), key,
    ).read("auto", false), nativeAutoKey),
  );
  await checkAutoAliases(nativePage, true);
  const aliasSaveRace = await nativePage.evaluate(async () => {
    const path = `native-path:${"1".repeat(64)}`;
    const oldPath = `native-path:${"2".repeat(64)}`;
    const canonical = `native-physical:${"3".repeat(64)}`;
    const keys = await BreraQuickStoreTest.projectQuickKeys(path, "", [oldPath], canonical);
    const oldKey = await BreraQuickStoreTest.projectQuickKey(oldPath);
    const provider = (identity) => ({ identity, writable: false, async list() { return []; }, async readFile() { return null; } });
    const current = new BreraQuickStoreTest.QuickStore(provider(path), keys.primary, "", keys.aliases, { nativePhysicalAliases: [canonical] });
    const old = new BreraQuickStoreTest.QuickStore(provider(oldPath), oldKey);
    await old.write(Uint8Array.of(1), "auto", false);
    const originalWrite = globalThis.breraDesktopWriteQuickSave;
    let release;
    let entered;
    const blocked = new Promise((resolve) => { release = resolve; });
    const started = new Promise((resolve) => { entered = resolve; });
    let hold = true;
    globalThis.breraDesktopWriteQuickSave = async (...args) => {
      if (hold && args[0] === keys.primary) {
        hold = false;
        entered();
        await blocked;
      }
      return originalWrite(...args);
    };
    try {
      const writing = current.write(Uint8Array.of(9), "auto", false).then(() => "success", (error) => error.message);
      await started;
      await old.write(Uint8Array.of(2), "auto", false);
      release();
      return {
        result: await writing,
        current: [...await current.read("auto", false)],
        old: [...await old.read("auto", false)],
      };
    } finally {
      globalThis.breraDesktopWriteQuickSave = originalWrite;
    }
  });
  assert.deepEqual(aliasSaveRace, { result: "conflicting quick saves for the same project", current: [2], old: [2] });
  const pathOnlyRace = await nativePage.evaluate(async () => {
    const paths = [`native-path:${"4".repeat(64)}`, `native-path:${"5".repeat(64)}`];
    const keys = await Promise.all(paths.map((path, index) => BreraQuickStoreTest.projectQuickKeys(path, "", [paths[1 - index]])));
    const gate = [keys[0].primary, keys[1].primary].sort()[0];
    const extra = (BigInt(`0x${gate}`) - 1n).toString(16).padStart(64, "0");
    const provider = (identity) => ({ identity, writable: false, async list() { return []; }, async readFile() { return null; } });
    const stores = paths.map((path, index) => {
      const { primary, aliases } = keys[index];
      return new BreraQuickStoreTest.QuickStore(provider(path), primary, "", primary === gate ? aliases : [...aliases, extra], { operationTimeoutMs: 1000 });
    });
    const originalLock = globalThis.breraDesktopTryLockQuickSave;
    let first;
    let waiting;
    const gateAttempted = new Promise((resolve) => { waiting = resolve; });
    globalThis.breraDesktopTryLockQuickSave = async (...args) => {
      const token = await originalLock(...args);
      if (args[0] === gate && token && !first) {
        first = token;
        await gateAttempted;
      } else if (args[0] === gate && !token) waiting();
      return token;
    };
    try {
      return await Promise.all(stores.map((store, index) => store.write(Uint8Array.of(index + 1), "browser", false)));
    } finally {
      globalThis.breraDesktopTryLockQuickSave = originalLock;
    }
  });
  assert.deepEqual(pathOnlyRace, ["browser", "browser"]);

  const crossKey = "a".repeat(64);
  nativeQuickValues.set(crossKey, { data: btoa("old-fallback"), authoritative: true });
  let crossProject = [9];
  let releaseCrossWrite, crossWriteStarted, crossGate, crossStarted;
  const resetCrossGate = () => {
    crossGate = new Promise((resolve) => { releaseCrossWrite = resolve; });
    crossStarted = new Promise((resolve) => { crossWriteStarted = resolve; });
  };
  resetCrossGate();
  for (const testPage of [nativePage, nativePeer]) {
    await testPage.exposeFunction("breraCrossRead", async () => crossProject.slice());
    await testPage.exposeFunction("breraCrossWrite", async (data, expected) => {
      crossWriteStarted();
      await crossGate;
      if (expected.length !== crossProject.length || expected.some((value, index) => value !== crossProject[index])) return false;
      crossProject = data.slice();
      return true;
    });
  }
  await nativePeer.goto("http://127.0.0.1:" + server.address().port + "/");
  await installNativeQuick(nativePeer, "native-peer");
  for (const testPage of [nativePage, nativePeer]) {
    await testPage.evaluate(() => {
      globalThis.crossProvider = {
        kind: "local", identity: location.origin, writable: true,
        capabilities: { list: true, read: true, write: true, delete: true },
        async list() { return []; },
        async readFile() { return Uint8Array.from(await globalThis.breraCrossRead()); },
        async writeFileIfUnchanged(_path, data, expected) {
          return globalThis.breraCrossWrite([...data], [...expected]);
        },
      };
    });
  }
  await nativePage.evaluate((key) => {
    globalThis.crossWrite = new BreraQuickStoreTest.QuickStore(crossProvider, key).write(Uint8Array.of(7), "auto", false);
    void globalThis.crossWrite.catch(() => undefined);
  }, crossKey);
  await Promise.race([crossStarted, new Promise((_, reject) => setTimeout(() => reject(new Error("cross-origin write did not start")), 5_000))]);
  const cancelled = await nativePeer.evaluate(async (key) => {
    const controller = new AbortController();
    const read = new BreraQuickStoreTest.QuickStore(crossProvider, key).read("auto", false, controller.signal);
    setTimeout(() => controller.abort(), 30);
    try { await read; return "completed"; } catch (error) { return error.name; }
  }, crossKey);
  assert.equal(cancelled, "AbortError");
  await nativePeer.evaluate((key) => {
    globalThis.crossReadDone = false;
    globalThis.crossRead = new BreraQuickStoreTest.QuickStore(crossProvider, key).read("auto", false)
      .finally(() => { globalThis.crossReadDone = true; });
    void globalThis.crossRead.catch(() => undefined);
  }, crossKey);
  await nativePeer.waitForTimeout(200);
  assert.equal(await nativePeer.evaluate(() => globalThis.crossReadDone), false);
  releaseCrossWrite();
  assert.equal(await nativePage.evaluate(() => globalThis.crossWrite), "project");
  assert.deepEqual(await nativePeer.evaluate(async () => [...await globalThis.crossRead]), [7]);
  assert.equal(nativeQuickValues.get(crossKey).authoritative, false);
  assert.equal(nativeQuickLocks.size, 0);

  const lateKey = "8".repeat(64);
  nativeQuickValues.set(lateKey, { data: btoa("old-fallback"), authoritative: true });
  crossProject = [9];
  resetCrossGate();
  await nativePage.evaluate((key) => {
    globalThis.lateController = new AbortController();
    globalThis.lateWrite = new BreraQuickStoreTest.QuickStore(crossProvider, key)
      .write(Uint8Array.of(7), "auto", false, globalThis.lateController.signal);
    void globalThis.lateWrite.catch(() => undefined);
  }, lateKey);
  await Promise.race([crossStarted, new Promise((_, reject) => setTimeout(() => reject(new Error("late write did not start")), 5_000))]);
  const lateCancelled = await Promise.race([
    nativePage.evaluate(async () => {
      globalThis.lateController.abort();
      try { await globalThis.lateWrite; return "completed"; } catch (error) { return error.name; }
    }),
    new Promise((_, reject) => setTimeout(() => reject(new Error("cancelled write remained blocked")), 1_000)),
  ]);
  assert.equal(lateCancelled, "AbortError");
  await nativePeer.evaluate((key) => {
    globalThis.lateReadDone = false;
    globalThis.lateRead = new BreraQuickStoreTest.QuickStore(crossProvider, key).read("auto", false)
      .finally(() => { globalThis.lateReadDone = true; });
    void globalThis.lateRead.catch(() => undefined);
  }, lateKey);
  await nativePeer.waitForTimeout(200);
  assert.equal(await nativePeer.evaluate(() => globalThis.lateReadDone), false);
  releaseCrossWrite();
  assert.deepEqual(await nativePeer.evaluate(async () => [...await globalThis.lateRead]), [7]);
  assert.equal(nativeQuickValues.get(lateKey).authoritative, false);
  assert.equal(nativeQuickLocks.size, 0);

  const busyKey = "6".repeat(64);
  nativeQuickLocks.set(busyKey, { token: "external", pageId: "other", nonce: "other" });
  const busyResult = await nativePeer.evaluate(async (key) => {
    const original = globalThis.setTimeout;
    globalThis.setTimeout = (callback, delay, ...args) => original(callback, delay === 30_000 ? 50 : delay, ...args);
    try {
      await new BreraQuickStoreTest.QuickStore(crossProvider, key).read("auto", false);
      return "completed";
    } catch (error) {
      return error.message;
    } finally {
      globalThis.setTimeout = original;
    }
  }, busyKey);
  assert.match(busyResult, /still in progress.*Retry/);
  assert.equal(nativeQuickLocks.get(busyKey).token, "external");
  nativeQuickLocks.delete(busyKey);

  const timeoutKey = "7".repeat(64);
  nativeQuickValues.set(timeoutKey, { data: btoa("old-fallback"), authoritative: true });
  crossProject = [9];
  resetCrossGate();
  await nativePage.evaluate((key) => {
    globalThis.timedWrite = new BreraQuickStoreTest.QuickStore(crossProvider, key, "", [], { operationTimeoutMs: 500 })
      .write(Uint8Array.of(7), "auto", false)
      .then(() => ({ name: "completed" }), (error) => ({ name: error.name, message: error.message }));
  }, timeoutKey);
  await Promise.race([crossStarted, new Promise((_, reject) => setTimeout(() => reject(new Error("timed write did not start")), 5_000))]);
  const timeoutResult = await nativePage.evaluate(() => globalThis.timedWrite);
  assert.equal(timeoutResult.name, "QuickSaveUncertainError");
  assert.match(timeoutResult.message, /may have completed/);
  assert.equal(nativeQuickLocks.has(timeoutKey), true);
  assert.equal(nativeQuickJournals.has(timeoutKey), true);
  assert.equal(nativeQuickValues.get(timeoutKey).data, btoa("old-fallback"));
  const waitingResult = await nativePeer.evaluate(async (key) => {
    const original = globalThis.setTimeout;
    globalThis.setTimeout = (callback, delay, ...args) => original(callback, delay === 30_000 ? 50 : delay, ...args);
    try {
      await new BreraQuickStoreTest.QuickStore(crossProvider, key).read("auto", false);
      return "completed";
    } catch (error) {
      return error.message;
    } finally {
      globalThis.setTimeout = original;
    }
  }, timeoutKey);
  assert.match(waitingResult, /still in progress.*Retry/);
  assert.equal(nativeQuickLocks.has(timeoutKey), true);
  releaseCrossWrite();
  const releaseDeadline = Date.now() + 5_000;
  while (nativeQuickLocks.has(timeoutKey) && Date.now() < releaseDeadline) await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(nativeQuickLocks.has(timeoutKey), false);
  assert.deepEqual(await nativePeer.evaluate(async (key) => [...await new BreraQuickStoreTest.QuickStore(crossProvider, key).read("auto", false)], timeoutKey), [7]);
  assert.equal(nativeQuickJournals.has(timeoutKey), false);

  const uncertainKey = "5".repeat(64);
  nativeQuickValues.set(uncertainKey, { data: btoa("old-fallback"), authoritative: true });
  const uncertainResult = await nativePage.evaluate(async (key) => {
    const provider = {
      ...crossProvider,
      async writeFileIfUnchanged() {
        const error = new Error("connection lost after PUT");
        BreraQuickStoreTest.markWriteUncertain(error);
        throw error;
      },
    };
    try {
      await new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(8), "auto", false);
      return "completed";
    } catch (error) {
      return error.name;
    }
  }, uncertainKey);
  assert.equal(uncertainResult, "QuickSaveUncertainError");
  assert.equal(nativeQuickJournals.has(uncertainKey), true);
  assert.equal(nativeQuickValues.get(uncertainKey).data, btoa("old-fallback"));
  assert.equal(await nativePage.evaluate(async (key) => new TextDecoder().decode(await new BreraQuickStoreTest.QuickStore(crossProvider, key).read("auto", false)), uncertainKey), "old-fallback");
  assert.equal(nativeQuickJournals.has(uncertainKey), true);

  const verifyKey = "4".repeat(64);
  nativeQuickValues.set(verifyKey, { data: btoa("old-fallback"), authoritative: true });
  const failedVerification = await nativePage.evaluate(async (key) => {
    let stored = Uint8Array.of(9);
    let committed = false;
    const provider = {
      ...crossProvider,
      async readFile() {
        if (committed) throw new Error("verification unavailable");
        return stored.slice();
      },
      async writeFileIfUnchanged(_path, data) {
        stored = data.slice();
        committed = true;
        return true;
      },
    };
    try {
      await new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(8), "auto", false);
      return { name: "completed", stored: [...stored] };
    } catch (error) {
      return { name: error.name, stored: [...stored] };
    }
  }, verifyKey);
  assert.deepEqual(failedVerification, { name: "QuickSaveUncertainError", stored: [8] });
  assert.equal(nativeQuickJournals.has(verifyKey), true);
  assert.equal(nativeQuickValues.get(verifyKey).data, btoa("old-fallback"));
  await nativePeer.close();
  await nativePage.close();

  const page = await browser.newPage();
  const address = server.address();
  assert.ok(address && typeof address === "object");
  await page.goto(`http://127.0.0.1:${address.port}/`);
  await install(page, bundle);
  await checkEqualProjectRecovery(page, false);
  {
    const result = await page.evaluate(async () => {
      const originalFetch = globalThis.fetch;
      const cases = [];
      try {
        for (const kind of ["direct", "scoped", "overlay"]) {
          let bytes = Uint8Array.of(3), etag = '"old"';
          const requests = [];
          globalThis.fetch = async (_url, options = {}) => {
            const method = options.method ?? "GET";
            requests.push(method);
            if (method === "GET") return new Response(bytes.slice(), { status: 200, headers: { etag } });
            if (method === "PUT") {
              if (options.headers?.["If-Match"] !== etag) return new Response(null, { status: 412 });
              bytes = new Uint8Array(options.body);
              etag = '"new"';
              return new Response(null, { status: 204, headers: { etag } });
            }
            throw new Error(`unexpected ${method}`);
          };
          const base = new BreraQuickStoreTest.WebDavFileProvider(`https://receipt.invalid/${kind}/`);
          base.list = async (path) => {
            if (path === "") return [{ path: "game", directory: true }, { path: "sav", directory: true }];
            if (path === "game") return [{ path: "game/sav", directory: true }];
            if (path === "sav" || path === "game/sav") return [{ path: `${path}/brera_quick.brq`, directory: false }];
            return [];
          };
          const extension = {
            kind: "http", identity: `receipt-extension-${kind}`, writable: false,
            capabilities: { list: true, read: true, write: false, delete: false },
            async list() { return []; }, async readFile() { return null; }, async writeFile() {}, async deleteFile() {},
          };
          const provider = kind === "scoped" ? new BreraQuickStoreTest.ScopedFileProvider(base, "game") :
            kind === "overlay" ? new BreraQuickStoreTest.OverlayFileProvider(base, extension, kind) : base;
          const store = new BreraQuickStoreTest.QuickStore(provider, `receipt-${kind}`);
          const written = Uint8Array.of(4);
          const location = await store.write(written, "project", false);
          const owned = await provider.restoreFileIfOwned("sav/brera_quick.brq", Uint8Array.of(1), written);
          cases.push({ kind, location, requests, bytes: [...bytes], owned });
        }
      } finally {
        globalThis.fetch = originalFetch;
      }
      return cases;
    });
    assert.deepEqual(result, ["direct", "scoped", "overlay"].map((kind) => ({ kind, location: "project", requests: ["GET", "PUT", "GET"], bytes: [4], owned: false })));
  }
  {
    const result = await page.evaluate(async () => {
      const root = await navigator.storage.getDirectory();
      const original = FileSystemFileHandle.prototype.createWritable;
      const cases = [];
      for (const next of ["retry", "external"]) {
        const directory = await root.getDirectoryHandle(`quick-placeholder-${next}-${crypto.randomUUID()}`, { create: true });
        const store = new BreraQuickStoreTest.QuickStore(new BreraQuickStoreTest.LocalFileProvider(directory), `placeholder-${next}-${crypto.randomUUID()}`);
        await store.write(Uint8Array.of(7), "browser", false);
        FileSystemFileHandle.prototype.createWritable = async function (...args) {
          if (this.name === "brera_quick.brq") throw new DOMException("permission denied", "NotAllowedError");
          return original.apply(this, args);
        };
        let error;
        try { await store.write(Uint8Array.of(8), "project", false); }
        catch (reason) { error = reason.message; }
        finally { FileSystemFileHandle.prototype.createWritable = original; }
        const file = await (await directory.getDirectoryHandle("sav")).getFileHandle("brera_quick.brq");
        const size = (await file.getFile()).size;
        const fallback = [...await store.read("auto", false)];
        if (next === "retry") {
          await store.write(Uint8Array.of(8), "project", false);
        } else {
          const writable = await file.createWritable();
          await writable.write(Uint8Array.of(5));
          await writable.close();
        }
        cases.push({ next, error, size, fallback, after: [...await store.read("auto", false)] });
      }
      return cases;
    });
    assert.deepEqual(result, [
      { next: "retry", error: "project folder is not writable", size: 0, fallback: [7], after: [8] },
      { next: "external", error: "project folder is not writable", size: 0, fallback: [7], after: [5] },
    ]);
  }
  assert.deepEqual(await page.evaluate(() => {
    const provider = fixtureProvider([], Uint8Array.of(9));
    return [0, -1, Infinity, 0x8000_0000].map((operationTimeoutMs) => {
      try { new BreraQuickStoreTest.QuickStore(provider, "timeout-validation", "", [], { operationTimeoutMs }); return false; }
      catch (error) { return error instanceof RangeError; }
    });
  }), [true, true, true, true]);
  const uncertainBrowser = await page.evaluate(async () => {
    const key = "uncertain-browser-journal";
    const provider = {
      ...fixtureProvider([], Uint8Array.of(9)),
      async writeFileIfUnchanged() {
        const error = new Error("connection lost after PUT");
        BreraQuickStoreTest.markWriteUncertain(error);
        throw error;
      },
    };
    const store = new BreraQuickStoreTest.QuickStore(provider, key);
    let name;
    try { await store.write(Uint8Array.of(8), "auto", false); name = "completed"; }
    catch (error) { name = error.name; }
    const database = await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera", 1);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const hasJournal = () => new Promise((resolve, reject) => {
      const request = database.transaction("quick-saves", "readonly").objectStore("quick-saves")
        .get(`\0brera-pending-project\0${key}`);
      request.onsuccess = () => resolve(request.result !== undefined);
      request.onerror = () => reject(request.error);
    });
    const before = await hasJournal();
    const loaded = [...await store.read("auto", false)];
    const after = await hasJournal();
    database.close();
    return { name, before, after, loaded };
  });
  assert.deepEqual(uncertainBrowser, { name: "QuickSaveUncertainError", before: true, after: true, loaded: [9] });
  const unsupportedConditional = await page.evaluate(async () => {
    const provider = {
      ...fixtureProvider([], Uint8Array.of(9)),
      async writeFileIfUnchanged() {
        throw new BreraQuickStoreTest.ConditionalWriteUnsupportedError("WebDAV conditional writes require a strong ETag");
      },
    };
    try {
      await new BreraQuickStoreTest.QuickStore(provider, "unsupported-conditional").write(Uint8Array.of(8), "project", false);
      return "completed";
    } catch (error) {
      return `${error.name}: ${error.message}`;
    }
  });
  assert.match(unsupportedConditional, /^ConditionalWriteUnsupportedError: .*strong ETag/);
  await checkAutoAliases(page, false);
  const first = await page.evaluate(async () => {
    const writes = [];
    const provider = fixtureProvider(writes, Uint8Array.of(9));
    const store = new BreraQuickStoreTest.QuickStore(provider, "memory-project");
    const location = await store.write(Uint8Array.of(1, 2, 3), "auto", true);
    return {
      location,
      writes: writes.length,
      loaded: [...(await store.read("auto", true))],
    };
  });
  assert.deepEqual(first, { location: "session", writes: 0, loaded: [1, 2, 3] });

  const sessionLru = await page.evaluate(async () => {
    const provider = fixtureProvider([], Uint8Array.of(9));
    for (let index = 0; index < 33; index += 1) {
      await new BreraQuickStoreTest.QuickStore(provider, `session-lru-${index}`)
        .write(Uint8Array.of(index), "session", false);
    }
    return {
      oldest: await new BreraQuickStoreTest.QuickStore(provider, "session-lru-0")
        .read("session", false),
      newest: [...(await new BreraQuickStoreTest.QuickStore(provider, "session-lru-32")
        .read("session", false))],
    };
  });
  assert.deepEqual(sessionLru, { oldest: null, newest: [32] });

  await page.reload();
  await install(page, bundle);
  assert.deepEqual(
    await page.evaluate(async () => {
      const provider = fixtureProvider([], Uint8Array.of(9));
      return [...(await new BreraQuickStoreTest.QuickStore(provider, "memory-project").read("auto", true))];
    }),
    [9],
  );

  await page.evaluate(async () => {
    const store = new BreraQuickStoreTest.QuickStore(
      fixtureProvider([], Uint8Array.of(9)),
      "memory-browser",
    );
    return store.write(Uint8Array.of(4, 5), "browser", true);
  });
  await page.reload();
  await install(page, bundle);
  assert.deepEqual(
    await page.evaluate(async () => {
      const provider = fixtureProvider([], Uint8Array.of(9));
      return [...(await new BreraQuickStoreTest.QuickStore(provider, "memory-browser").read("browser", true))];
    }),
    [4, 5],
  );

  const memoryProject = await page.evaluate(async () => {
    const writes = [];
    const store = new BreraQuickStoreTest.QuickStore(
      fixtureProvider(writes, Uint8Array.of(9)),
      "memory-project-mode",
    );
    return {
      location: await store.write(Uint8Array.of(8), "project", true),
      writes: writes.length,
      loaded: [...(await store.read("project", true))],
    };
  });
  assert.deepEqual(memoryProject, { location: "session", writes: 0, loaded: [8] });

  const projectAuthority = await page.evaluate(async () => {
    const provider = fixtureProvider([], Uint8Array.of(9));
    const store = new BreraQuickStoreTest.QuickStore(provider, "memory-project-authority");
    await store.write(Uint8Array.of(11), "project", false);
    await provider.writeFile("sav/brera_quick.brq", Uint8Array.of(22));
    const cached = [...await store.read("session", false)];
    const project = [...await store.read("project", true)];
    const auto = [...await store.read("auto", true)];
    const location = await store.write(Uint8Array.of(33), "project", true);
    const alias = new BreraQuickStoreTest.QuickStore(provider, "memory-project-primary", "", ["memory-project-authority"]);
    return { cached, project, auto, location, memory: [...await alias.read("project", true)], disk: [...await store.read("project", false)] };
  });
  assert.deepEqual(projectAuthority, { cached: [11], project: [22], auto: [22], location: "session", memory: [33], disk: [22] });

  const browserStorageFailure = await page.evaluate(async () => {
    const writes = [];
    const provider = fixtureProvider(writes, Uint8Array.of(9));
    const store = new BreraQuickStoreTest.QuickStore(provider, "blocked-quick-database");
    await store.write(Uint8Array.of(7), "project", false);
    const open = IDBFactory.prototype.open;
    IDBFactory.prototype.open = function (name, ...args) {
      if (name === "brera") throw new DOMException("quick journal blocked", "SecurityError");
      return open.call(this, name, ...args);
    };
    const error = async (operation) => {
      try { await operation(); return null; }
      catch (failure) { return failure.message; }
    };
    try {
      return {
        autoLoad: await error(() => store.read("auto", false)),
        projectLoad: [...await store.read("project", false)],
        projectSave: await error(() => store.write(Uint8Array.of(8), "project", false)),
        autoSave: await error(() => store.write(Uint8Array.of(8), "auto", false)),
        writes: writes.length,
      };
    } finally {
      IDBFactory.prototype.open = open;
    }
  });
  const storageError = "browser quick-save storage is unavailable: quick journal blocked";
  assert.deepEqual(browserStorageFailure, {
    autoLoad: storageError, projectLoad: [7], projectSave: storageError, autoSave: storageError, writes: 1,
  });

  const project = await page.evaluate(async () => {
    const writes = [];
    const provider = fixtureProvider(writes, Uint8Array.of(9));
    const location = await new BreraQuickStoreTest.QuickStore(provider, "writable-project").write(
      Uint8Array.of(4),
      "auto",
      false,
    );
    return { location, paths: writes.map(({ path }) => path) };
  });
  assert.deepEqual(project, { location: "project", paths: ["sav/brera_quick.brq"] });

  const caseAwareProject = await page.evaluate(async () => {
    const files = new Map([["SAV/brera_quick.brq", Uint8Array.of(9)]]);
    const provider = {
      kind: "local",
      identity: "case-aware-quick",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list(path) {
        const entries = new Map();
        for (const candidate of files.keys()) {
          const parent = candidate.slice(0, candidate.lastIndexOf("/"));
          if (parent === path) entries.set(candidate, { path: candidate, directory: false });
          else if (path === "") entries.set(candidate.split("/", 1)[0], { path: candidate.split("/", 1)[0], directory: true });
        }
        return [...entries.values()];
      },
      async readFile(path) { return files.get(path)?.slice() ?? null; },
      async writeFile(path, data) { files.set(path, data.slice()); },
      async writeFileIfUnchanged(path, data, expected) {
        const current = files.get(path);
        if (!current || current.length !== expected.length || current.some((value, index) => value !== expected[index])) {
          return false;
        }
        files.set(path, data.slice());
        return true;
      },
      async writeFileIfMissing(path, data) {
        if (files.has(path)) return false;
        files.set(path, data.slice());
        return true;
      },
      async deleteFile(path) { files.delete(path); },
    };
    const unscoped = new BreraQuickStoreTest.QuickStore(provider, "case-aware-unscoped");
    const scoped = new BreraQuickStoreTest.QuickStore(provider, "case-aware-scoped", "a".repeat(64));
    const before = [...(await unscoped.read("project", false))];
    const location = await unscoped.write(Uint8Array.of(1), "project", false);
    await scoped.write(Uint8Array.of(2), "project", false);
    return {
      before,
      location,
      after: [...files.get("SAV/brera_quick.brq")],
      paths: [...files.keys()],
    };
  });
  assert.deepEqual(caseAwareProject, {
    before: [9],
    location: "project",
    after: [1],
    paths: ["SAV/brera_quick.brq", `SAV/brera_quick_${"a".repeat(64)}.brq`],
  });

  const scopedProjects = await page.evaluate(async () => {
    const writes = [];
    const provider = fixtureProvider(writes, Uint8Array.of(9));
    const alpha = "a".repeat(64);
    const beta = "b".repeat(64);
    await new BreraQuickStoreTest.QuickStore(provider, "alpha", alpha).write(
      Uint8Array.of(1),
      "project",
      false,
    );
    await new BreraQuickStoreTest.QuickStore(provider, "beta", beta).write(
      Uint8Array.of(2),
      "project",
      false,
    );
    return writes.map(({ path }) => path);
  });
  assert.deepEqual(scopedProjects, [
    `sav/brera_quick_${"a".repeat(64)}.brq`,
    `sav/brera_quick_${"b".repeat(64)}.brq`,
  ]);

  const unscopedQuickKey = await page.evaluate(async () => {
    const identity = "unscoped-project";
    const expected = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(`${identity}\0`),
    );
    return {
      actual: await BreraQuickStoreTest.projectQuickKey(identity),
      expected: [...new Uint8Array(expected)]
        .map((value) => value.toString(16).padStart(2, "0"))
        .join(""),
    };
  });
  assert.equal(unscopedQuickKey.actual, unscopedQuickKey.expected);

  const modes = await page.evaluate(async () => {
    const provider = fixtureProvider([], Uint8Array.of(9));
    const store = new BreraQuickStoreTest.QuickStore(provider, "mode-project");
    await store.write(Uint8Array.of(6), "browser", false);
    await store.write(Uint8Array.of(7), "session", false);
    return {
      project: [...(await store.read("project", false))],
      browser: [...(await store.read("browser", false))],
      session: [...(await store.read("session", false))],
      auto: [...(await store.read("auto", false))],
    };
  });
  assert.deepEqual(modes, {
    project: [9],
    browser: [6],
    session: [7],
    auto: [9],
  });

  const autoFallback = await page.evaluate(async () => {
    const provider = {
      ...fixtureProvider([], Uint8Array.of(9)),
      async writeFileIfUnchanged() { throw new Error("offline"); },
    };
    const store = new BreraQuickStoreTest.QuickStore(provider, "auto-browser-authority");
    return {
      location: await store.write(Uint8Array.of(8), "auto", false),
      auto: [...(await store.read("auto", false))],
    };
  });
  assert.deepEqual(autoFallback, { location: "browser", auto: [8] });
  const orderedFallback = await page.evaluate(async () => {
    let remote = Uint8Array.of(9);
    let release;
    const paused = new Promise((resolve) => { release = resolve; });
    let started;
    const firstStarted = new Promise((resolve) => { started = resolve; });
    let reads = 0;
    const provider = {
      kind: "local",
      identity: "ordered-browser-fallback",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() {
        if (reads++ === 0) {
          started();
          await paused;
          throw new Error("offline");
        }
        return remote.slice();
      },
      async writeFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (remote.length !== expected.length || remote.some((value, index) => value !== expected[index])) {
          return false;
        }
        remote = data.slice();
        return true;
      },
      async writeFileIfMissing(_path, data) {
        if (remote) return false;
        remote = data.slice();
        return true;
      },
      async deleteFile() {},
    };
    const first = new BreraQuickStoreTest.QuickStore(provider, "ordered-browser-fallback")
      .write(Uint8Array.of(1), "auto", false);
    await firstStarted;
    const second = new BreraQuickStoreTest.QuickStore(provider, "ordered-browser-fallback")
      .write(Uint8Array.of(2), "auto", false);
    release();
    return {
      writes: await Promise.all([first, second]),
      remote: [...remote],
      auto: [...(await new BreraQuickStoreTest.QuickStore(
        provider,
        "ordered-browser-fallback",
      ).read("auto", false))],
    };
  });
  assert.deepEqual(orderedFallback, { writes: ["browser", "project"], remote: [2], auto: [2] });
  await page.reload();
  await install(page, bundle);
  assert.deepEqual(
    await page.evaluate(async () => {
      const provider = fixtureProvider([], Uint8Array.of(9));
      return [...(await new BreraQuickStoreTest.QuickStore(
        provider,
        "auto-browser-authority",
      ).read("auto", false))];
    }),
    [8],
  );
  assert.deepEqual(
    await page.evaluate(async () => {
      const writes = [];
      const provider = fixtureProvider(writes, Uint8Array.of(9));
      const store = new BreraQuickStoreTest.QuickStore(provider, "auto-browser-authority");
      await store.write(Uint8Array.of(10), "project", false);
      return [...(await store.read("auto", false))];
    }),
    [10],
  );

  const conflictAuthority = await page.evaluate(async () => {
    const writes = [];
    const provider = fixtureProvider(writes, Uint8Array.of(1));
    const offline = {
      ...provider,
      async writeFileIfUnchanged() { throw new Error("offline"); },
    };
    const key = "conflict-project-authority";
    await new BreraQuickStoreTest.QuickStore(offline, key).write(Uint8Array.of(8), "auto", false);
    let message = "";
    try {
      await new BreraQuickStoreTest.QuickStore({
        ...provider,
        async writeFileIfUnchanged() { return false; },
      }, key).write(Uint8Array.of(9), "project", false);
    } catch (error) {
      message = error.message;
    }
    return {
      message,
      project: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("project", false))],
      auto: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))],
      writes: writes.length,
    };
  });
  assert.deepEqual(conflictAuthority, {
    message: "quick save changed outside Brera; reload before saving again",
    project: [1],
    auto: [8],
    writes: 0,
  });
  await page.addScriptTag({ content: bundle });
  assert.deepEqual(
    await page.evaluate(async () => [...(await new BreraQuickStoreTest.QuickStore(
      fixtureProvider([], Uint8Array.of(1)),
      "conflict-project-authority",
    ).read("auto", true))]),
    [8],
  );

  const changedConflictAuthority = await page.evaluate(async () => {
    let remote = Uint8Array.of(1);
    const provider = {
      kind: "local",
      identity: "changed-conflict-authority",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() { return remote.slice(); },
      async writeFile() {},
      async deleteFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (remote.some((value, index) => value !== expected[index])) return false;
        remote = data.slice();
        return true;
      },
      async writeFileIfMissing() { return false; },
    };
    const key = "changed-conflict-authority";
    await new BreraQuickStoreTest.QuickStore({
      ...provider,
      async writeFileIfUnchanged() { throw new Error("offline"); },
    }, key).write(Uint8Array.of(8), "auto", false);
    let compared = false;
    let message;
    try {
      await new BreraQuickStoreTest.QuickStore({
        ...provider,
        async writeFileIfUnchanged(_path, _data, _expected) {
          remote = Uint8Array.of(2);
          compared = true;
          return false;
        },
      }, key).write(Uint8Array.of(9), "project", false);
    } catch (error) { message = error.message; }
    return {
      compared,
      message,
      project: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("project", false))],
      auto: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))],
    };
  });
  assert.deepEqual(changedConflictAuthority, {
    compared: true,
    message: "quick save changed outside Brera; reload before saving again",
    project: [2],
    auto: [8],
  });

  await page.evaluate(() => {
    globalThis.failQuickFinalization = async (key, committed, write) => {
      const prototype = IDBObjectStore.prototype;
      const descriptor = Object.getOwnPropertyDescriptor(prototype, "delete");
      let injected = false;
      Object.defineProperty(prototype, "delete", {
        ...descriptor,
        value(value) {
          if (committed() && !injected && this.transaction.db.name === "brera" &&
            this.name === "quick-saves" && value === `\0brera-browser-authority\0${key}`) {
            injected = true;
            throw new Error("blocked finalize");
          }
          return descriptor.value.call(this, value);
        },
      });
      try {
        let failure;
        try { await write(); } catch (error) { failure = error; }
        if (!injected) throw new Error("finalization failure was not injected");
        if (failure?.message !== "project quick save completed, but browser fallback state could not be synchronized" ||
          failure.cause?.message !== "browser quick-save storage is unavailable: blocked finalize") {
          throw new Error(`unexpected finalization result: ${failure?.message ?? "success"}`);
        }
      } finally {
        Object.defineProperty(prototype, "delete", descriptor);
      }
    };
  });

  const priorCommittedConflict = await page.evaluate(async () => {
    let remote = Uint8Array.of(1);
    let firstCommitted = false;
    const provider = {
      kind: "local",
      identity: "prior-committed-conflict",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() { return remote.slice(); },
      async writeFile() {},
      async deleteFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (remote.some((value, index) => value !== expected[index])) return false;
        remote = data.slice();
        firstCommitted = true;
        return true;
      },
      async writeFileIfMissing() { return false; },
    };
    const key = "prior-committed-conflict";
    await new BreraQuickStoreTest.QuickStore({
      ...provider,
      async writeFileIfUnchanged() { throw new Error("offline"); },
    }, key).write(Uint8Array.of(8), "auto", false);
    await failQuickFinalization(key, () => firstCommitted, () =>
      new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(1), "project", false));
    const afterFinalizeFailure = [...await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false)];
    let conflictError;
    try {
      await new BreraQuickStoreTest.QuickStore({
        ...provider,
        async writeFileIfUnchanged() {
          remote = Uint8Array.of(2);
          return false;
        },
      }, key).write(Uint8Array.of(9), "project", false);
    } catch (error) { conflictError = error.message; }
    return {
      firstCommitted,
      afterFinalizeFailure,
      conflictError,
      project: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("project", false))],
      auto: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))],
    };
  });
  assert.equal(priorCommittedConflict.firstCommitted, true);
  assert.equal(priorCommittedConflict.conflictError, "quick save changed outside Brera; reload before saving again");
  assert.deepEqual(priorCommittedConflict.afterFinalizeFailure, [8]);
  assert.deepEqual(priorCommittedConflict.project, [2]);
  assert.deepEqual(priorCommittedConflict.auto, [8]);

  const committedAuthority = await page.evaluate(async () => {
    const writes = [];
    const original = fixtureProvider(writes, Uint8Array.of(1));
    let committed = false;
    const provider = {
      ...original,
      async writeFileIfUnchanged(...args) {
        const result = await original.writeFileIfUnchanged(...args);
        if (result) committed = true;
        return result;
      },
    };
    const offline = {
      ...provider,
      async writeFileIfUnchanged() { throw new Error("offline"); },
    };
    const key = "committed-project-authority";
    await new BreraQuickStoreTest.QuickStore(offline, key).write(Uint8Array.of(8), "auto", false);
    await failQuickFinalization(key, () => committed, () =>
      new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(9), "project", false));
    return {
      project: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("project", false))],
      auto: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))],
      writes: writes.length,
    };
  });
  assert.deepEqual(committedAuthority, {
    project: [9],
    auto: [9],
    writes: 1,
  });

  const externalAfterCommitted = await page.evaluate(async () => {
    let remote = Uint8Array.of(1);
    let committed = false;
    const provider = {
      kind: "local",
      identity: "external-after-committed",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() { return remote.slice(); },
      async writeFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (remote.length !== expected.length || remote.some((value, index) => value !== expected[index])) {
          return false;
        }
        remote = data.slice();
        committed = true;
        return true;
      },
      async writeFileIfMissing() { return false; },
      async deleteFile() {},
    };
    const key = "external-after-committed";
    await new BreraQuickStoreTest.QuickStore({
      ...provider,
      async writeFileIfUnchanged() { throw new Error("offline"); },
    }, key).write(Uint8Array.of(8), "auto", false);
    await failQuickFinalization(key, () => committed, () =>
      new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(9), "project", false));
    remote = Uint8Array.of(10);
    return [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))];
  });
  assert.deepEqual(externalAfterCommitted, [10]);

  const pendingReadFailure = await page.evaluate(async () => {
    let remote = Uint8Array.of(1);
    let committed = false;
    let failRead = false;
    const provider = {
      kind: "local",
      identity: "pending-read-failure",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() {
        if (failRead) {
          failRead = false;
          throw new Error("transient project read");
        }
        return remote.slice();
      },
      async writeFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (remote.length !== expected.length || remote.some((value, index) => value !== expected[index])) {
          return false;
        }
        remote = data.slice();
        committed = true;
        return true;
      },
      async writeFileIfMissing() { return false; },
      async deleteFile() {},
    };
    const key = "pending-read-failure";
    await new BreraQuickStoreTest.QuickStore({
      ...provider,
      async writeFileIfUnchanged() { throw new Error("offline"); },
    }, key).write(Uint8Array.of(8), "auto", false);
    await failQuickFinalization(key, () => committed, () =>
      new BreraQuickStoreTest.QuickStore(provider, key).write(Uint8Array.of(9), "project", false));
    failRead = true;
    let message = "";
    try {
      await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false);
    } catch (error) {
      message = error.message;
    }
    return {
      message,
      recovered: [...(await new BreraQuickStoreTest.QuickStore(provider, key).read("auto", false))],
    };
  });
  assert.deepEqual(pendingReadFailure, {
    message: "transient project read",
    recovered: [9],
  });

  const projectSnapshotReads = await page.evaluate(async () => {
    const cases = [];
    for (const initial of [Uint8Array.of(2), null]) {
      const key = `read-snapshot-${initial ? "existing" : "missing"}`;
      let project = initial;
      let reads = 0;
      const interrupt = async () => { throw new Error("interrupted before commit"); };
      const provider = {
        identity: key, kind: "local", writable: true,
        capabilities: { list: true, read: true, write: true, delete: true },
        async list() { return []; },
        async readFile() { reads++; return project?.slice() ?? null; },
        writeFileIfMissing: interrupt,
        writeFileIfUnchanged: interrupt,
      };
      const store = new BreraQuickStoreTest.QuickStore(provider, key);
      const failure = await store.write(Uint8Array.of(3), "project", false).catch(error => error.message);
      if (failure !== "project folder is not writable") throw new Error(`unexpected write result: ${failure}`);
      reads = 0;
      const first = await store.read("auto", false);
      const firstReads = reads;
      project = Uint8Array.of(4);
      reads = 0;
      const retry = await store.read("auto", false);
      cases.push({ first: first && [...first], firstReads, retry: [...retry], retryReads: reads });
    }
    return cases;
  });
  assert.deepEqual(projectSnapshotReads, [
    { first: [2], firstReads: 1, retry: [4], retryReads: 1 },
    { first: null, firstReads: 1, retry: [4], retryReads: 1 },
  ]);

  const nonAuthoritativeReadFailure = await page.evaluate(async () => {
    let remote = Uint8Array.of(1);
    let failRead = false;
    const provider = {
      kind: "local",
      identity: "non-authoritative-read-failure",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() {
        if (failRead) {
          failRead = false;
          throw new Error("transient project read");
        }
        return remote.slice();
      },
      async writeFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (remote.length !== expected.length || remote.some((value, index) => value !== expected[index])) {
          return false;
        }
        remote = data.slice();
        return true;
      },
      async writeFileIfMissing() { return false; },
      async deleteFile() {},
    };
    const key = "non-authoritative-read-failure";
    const store = new BreraQuickStoreTest.QuickStore(provider, key);
    await store.write(Uint8Array.of(8), "browser", false);
    await store.write(Uint8Array.of(9), "project", false);
    failRead = true;
    let message = "";
    try {
      await store.read("auto", false);
    } catch (error) {
      message = error.message;
    }
    return { message, recovered: [...(await store.read("auto", false))] };
  });
  assert.deepEqual(nonAuthoritativeReadFailure, {
    message: "transient project read",
    recovered: [9],
  });

  const pendingReadLock = await page.evaluate(async () => {
    let remote = Uint8Array.of(1);
    let release;
    const paused = new Promise((resolve) => { release = resolve; });
    let start;
    const started = new Promise((resolve) => { start = resolve; });
    const provider = {
      kind: "local",
      identity: "pending-read-lock",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() {
        start();
        await paused;
        return remote.slice();
      },
      async writeFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (remote.length !== expected.length || remote.some((value, index) => value !== expected[index])) {
          return false;
        }
        remote = data.slice();
        return true;
      },
      async writeFileIfMissing() { return false; },
      async deleteFile() {},
    };
    const key = "pending-read-lock";
    await new BreraQuickStoreTest.QuickStore({
      ...provider,
      async readFile() { return Uint8Array.of(1); },
      async writeFileIfUnchanged() { throw new Error("offline"); },
    }, key).write(Uint8Array.of(8), "auto", false);
    const writer = new BreraQuickStoreTest.QuickStore(provider, key)
      .write(Uint8Array.of(9), "project", false);
    await started;
    let readerFinished = false;
    const reader = new BreraQuickStoreTest.QuickStore(provider, key)
      .read("auto", false)
      .then((data) => {
        readerFinished = true;
        return data;
      });
    await new Promise((resolve) => setTimeout(resolve, 0));
    const finishedBeforeRelease = readerFinished;
    release();
    await writer;
    return {
      finishedBeforeRelease,
      value: [...(await reader)],
    };
  });
  assert.deepEqual(pendingReadLock, { finishedBeforeRelease: false, value: [9] });

  const continuation = await page.evaluate(async () => {
    const console = { version: 1, lines: [], log: [], printing: [], html: [] };
    return {
      scoped: BreraQuickStoreTest.decodeQuickContinuation(
        await BreraQuickStoreTest.encodeQuickContinuation(Uint8Array.of(1), console, "a".repeat(64), "extension-a"),
      ),
      unlabelled: BreraQuickStoreTest.decodeQuickContinuation(
        await BreraQuickStoreTest.encodeQuickContinuation(Uint8Array.of(2), console, "b".repeat(64)),
      ),
    };
  });
  assert.equal(continuation.scoped.fingerprint, "extension-a");
  assert.equal(continuation.unlabelled.fingerprint, undefined);

  const identities = await page.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const first = await root.getDirectoryHandle("brera-identity-a", { create: true });
    const same = await root.getDirectoryHandle("brera-identity-a");
    const second = await root.getDirectoryHandle("brera-identity-b", { create: true });
    const provider = new BreraQuickStoreTest.LocalFileProvider(first);
    return {
      first: await BreraQuickStoreTest.persistentProviderIdentity(provider.identity),
      same: await BreraQuickStoreTest.persistentProviderIdentity(
        new BreraQuickStoreTest.LocalFileProvider(same).identity,
      ),
      second: await BreraQuickStoreTest.persistentProviderIdentity(
        new BreraQuickStoreTest.LocalFileProvider(second).identity,
      ),
    };
  });
  assert.equal(identities.first, identities.same);
  assert.notEqual(identities.first, identities.second);
  await page.reload();
  await install(page, bundle);
  const reloadedIdentity = await page.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const handle = await root.getDirectoryHandle("brera-identity-a");
    const provider = new BreraQuickStoreTest.LocalFileProvider(handle);
    return BreraQuickStoreTest.persistentProviderIdentity(provider.identity);
  });
  assert.equal(reloadedIdentity, identities.first);

  const concurrentPagePromise = page.waitForEvent("popup");
  await page.evaluate(() => window.open(location.href, "_blank"));
  const concurrentPage = await concurrentPagePromise;
  await concurrentPage.waitForLoadState();
  await install(concurrentPage, bundle);
  await page.evaluate(() => {
    localStorage.removeItem("brera-quick-lock-held");
    localStorage.removeItem("brera-quick-lock-release");
    localStorage.removeItem("brera-quick-lock-b-done");
  });
  const delayedBrowserWrite = page.evaluate(async () => {
    const locks = navigator.locks;
    const originalOpen = indexedDB.open;
    const openDescriptor = Object.getOwnPropertyDescriptor(indexedDB, "open");
    Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
    Object.defineProperty(indexedDB, "open", {
      configurable: true,
      value(name, ...args) {
        const request = originalOpen.call(indexedDB, name, ...args);
        if (name !== "brera") return request;
        const proxy = {};
        for (const property of ["result", "error", "transaction"]) {
          Object.defineProperty(proxy, property, { get: () => request[property] });
        }
        request.onupgradeneeded = (event) => proxy.onupgradeneeded?.call(proxy, event);
        request.onerror = (event) => proxy.onerror?.call(proxy, event);
        request.onblocked = (event) => proxy.onblocked?.call(proxy, event);
        request.onsuccess = (event) => {
          localStorage.setItem("brera-quick-lock-held", "1");
          const finish = () => {
            if (localStorage.getItem("brera-quick-lock-release")) {
              proxy.onsuccess?.call(proxy, event);
            } else setTimeout(finish, 0);
          };
          finish();
        };
        return proxy;
      },
    });
    try {
      return await new BreraQuickStoreTest.QuickStore(
        fixtureProvider([], Uint8Array.of(0)),
        "browser-lock-fallback",
      ).write(Uint8Array.of(1), "browser", false);
    } finally {
      if (openDescriptor) Object.defineProperty(indexedDB, "open", openDescriptor);
      else delete indexedDB.open;
      Object.defineProperty(navigator, "locks", { configurable: true, value: locks });
    }
  });
  await page.waitForFunction(() => localStorage.getItem("brera-quick-lock-held") === "1");
  const newerBrowserWrite = concurrentPage.evaluate(async () => {
    const locks = navigator.locks;
    Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
    try {
      const result = await new BreraQuickStoreTest.QuickStore(
        fixtureProvider([], Uint8Array.of(0)),
        "browser-lock-fallback",
      ).write(Uint8Array.of(2), "browser", false);
      localStorage.setItem("brera-quick-lock-b-done", "1");
      return result;
    } finally {
      Object.defineProperty(navigator, "locks", { configurable: true, value: locks });
    }
  });
  await page.waitForTimeout(50);
  assert.equal(await page.evaluate(() => localStorage.getItem("brera-quick-lock-b-done")), null);
  await page.evaluate(() => localStorage.setItem("brera-quick-lock-release", "1"));
  assert.deepEqual(await Promise.all([delayedBrowserWrite, newerBrowserWrite]), ["browser", "browser"]);
  assert.deepEqual(
    await concurrentPage.evaluate(async () => [...(await new BreraQuickStoreTest.QuickStore(
      fixtureProvider([], Uint8Array.of(0)),
      "browser-lock-fallback",
    ).read("browser", false))]),
    [2],
  );
  const [concurrentFirst, concurrentSecond] = await Promise.all([
    page.evaluate(async () => {
      const root = await navigator.storage.getDirectory();
      const handle = await root.getDirectoryHandle("brera-identity-concurrent", { create: true });
      return BreraQuickStoreTest.persistentProviderIdentity(
        new BreraQuickStoreTest.LocalFileProvider(handle).identity,
      );
    }),
    concurrentPage.evaluate(async () => {
      const root = await navigator.storage.getDirectory();
      const handle = await root.getDirectoryHandle("brera-identity-concurrent", { create: true });
      return BreraQuickStoreTest.persistentProviderIdentity(
        new BreraQuickStoreTest.LocalFileProvider(handle).identity,
      );
    }),
  ]);
  assert.equal(concurrentFirst, concurrentSecond);

  const [leaseIdentityFirst, leaseIdentitySecond] = await Promise.all([
    page.evaluate(async () => {
      const locks = navigator.locks;
      Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
      try {
        const root = await navigator.storage.getDirectory();
        const handle = await root.getDirectoryHandle("brera-identity-lease", { create: true });
        return await BreraQuickStoreTest.persistentProviderIdentity(
          new BreraQuickStoreTest.LocalFileProvider(handle).identity,
        );
      } finally {
        Object.defineProperty(navigator, "locks", { configurable: true, value: locks });
      }
    }),
    concurrentPage.evaluate(async () => {
      const locks = navigator.locks;
      Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
      try {
        const root = await navigator.storage.getDirectory();
        const handle = await root.getDirectoryHandle("brera-identity-lease", { create: true });
        return await BreraQuickStoreTest.persistentProviderIdentity(
          new BreraQuickStoreTest.LocalFileProvider(handle).identity,
        );
      } finally {
        Object.defineProperty(navigator, "locks", { configurable: true, value: locks });
      }
    }),
  ]);
  assert.equal(leaseIdentityFirst, leaseIdentitySecond);

  await page.evaluate(async () => {
    localStorage.removeItem("brera-cas-a");
    localStorage.removeItem("brera-cas-b");
    const root = await navigator.storage.getDirectory();
    const directory = await root.getDirectoryHandle("brera-cas-lease", { create: true });
    const writable = await (await directory.getFileHandle("quick.brq", { create: true })).createWritable();
    await writable.write(Uint8Array.of(0));
    await writable.close();
  });
  const noLockCas = await Promise.all([
    page.evaluate(async () => {
      const locks = navigator.locks;
      Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
      try {
        localStorage.setItem("brera-cas-a", "1");
        while (!localStorage.getItem("brera-cas-b")) await new Promise((resolve) => setTimeout(resolve, 0));
        const root = await navigator.storage.getDirectory();
        const directory = await root.getDirectoryHandle("brera-cas-lease");
        return await new BreraQuickStoreTest.LocalFileProvider(directory)
          .writeFileIfUnchanged("quick.brq", Uint8Array.of(1), Uint8Array.of(0));
      } finally {
        Object.defineProperty(navigator, "locks", { configurable: true, value: locks });
      }
    }),
    concurrentPage.evaluate(async () => {
      const locks = navigator.locks;
      Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
      try {
        localStorage.setItem("brera-cas-b", "1");
        while (!localStorage.getItem("brera-cas-a")) await new Promise((resolve) => setTimeout(resolve, 0));
        const root = await navigator.storage.getDirectory();
        const directory = await root.getDirectoryHandle("brera-cas-lease");
        return await new BreraQuickStoreTest.LocalFileProvider(directory)
          .writeFileIfUnchanged("quick.brq", Uint8Array.of(2), Uint8Array.of(0));
      } finally {
        Object.defineProperty(navigator, "locks", { configurable: true, value: locks });
      }
    }),
  ]);
  assert.deepEqual(noLockCas.sort(), [false, true]);

  const leaseFence = await page.evaluate(async () => {
    const locks = navigator.locks;
    Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
    let data = Uint8Array.of(0);
    let closed = false;
    let aborted = false;
    let enter;
    let release;
    let file;
    const entered = new Promise((resolve) => { enter = resolve; });
    const paused = new Promise((resolve) => { release = resolve; });
    const storage = await navigator.storage.getDirectory();
    const directoryName = `lease-fence-${crypto.randomUUID()}`;
    const root = await storage.getDirectoryHandle(directoryName, { create: true });
    root.getFileHandle = async () => {
      file ??= {
        async isSameEntry(other) { return other === file; },
        async getFile() { return { arrayBuffer: async () => data.slice().buffer }; },
        async createWritable() {
          let next = data;
          return {
            async write(value) {
              next = new Uint8Array(value);
              enter();
              await paused;
            },
            async close() { closed = true; data = next; },
            async abort() { aborted = true; },
          };
        },
      };
      return file;
    };
    const provider = new BreraQuickStoreTest.LocalFileProvider(root);
    const identity = await BreraQuickStoreTest.persistentProviderIdentity(provider.identity);
    const pending = provider.writeFileIfUnchanged("quick.brq", Uint8Array.of(1), Uint8Array.of(0))
      .then(() => "accepted", (error) => error.message);
    await entered;
    const database = await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-local-locks", 1);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const name = `brera-local-write:${identity}\0quick.brq`;
    await new Promise((resolve, reject) => {
      const transaction = database.transaction("locks", "readwrite");
      transaction.objectStore("locks").put({
        name,
        owner: "stolen",
        expiresAt: Date.now() + 60_000,
      });
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(transaction.error);
    });
    release();
    const result = await pending;
    await new Promise((resolve, reject) => {
      const transaction = database.transaction("locks", "readwrite");
      transaction.objectStore("locks").delete(name);
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(transaction.error);
    });
    database.close();
    await storage.removeEntry(directoryName, { recursive: true });
    Object.defineProperty(navigator, "locks", { configurable: true, value: locks });
    return { result, data: [...data], closed, aborted };
  });
  assert.deepEqual(leaseFence, {
    result: "cross-tab local lock ownership was lost",
    data: [0],
    closed: false,
    aborted: true,
  });

  const leaseAbort = await page.evaluate(async () => {
    const locks = navigator.locks;
    Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
    let reads = 0;
    const storage = await navigator.storage.getDirectory();
    const directoryName = `lease-abort-${crypto.randomUUID()}`;
    const root = await storage.getDirectoryHandle(directoryName, { create: true });
    root.getFileHandle = async () => {
      reads += 1;
      throw new Error("file access should not start");
    };
    const provider = new BreraQuickStoreTest.LocalFileProvider(root);
    const identity = await BreraQuickStoreTest.persistentProviderIdentity(provider.identity);
    const database = await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-local-locks", 1);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const name = `brera-local-write:${identity}\0quick.brq`;
    await new Promise((resolve, reject) => {
      const transaction = database.transaction("locks", "readwrite");
      transaction.objectStore("locks").put({
        name,
        owner: "held",
        expiresAt: Date.now() + 60_000,
      });
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(transaction.error);
    });
    const controller = new AbortController();
    const pending = provider.writeFileIfUnchanged(
      "quick.brq",
      Uint8Array.of(1),
      Uint8Array.of(0),
      controller.signal,
    )
      .then(() => "accepted", (error) => error.name);
    await new Promise((resolve) => setTimeout(resolve, 50));
    controller.abort();
    const result = await pending;
    await new Promise((resolve, reject) => {
      const transaction = database.transaction("locks", "readwrite");
      transaction.objectStore("locks").delete(name);
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(transaction.error);
    });
    database.close();
    await storage.removeEntry(directoryName, { recursive: true });
    Object.defineProperty(navigator, "locks", { configurable: true, value: locks });
    return { result, reads };
  });
  assert.deepEqual(leaseAbort, { result: "AbortError", reads: 0 });
  await concurrentPage.close();

  const oversized = await page.evaluate(async () => {
    const store = new BreraQuickStoreTest.QuickStore(
      fixtureProvider([], new Uint8Array(64 * 1024 * 1024 + 1)),
      "oversized-project",
    );
    try {
      await store.read("project", false);
    } catch (error) {
      return error.message;
    }
    return "accepted";
  });
  assert.match(oversized, /quick save exceeds/);

  const abortedRead = await page.evaluate(async () => {
    let signalSeen = false;
    let begin;
    const started = new Promise((resolve) => { begin = resolve; });
    const provider = {
      ...fixtureProvider([], Uint8Array.of(9)),
      async readFile(_path, signal) {
        signalSeen = signal instanceof AbortSignal;
        begin();
        await new Promise((_resolve, reject) =>
          signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")), { once: true }),
        );
        return Uint8Array.of(9);
      },
    };
    const controller = new AbortController();
    const pending = new BreraQuickStoreTest.QuickStore(provider, "aborted-read")
      .read("project", false, controller.signal)
      .then(() => "accepted", (error) => error.name);
    await started;
    controller.abort();
    return { signalSeen, result: await pending };
  });
  assert.deepEqual(abortedRead, { signalSeen: true, result: "AbortError" });

  const failed = await page.evaluate(async () => {
    const provider = {
      ...fixtureProvider([], Uint8Array.of(9)),
      async writeFile() { throw new Error("write failed"); },
      async writeFileIfUnchanged() { throw new Error("write failed"); },
    };
    const store = new BreraQuickStoreTest.QuickStore(provider, "failed-project");
    let message = "";
    try {
      await store.write(Uint8Array.of(7), "project", false);
    } catch (error) {
      message = error.message;
    }
    return { message, session: await store.read("session", false) };
  });
  assert.match(failed.message, /not writable/);
  assert.equal(failed.session, null);

  const conflict = await page.evaluate(async () => {
    let remote = Uint8Array.of(0);
    let release;
    const paused = new Promise((resolve) => {
      release = resolve;
    });
    let firstRead;
    const firstReadStarted = new Promise((resolve) => {
      firstRead = resolve;
    });
    let reads = 0;
    const provider = {
      ...fixtureProvider([], remote),
      async readFile() {
        if (reads++ === 0) {
          firstRead();
          await paused;
        }
        return remote.slice();
      },
      async writeFileIfUnchanged(_path, data, expected) {
        if (remote.length !== expected.length || remote.some((value, index) => value !== expected[index])) {
          return false;
        }
        remote = data.slice();
        return true;
      },
      async writeFileIfMissing(_path, data) {
        if (remote) return false;
        remote = data.slice();
        return true;
      },
    };
    const first = new BreraQuickStoreTest.QuickStore(provider, "conflict-project-before");
    const second = new BreraQuickStoreTest.QuickStore(provider, "conflict-project-after");
    const stale = first.write(Uint8Array.of(1), "auto", false);
    await firstReadStarted;
    const fresh = second.write(Uint8Array.of(2), "auto", false);
    release();
    return {
      stale: await stale,
      fresh: await fresh,
      remote: [...remote],
      browser: await new BreraQuickStoreTest.QuickStore(provider, "conflict-project-before").read("browser", false),
    };
  });
  assert.equal(conflict.stale, "project");
  assert.equal(conflict.fresh, "project");
  assert.deepEqual(conflict.remote, [2]);
  assert.equal(conflict.browser, null);

  const overlayQuick = await page.evaluate(async () => {
    let baseQuick = Uint8Array.of(1);
    const base = {
      kind: "local",
      identity: "overlay-base",
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() { return baseQuick.slice(); },
      async writeFile() {},
      async writeFileIfUnchanged(_path, data, expected) {
        if (baseQuick.some((value, index) => value !== expected[index]) || baseQuick.length !== expected.length) {
          return false;
        }
        baseQuick = data.slice();
        return true;
      },
      async writeFileIfMissing(_path, data) {
        if (baseQuick) return false;
        baseQuick = data.slice();
        return true;
      },
      async deleteFile() {},
    };
    const extension = {
      ...base,
      identity: "overlay-extension",
      writable: false,
      capabilities: { list: true, read: true, write: false, delete: false },
      async readFile() { return Uint8Array.of(9); },
      async writeFile() { throw new Error("read-only"); },
      async deleteFile() { throw new Error("read-only"); },
    };
    const store = new BreraQuickStoreTest.QuickStore(
      new BreraQuickStoreTest.OverlayFileProvider(base, extension, "extension"),
      "overlay-quick",
    );
    return {
      write: await store.write(Uint8Array.of(2), "project", false),
      project: [...(await store.read("project", false))],
      auto: [...(await store.read("auto", false))],
      base: [...baseQuick],
    };
  });
  assert.deepEqual(overlayQuick, { write: "project", project: [2], auto: [2], base: [2] });

  const overlayCaseQuick = await page.evaluate(async () => {
    const baseFiles = new Map([["SAV/existing.sav", Uint8Array.of(3)]]);
    const extensionFiles = new Map([["sav/unrelated.sav", Uint8Array.of(9)]]);
    const writes = [];
    const makeProvider = (files, identity, writable) => ({
      kind: "local",
      identity,
      writable,
      capabilities: { list: true, read: true, write: writable, delete: writable },
      async list(path) {
        const entries = new Map();
        for (const candidate of files.keys()) {
          const parts = candidate.split("/");
          const parent = parts.slice(0, -1).join("/");
          if (parent === path) entries.set(candidate, { path: candidate, directory: false });
          else if (parent.startsWith(path ? `${path}/` : "")) {
            const child = parts[path ? path.split("/").length : 0];
            const childPath = path ? `${path}/${child}` : child;
            entries.set(childPath, { path: childPath, directory: true });
          }
        }
        return [...entries.values()];
      },
      async readFile(path) { return files.get(path)?.slice() ?? null; },
      async readFileForWrite(path) { return files.get(path)?.slice() ?? null; },
      async writeFile(path, data) { files.set(path, data.slice()); },
      async writeFileIfMissing(path, data) {
        writes.push(path);
        if (files.has(path)) return false;
        files.set(path, data.slice());
        return true;
      },
      async deleteFile(path) { files.delete(path); },
    });
    const base = makeProvider(baseFiles, "overlay-case-base", true);
    const extension = makeProvider(extensionFiles, "overlay-case-extension", false);
    const store = new BreraQuickStoreTest.QuickStore(
      new BreraQuickStoreTest.OverlayFileProvider(base, extension, "case-extension"),
      "overlay-case-quick",
    );
    await store.write(Uint8Array.of(2), "project", false);
    return { writes, paths: [...baseFiles.keys()] };
  });
  assert.deepEqual(overlayCaseQuick, {
    writes: ["SAV/brera_quick.brq"],
    paths: ["SAV/existing.sav", "SAV/brera_quick.brq"],
  });
  const identityRace = await page.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle(`identity-race-${crypto.randomUUID()}`, { create: true });
    const provider = new BreraQuickStoreTest.LocalFileProvider(dir);
    const getAll = IDBObjectStore.prototype.getAll;
    const originalResolve = FileSystemDirectoryHandle.prototype.resolve;
    let fail = true;
    let release;
    let enter;
    const gate = new Promise((resolve) => { release = resolve; });
    const waiting = new Promise((resolve) => { enter = resolve; });
    let held = false;
    IDBObjectStore.prototype.getAll = function (...args) {
      if (fail && this.transaction.db.name === "brera-local-identities") {
        fail = false;
        throw new DOMException("temporary outage", "UnknownError");
      }
      return getAll.apply(this, args);
    };
    FileSystemDirectoryHandle.prototype.resolve = async function (...args) {
      const result = await originalResolve.apply(this, args);
      if (!held && await this.isSameEntry(dir)) { held = true; enter(); await gate; }
      return result;
    };
    try {
      const write = provider.writeFile("race.txt", Uint8Array.of(1));
      await waiting;
      let completed = false;
      const identity = BreraQuickStoreTest.persistentProviderIdentity(provider.identity).then((value) => { completed = true; return value; });
      await new Promise((resolve) => setTimeout(resolve, 50));
      const blocked = !completed;
      release();
      await write;
      const before = await identity;
      const after = await BreraQuickStoreTest.persistentProviderIdentity(provider.identity);
      const keys = await BreraQuickStoreTest.projectQuickKeys(provider.identity);
      return { blocked, same: before === after, aliases: keys.aliases.length };
    } finally {
      release();
      IDBObjectStore.prototype.getAll = getAll;
      FileSystemDirectoryHandle.prototype.resolve = originalResolve;
    }
  });
  assert.deepEqual(identityRace, { blocked: true, same: true, aliases: 0 });

  const aliases = await page.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle(`identity-alias-${crypto.randomUUID()}`, { create: true });
    const provider = new BreraQuickStoreTest.LocalFileProvider(dir);
    const db = await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-local-identities", 1);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    await new Promise((resolve, reject) => {
      const tx = db.transaction("directories", "readwrite");
      for (const id of ["000-alias-test", "001-alias-test", "002-alias-test"]) tx.objectStore("directories").put({ id, handle: dir });
      tx.oncomplete = resolve;
      tx.onerror = () => reject(tx.error);
    });
    db.close();
    const { primary, aliases } = await BreraQuickStoreTest.projectQuickKeys(provider.identity);
    const scoped = await BreraQuickStoreTest.projectQuickKeys(`scoped:${provider.identity}\0sub`, "extension");
    const scopedPrimary = await BreraQuickStoreTest.projectQuickKey(`scoped:${provider.identity}\0sub`, "extension");
    const make = (key, other = []) => new BreraQuickStoreTest.QuickStore(provider, key, "", other);
    await make(aliases[0]).write(Uint8Array.of(7), "browser", false);
    const recovered = await make(primary, aliases).read("browser", false);
    await make(aliases[1]).write(Uint8Array.of(7), "browser", false);
    const identical = await make(primary, aliases).read("browser", false);
    await make(aliases[1]).write(Uint8Array.of(8), "browser", false);
    let conflict = false;
    try { await make(primary, aliases).write(Uint8Array.of(9), "browser", false); } catch (error) { conflict = /conflicting quick saves/.test(error.message); }
    await make(primary).write(Uint8Array.of(5), "browser", false);
    const winner = await make(primary, aliases).read("browser", false);
    return { count: aliases.length, scoped: scoped.aliases.length === 2 && scoped.primary === scopedPrimary && scoped.primary !== primary, recovered: [...recovered], identical: [...identical], conflict, winner: [...winner], preserved: [...await make(aliases[1]).read("browser", false)] };
  });
  assert.deepEqual(aliases, { count: 2, scoped: true, recovered: [7], identical: [7], conflict: true, winner: [5], preserved: [8] });

  const localOutage = await page.evaluate(async () => {
    const { createProjectQuickStorage, LocalFileProvider } = BreraQuickStoreTest;
    const root = await navigator.storage.getDirectory();
    const first = await root.getDirectoryHandle("outage-first", { create: true });
    const second = await root.getDirectoryHandle("outage-second", { create: true });
    const create = async (parent, scope = "") => {
      const provider = new LocalFileProvider(await parent.getDirectoryHandle("game", { create: true }));
      return createProjectQuickStorage(provider, provider.identity, scope, { aliases: [], ambiguous: [] });
    };
    const open = indexedDB.open;
    const descriptor = Object.getOwnPropertyDescriptor(indexedDB, "open");
    let attempts = 0;
    Object.defineProperty(indexedDB, "open", {
      configurable: true,
      value(name, ...args) {
        if (name === "brera-local-identities") {
          attempts++;
          throw new DOMException("identity unavailable", "UnknownError");
        }
        return open.call(this, name, ...args);
      },
    });
    const values = [];
    let store;
    try {
      store = await create(first);
      values.push(await store.write(Uint8Array.of(7), "session", false));
      const same = await create(first);
      values.push([...(await same.read("session", false) ?? [])]);
      values.push(await (await create(second)).read("session", false));
      values.push(await (await create(first, "a".repeat(64))).read("session", false));
      values.push(await same.read("project", false));
      values.push(attempts);
      try { await store.write(Uint8Array.of(9), "browser", false); }
      catch (error) { values.push(error.message); }
      values.push(attempts);
    } finally {
      if (descriptor) Object.defineProperty(indexedDB, "open", descriptor);
      else delete indexedDB.open;
    }
    values.push(await store.write(Uint8Array.of(8), "browser", false));
    values.push([...(await (await create(first)).read("session", false) ?? [])]);
    return values;
  });
  assert.deepEqual(localOutage, ["session", [7], null, null, null, 0, "durable local identity storage is unavailable", 1, "browser", [8]]);

} finally {
  await browser.close();
  await new Promise((resolve, reject) =>
    nativeServer.close((error) => (error ? reject(error) : resolve())),
  );
  await new Promise((resolve, reject) =>
    server.close((error) => (error ? reject(error) : resolve())),
  );
}

console.log("quick store browser ok");

async function checkEqualProjectRecovery(page, native) {
  const result = await page.evaluate(async (native) => {
    const cases = [];
    for (const [index, mode] of ["failed", "uncertain", "uncertainAfter", "success", "alias", "aliasPendingEqual", "aliasPendingDifferent"].entries()) {
      const key = (0xa100 + index * 2).toString(16).padStart(64, "0");
      const alias = (0xa101 + index * 2).toString(16).padStart(64, "0");
      let project = Uint8Array.of(2);
      let writeMode = "failed";
      const provider = {
        kind: "local", identity: `equal-project-${native}-${mode}`, writable: true,
        capabilities: { list: true, read: true, write: true, delete: true },
        async list() { return []; },
        async readFile() { return project.slice(); },
        async writeFile() {},
        async deleteFile() {},
        async writeFileIfUnchanged(_path, data, expected) {
          if (project.length !== expected.length || project.some((value, i) => value !== expected[i])) return false;
          if (writeMode === "failed") throw new Error("write failed before commit");
          if (writeMode === "uncertain" || writeMode === "uncertainAfter") {
            if (writeMode === "uncertainAfter") project = data.slice();
            const error = new Error("write outcome unavailable");
            BreraQuickStoreTest.markWriteUncertain(error);
            throw error;
          }
          project = data.slice();
          return true;
        },
      };
      const isAlias = mode.startsWith("alias");
      const store = new BreraQuickStoreTest.QuickStore(provider, key, "", isAlias ? [alias] : []);
      const fallback = isAlias ? new BreraQuickStoreTest.QuickStore(provider, alias) : store;
      await fallback.write(Uint8Array.of(1), "auto", false);
      const before = [...await store.read("auto", false)];
      writeMode = mode === "success" || mode === "uncertain" || mode === "uncertainAfter" ? mode : "failed";
      let error = null;
      try { await (mode.startsWith("aliasPending") ? fallback : store).write(Uint8Array.of(mode === "aliasPendingDifferent" ? 3 : 2), "project", false); } catch (failure) { error = failure.name; }
      const after = [...await new BreraQuickStoreTest.QuickStore(provider, key, "", isAlias ? [alias] : []).read("auto", false)];
      const direct = [...await store.read("project", false)];
      const browser = [...await store.read("browser", false)];
      writeMode = "success";
      await store.write(Uint8Array.of(2), "project", false);
      const recovered = [...await store.read("auto", false)];
      cases.push({ mode, before, error, after, direct, browser, recovered });
    }
    return cases;
  }, native);
  assert.deepEqual(result, [
    { mode: "failed", before: [1], error: "Error", after: [1], direct: [2], browser: [1], recovered: [2] },
    { mode: "uncertain", before: [1], error: "QuickSaveUncertainError", after: [1], direct: [2], browser: [1], recovered: [2] },
    { mode: "uncertainAfter", before: [1], error: "QuickSaveUncertainError", after: [1], direct: [2], browser: [1], recovered: [2] },
    { mode: "success", before: [1], error: null, after: [2], direct: [2], browser: [1], recovered: [2] },
    { mode: "alias", before: [1], error: "Error", after: [1], direct: [2], browser: [1], recovered: [2] },
    { mode: "aliasPendingEqual", before: [1], error: "Error", after: [1], direct: [2], browser: [1], recovered: [2] },
    { mode: "aliasPendingDifferent", before: [1], error: "Error", after: [1], direct: [2], browser: [1], recovered: [2] },
  ]);
}

async function checkAutoAliases(page, native) {
  const result = await page.evaluate(async (native) => {
    let project = Uint8Array.of(9);
    let offline = true;
    const provider = {
      kind: "local", identity: "alias-auto-regression", writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list() { return []; },
      async readFile() { return project?.slice() ?? null; },
      async writeFileIfUnchanged(_path, data) {
        if (offline) throw new Error("offline");
        project = data.slice();
        return true;
      },
      async writeFileIfMissing(_path, data) {
        if (offline) throw new Error("offline");
        project = data.slice();
        return true;
      },
    };
    const key = (number) => number.toString(16).padStart(64, "0");
    const make = (number, aliases = []) => new BreraQuickStoreTest.QuickStore(provider, key(number), "", aliases.map(key));
    const bytes = async (store, mode = "auto", memoryOnly = false) => [...await store.read(mode, memoryOnly)];
    const error = async (operation) => {
      try { await operation(); return null; } catch (failure) { return failure.message; }
    };
    const journal = async (number, desired, previous) => {
      const digest = async (value) => new Uint8Array(await crypto.subtle.digest("SHA-256", Uint8Array.of(value)));
      const target = key(number);
      const desiredDigest = await digest(desired);
      const previousDigest = previous === null ? null : await digest(previous);
      if (native) {
        const encode = (value) => btoa(String.fromCharCode(...value));
        const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
        const pageId = globalThis.__BRERA_DESKTOP_PAGE_ID__;
        const token = await globalThis.breraDesktopTryLockQuickSave(target, pageId, nonce);
        if (!token) throw new Error("fixture quick-save lock is busy");
        try {
          await globalThis.breraDesktopWriteQuickSaveJournal(target, JSON.stringify({
            version: 1, desired: encode(desiredDigest), previous: previousDigest && encode(previousDigest), token: "test",
          }), token, pageId, nonce);
        } finally {
          await globalThis.breraDesktopUnlockQuickSave(token, pageId, nonce);
        }
      } else {
        const database = await new Promise((resolve, reject) => {
          const request = indexedDB.open("brera", 1);
          request.onsuccess = () => resolve(request.result);
          request.onerror = () => reject(request.error);
        });
        await new Promise((resolve, reject) => {
          const tx = database.transaction("quick-saves", "readwrite");
          tx.objectStore("quick-saves").put({ version: 1, desired: desiredDigest, previous: previousDigest }, `\0brera-pending-project\0${target}`);
          tx.oncomplete = resolve;
          tx.onerror = () => reject(tx.error);
        });
        database.close();
      }
    };

    await make(1).write(Uint8Array.of(8), "auto", false);
    const merged = make(2, [1]);
    const recovered = await bytes(merged);
    offline = false;
    const location = await merged.write(Uint8Array.of(7), "auto", false);
    const afterWrite = await bytes(merged);
    const oldAlias = await bytes(make(1));

    project = Uint8Array.of(9);
    offline = true;
    await make(3).write(Uint8Array.of(8), "auto", false);
    await make(4).write(Uint8Array.of(6), "auto", false);
    const conflicted = make(5, [3, 4]);
    const readConflict = await error(() => conflicted.read("auto", false));
    const writeConflict = await error(() => conflicted.write(Uint8Array.of(7), "auto", false));
    const projectAfterConflict = [...project];
    await make(5).write(Uint8Array.of(4), "auto", false);
    const primary = await bytes(conflicted);
    await make(6).write(Uint8Array.of(4), "browser", false);
    const browserPrimary = await bytes(make(6, [3, 4]), "browser");
    project = null;
    const autoBrowserPrimary = await bytes(make(6, [3, 4]));
    await make(6).write(Uint8Array.of(3), "session", false);
    const memory = await bytes(make(6, [3, 4]), "auto", true);

    project = Uint8Array.of(9);
    await make(7).write(Uint8Array.of(8), "auto", false);
    await make(8).write(Uint8Array.of(6), "auto", false);
    await journal(7, 7, 9);
    const pendingConflict = await error(() => make(9, [7, 8]).write(Uint8Array.of(5), "project", false));
    project = Uint8Array.of(7);
    await journal(7, 7, 9);
    const committed = await bytes(make(9, [7, 8]));
    offline = false;
    await make(9, [7, 8]).write(Uint8Array.of(5), "project", false);
    const afterPendingWrite = await bytes(make(9, [7, 8]));

    project = null;
    await make(10).write(Uint8Array.of(8), "browser", false);
    offline = true;
    await make(11).write(Uint8Array.of(6), "auto", false);
    const absentConflict = await error(() => make(12, [10, 11]).read("auto", false));

    project = Uint8Array.of(9);
    await make(13).write(Uint8Array.of(8), "auto", false);
    const savedClear = native ? globalThis.breraDesktopClearQuickSaveAuthority : IDBObjectStore.prototype.delete;
    const failClear = function (...args) {
      if (args[0] === (native ? key(13) : `\0brera-browser-authority\0${key(13)}`)) throw new Error("blocked authority clear");
      return savedClear.apply(this, args);
    };
    if (native) globalThis.breraDesktopClearQuickSaveAuthority = failClear;
    else IDBObjectStore.prototype.delete = failClear;
    offline = false;
    const migrationError = await error(() => make(14, [13]).write(Uint8Array.of(7), "project", false));
    if (native) globalThis.breraDesktopClearQuickSaveAuthority = savedClear;
    else IDBObjectStore.prototype.delete = savedClear;
    const afterMigrationError = await bytes(make(14, [13]));
    offline = false;
    await make(14, [13]).write(Uint8Array.of(7), "project", false);
    const afterMigrationRetry = await bytes(make(14, [13]));

    project = Uint8Array.of(9);
    offline = true;
    await make(15).write(Uint8Array.of(8), "auto", false);
    await make(16).write(Uint8Array.of(6), "auto", false);
    await journal(15, 3, 9);
    project = Uint8Array.of(3);
    offline = false;
    await make(17, [15, 16]).write(Uint8Array.of(5), "project", false);
    const committedBeforeWrite = await bytes(make(17, [15, 16]));

    project = Uint8Array.of(9);
    offline = true;
    await make(18).write(Uint8Array.of(8), "auto", false);
    await make(19).write(Uint8Array.of(6), "auto", false);
    await journal(18, 7, 9);
    project = Uint8Array.of(3);
    const conflictedJournal = await bytes(make(20, [18, 19]));

    const readFailureProvider = {
      ...provider,
      identity: "alias-preflight-read-failure",
      async readFile() { throw new Error("project read failed"); },
    };
    const readFailureStore = new BreraQuickStoreTest.QuickStore(readFailureProvider, key(21), "", [key(22)]);
    const readFailureLocation = await readFailureStore.write(Uint8Array.of(4), "auto", false);
    const readFailureValue = await bytes(readFailureStore, "browser");
    const projectReadFailure = await error(() => new BreraQuickStoreTest.QuickStore(readFailureProvider, key(23), "", [key(24)]).write(Uint8Array.of(5), "project", false));
    await journal(25, 7, 9);
    const pendingReadFailure = await error(() => new BreraQuickStoreTest.QuickStore(readFailureProvider, key(26), "", [key(25)]).write(Uint8Array.of(5), "auto", false));

    project = Uint8Array.of(9);
    offline = true;
    await make(27).write(Uint8Array.of(8), "auto", false);
    await journal(27, 7, 9);
    offline = false;
    const originalReadJournal = globalThis.breraDesktopReadQuickSaveJournal;
    const changedProvider = {
      ...provider,
      async writeFileIfUnchanged(_path, data) {
        project = data.slice();
        if (native) {
          globalThis.breraDesktopReadQuickSaveJournal = async (target, nonce) => {
            const value = await originalReadJournal(target, nonce);
            if (target !== key(27) || !value) return value;
            return JSON.stringify({ ...JSON.parse(value), token: "changed" });
          };
        } else await journal(27, 6, 9);
        return true;
      },
    };
    let changedJournal;
    try {
      changedJournal = await error(() => new BreraQuickStoreTest.QuickStore(changedProvider, key(28), "", [key(27)]).write(Uint8Array.of(5), "project", false));
    } finally {
      if (native) globalThis.breraDesktopReadQuickSaveJournal = originalReadJournal;
    }
    const preservedAlias = await bytes(make(27), "browser");
    return { recovered, location, afterWrite, oldAlias, readConflict, writeConflict, projectAfterConflict, primary, browserPrimary, autoBrowserPrimary, memory, pendingConflict, committed, afterPendingWrite, absentConflict, migrationError, afterMigrationError, afterMigrationRetry, committedBeforeWrite, conflictedJournal, readFailureLocation, readFailureValue, projectReadFailure, pendingReadFailure, changedJournal, preservedAlias };
  }, native);
  const conflict = "conflicting quick saves for the same project";
  assert.deepEqual(result, {
    recovered: [8], location: "project", afterWrite: [7], oldAlias: [7], readConflict: conflict, writeConflict: conflict,
    projectAfterConflict: [9], primary: [4], browserPrimary: [4], autoBrowserPrimary: [4], memory: [3], pendingConflict: conflict,
    committed: [6], afterPendingWrite: [5], absentConflict: conflict,
    migrationError: "project quick save completed, but browser fallback state could not be synchronized",
    afterMigrationError: [8], afterMigrationRetry: [7],
    committedBeforeWrite: [5], conflictedJournal: [6],
    readFailureLocation: "browser", readFailureValue: [4], projectReadFailure: "project folder is not writable", pendingReadFailure: "project read failed",
    changedJournal: conflict, preservedAlias: [8],
  });
}

async function install(page, bundle) {
  await page.addScriptTag({ content: bundle });
  await page.evaluate(() => {
    globalThis.fixtureProvider = (writes, data) => {
      let current = data.slice();
      return {
        kind: "local",
        identity: "fixture",
        writable: true,
        capabilities: { list: true, read: true, write: true, delete: true },
        async list() {
          return [];
        },
        async readFile() {
          return current.slice();
        },
        async writeFile(path, value) {
          writes.push({ path, data: value.slice() });
          current = value.slice();
        },
        async writeFileIfUnchanged(path, value, expected) {
          if (current.length !== expected.length || current.some((item, index) => item !== expected[index])) {
            return false;
          }
          await this.writeFile(path, value);
          return true;
        },
        async writeFileIfMissing(path, value) {
          if (current) return false;
          await this.writeFile(path, value);
          return true;
        },
        async deleteFile() {},
      };
    };
  });
}
