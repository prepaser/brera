import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents: 'export { HttpFileProvider, OverlayFileProvider, providerResourceRevision } from "./web/runtime/provider.ts"; export { overlayStateScope, overlayStateKey, openOverlayStateDatabase, MAX_RESOURCE_BYTES } from "./web/runtime/provider-internals.ts"; export { volatileOverlayStates } from "./web/runtime/provider-overlay-state.ts"; export { ProjectFileStore, createMemoryWriteOverlay } from "./web/runtime/project-file.ts"; export { digestBytes } from "./web/runtime/provider-digest.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "iife",
  globalName: "BreraOverlayResourceTest",
  platform: "browser",
  write: false,
});

async function evaluate(page, operation) {
  let timer;
  try {
    return await Promise.race([
      page.evaluate(operation),
      new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("overlay resource test timed out")), 10_000); }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

const browser = await launchChromium();
try {
  const values = [];
  for (const locale of ["en-US", "ko-KR"]) {
    const context = await browser.newContext({ locale });
    const page = await context.newPage();
    await page.route("https://overlay.test/**", (route) => route.fulfill({ contentType: "text/html", body: "<!doctype html>" }));
    await page.goto("https://overlay.test/");
    await page.addScriptTag({ content: bundle });
    values.push(await evaluate(page, async () => {
      const api = BreraOverlayResourceTest;
      const files = new Map([
        ["resources/z.png", Uint8Array.of(1)],
        ["resources/\uac00.png", Uint8Array.of(2)],
        ["resources/new.avif", Uint8Array.of(3)],
        ["resources/opaque", Uint8Array.of(4)],
        ["resources/cache", Uint8Array.of(11)],
        ["resources/private/ignored.png", Uint8Array.of(5)],
        ["sav/ignored.png", Uint8Array.of(6)],
      ]);
      let reverse = false;
      const provider = {
        identity: "resource-fixture",
        writable: false,
        capabilities: { list: true, read: true, write: false, delete: false },
        async list(path) {
          if (!path) return [{ path: "resources", directory: true }, { path: "sav", directory: true }];
          if (path === "resources") {
            const entries = [...files.keys()].filter((name) => name.startsWith("resources/") && !name.slice(10).includes("/"))
              .map((name) => ({ path: name, directory: false }));
            entries.push({ path: "resources/private", directory: true });
            return reverse ? entries.reverse() : entries;
          }
          if (path === "resources/private") return [{ path: "resources/private/ignored.png", directory: false }];
          return [];
        },
        async readFile(path) { return files.get(path) ?? null; },
        async writeFile() {},
        async deleteFile() {},
      };
      const first = await api.providerResourceRevision(provider);
      reverse = true;
      const reversed = await api.providerResourceRevision(provider);
      files.set("resources/new.avif", Uint8Array.of(7));
      const changedAvif = await api.providerResourceRevision(provider);
      files.set("resources/opaque", Uint8Array.of(8));
      const changedOpaque = await api.providerResourceRevision(provider);
      files.set("resources/private/ignored.png", Uint8Array.of(9));
      files.set("sav/ignored.png", Uint8Array.of(10));
      const changedExcluded = await api.providerResourceRevision(provider);
      files.set("resources/cache", Uint8Array.of(12));
      const changedReservedName = await api.providerResourceRevision(provider);
      const noFiles = { ...provider, async list() { return []; } };
      const empty = await api.providerResourceRevision(noFiles);
      const pathRevision = async (path) => api.providerResourceRevision({
        ...provider,
        async list(directory) { return directory ? [{ path, directory: false }] : [{ path: "resources", directory: true }]; },
        async readFile() { return Uint8Array.of(1); },
      });
      const rawUnit = await pathRevision("resources/\ud800.png");
      const replacement = await pathRevision("resources/\ufffd.png");
      const errorMessage = (value) => api.providerResourceRevision(value).then(() => "", (error) => error.message);
      const byteError = await errorMessage({
        ...provider,
        async list(directory) { return directory ? [{ path: "resources/huge.asset", directory: false }] : [{ path: "resources", directory: true }]; },
        async readFile() { return { byteLength: api.MAX_RESOURCE_BYTES + 1 }; },
      });
      const fileError = await errorMessage({
        ...provider,
        async list(directory) {
          return directory ? Array.from({ length: 4097 }, (_, index) => ({ path: "resources/file-" + index, directory: false })) : [{ path: "resources", directory: true }];
        },
      });
      const directoryError = await errorMessage({
        ...provider,
        async list(directory) {
          return directory ? Array.from({ length: 256 }, (_, index) => ({ path: "resources/dir-" + index, directory: true })) : [{ path: "resources", directory: true }];
        },
      });
      let outsideVisits = 0;
      await api.providerResourceRevision({
        ...provider,
        async list(directory) {
          if (!directory) return [{ path: "resources", directory: true }];
          if (directory === "resources") return [{ path: "outside", directory: true }];
          outsideVisits += 1;
          return [];
        },
      });
      let quotaPaths = ["resources/q00.bin"];
      let freshReads = 0;
      const cachedProvider = {
        ...provider,
        async list(directory) { return directory ? quotaPaths.map((path) => ({ path, directory: false })) : [{ path: "resources", directory: true }]; },
        async captureFileRevision(paths, options) {
          options.onProgress?.(0);
          return paths.map((path) => ({ path, digest: "cached-digest" }));
        },
        async readFileWithReceipt() {
          freshReads += 1;
          return { data: { byteLength: 16 * 1024 * 1024 }, digest: "cached-digest" };
        },
      };
      const cold = await api.providerResourceRevision(cachedProvider);
      const warm = await api.providerResourceRevision(cachedProvider);
      const readsAfterWarm = freshReads;
      quotaPaths = Array.from({ length: 65 }, (_, index) => "resources/q" + String(index).padStart(2, "0") + ".bin");
      const cachedQuotaError = await errorMessage(cachedProvider);
      let lateProgress;
      let notifyStarted;
      let updates = 0;
      const startedRead = new Promise((resolve) => { notifyStarted = resolve; });
      const cancellation = new AbortController();
      const cancelledRevision = api.providerResourceRevision({
        ...provider,
        async list(directory) { return directory ? [{ path: "resources/wait.bin", directory: false }] : [{ path: "resources", directory: true }]; },
        readFile(_path, _signal, progress) { lateProgress = progress; notifyStarted(); return new Promise(() => {}); },
      }, { signal: cancellation.signal, onProgress: () => { updates += 1; } }).then(() => "success", (error) => error.name);
      await startedRead;
      cancellation.abort();
      const cancelledName = await cancelledRevision;
      const beforeLateProgress = updates;
      lateProgress(1);
      const afterLateProgress = updates;
      const tree = (assets) => ({
        ...provider,
        async list(directory) {
          const prefix = directory ? directory + "/" : "";
          const found = new Map();
          for (const path of assets.keys()) {
            if (!path.startsWith(prefix)) continue;
            const suffix = path.slice(prefix.length);
            const slash = suffix.indexOf("/");
            const child = prefix + (slash < 0 ? suffix : suffix.slice(0, slash));
            found.set(child, { path: child, directory: slash >= 0 });
          }
          return [...found.values()];
        },
        async readFile(path) { return assets.get(path) ?? null; },
      });
      const assets = new Map([["resources/a.png", Uint8Array.of(1)], ["resources/nested/b.png", Uint8Array.of(2)]]);
      const base = tree(assets);
      const memory = { files: new Map([["resources/a.png", { path: "resources/a.png", data: Uint8Array.of(1) }]]), deleted: new Set() };
      const physical = await api.providerResourceRevision(base);
      const sameOverride = await api.providerResourceRevision(base, {}, memory);
      memory.files.set("sav/private.sav", { path: "sav/private.sav", data: Uint8Array.of(42) });
      const outsideRoot = await api.providerResourceRevision(base, {}, memory);
      memory.files.get("resources/a.png").data[0] = 9;
      const changedOverride = await api.providerResourceRevision(base, {}, memory);
      const expectedAssets = new Map([["resources/a.png", Uint8Array.of(9)], ["resources/nested/b.png", Uint8Array.of(2)]]);
      const movedIntoBase = await api.providerResourceRevision(tree(expectedAssets));
      memory.deleted.add("resources/nested");
      const deletedDirectory = await api.providerResourceRevision(base, {}, memory);
      const withoutDirectory = await api.providerResourceRevision(tree(new Map([["resources/a.png", Uint8Array.of(9)]])));
      const overlayOnly = { files: new Map([["font/new.woff2", { path: "font/new.woff2", data: Uint8Array.of(3) }]]), deleted: new Set() };
      const newRoot = await api.providerResourceRevision(tree(new Map()), {}, overlayOnly);
      const physicalRoot = await api.providerResourceRevision(tree(new Map([["font/new.woff2", Uint8Array.of(3)]])));
      const hiddenRoot = await api.providerResourceRevision(base, {}, { files: memory.files, deleted: new Set(["resources"]) });
      let release;
      let started;
      const entered = new Promise((resolve) => { started = resolve; });
      const gate = new Promise((resolve) => { release = resolve; });
      const delayed = { ...base, async list(path) { if (!path) { started(); await gate; } return base.list(path); } };
      const pending = api.providerResourceRevision(delayed, {}, memory);
      await entered;
      memory.files.get("resources/a.png").data[0] = 8;
      release();
      const captured = await pending;
      const afterMutation = await api.providerResourceRevision(base, {}, memory);
      return { first, reversed, changedAvif, changedOpaque, changedExcluded, changedReservedName, empty, rawUnit, replacement, byteError, fileError, directoryError, outsideVisits, cold, warm, readsAfterWarm, cachedQuotaError, cancelledName, beforeLateProgress, afterLateProgress, physical, sameOverride, outsideRoot, changedOverride, movedIntoBase, deletedDirectory, withoutDirectory, newRoot, physicalRoot, hiddenRoot, captured, afterMutation };
    }));
    await context.close();
  }
  for (const value of values) {
    assert.equal(value.first, value.reversed);
    assert.notEqual(value.first, value.changedAvif);
    assert.notEqual(value.changedAvif, value.changedOpaque);
    assert.equal(value.changedOpaque, value.changedExcluded);
    assert.notEqual(value.changedExcluded, value.changedReservedName);
    assert.notEqual(value.rawUnit, value.replacement);
    assert.match(value.byteError, /resource revision exceeds byte limit at resources\/huge\.asset/);
    assert.match(value.fileError, /resource inventory exceeds file limit at resources\/file-4096/);
    assert.match(value.directoryError, /resource inventory exceeds directory limit at resources\/dir-255/);
    assert.equal(value.outsideVisits, 0);
    assert.equal(value.cold, value.warm);
    assert.equal(value.readsAfterWarm, 1);
    assert.match(value.cachedQuotaError, /resource revision exceeds byte limit at resources\/q\d+\.bin/);
    assert.equal(value.cancelledName, "AbortError");
    assert.equal(value.afterLateProgress, value.beforeLateProgress);
    assert.equal(value.physical, value.sameOverride);
    assert.equal(value.physical, value.outsideRoot);
    assert.notEqual(value.physical, value.changedOverride);
    assert.equal(value.changedOverride, value.movedIntoBase);
    assert.equal(value.deletedDirectory, value.withoutDirectory);
    assert.equal(value.newRoot, value.physicalRoot);
    assert.equal(value.hiddenRoot, value.empty);
    assert.equal(value.captured, value.deletedDirectory);
    assert.notEqual(value.captured, value.afterMutation);
  }
  assert.equal(values[0].first, values[1].first);

  const page = await browser.newPage();
  await page.route("https://overlay.test/**", (route) => route.fulfill({ contentType: "text/html", body: "<!doctype html>" }));
  await page.goto("https://overlay.test/");
  await page.addScriptTag({ content: bundle });
  const http = await evaluate(page, async () => {
    const original = globalThis.fetch;
    let reads = 0;
    let notModified = 0;
    globalThis.fetch = async (input, init = {}) => {
      const path = new URL(String(input)).pathname;
      if (path === "/" || path === "/second/") return new Response('<a href="resources/">resources</a>');
      if (path === "/resources/") return new Response('<a href="sample.bin">sample</a>');
      if (path === "/second/resources/") return new Response('<a href="sample.png">sample</a>');
      if (path === "/resources/sample.bin" || path === "/second/resources/sample.png") {
        if (init.headers?.["If-None-Match"] === '"v1"') {
          notModified += 1;
          return new Response(null, { status: 304, headers: { etag: '"v1"' } });
        }
        reads += 1;
        return new Response(Uint8Array.of(1, 2), { headers: { etag: '"v1"' } });
      }
      throw new Error("unexpected URL: " + path);
    };
    try {
      const provider = new BreraOverlayResourceTest.HttpFileProvider("https://review.invalid/");
      const first = await BreraOverlayResourceTest.providerResourceRevision(provider);
      const second = await BreraOverlayResourceTest.providerResourceRevision(provider);
      const warmReads = reads;
      const warmNotModified = notModified;
      const secondProvider = new BreraOverlayResourceTest.HttpFileProvider("https://review.invalid/second/");
      const coldStrict = await BreraOverlayResourceTest.providerResourceRevision(secondProvider);
      const warmStrict = await BreraOverlayResourceTest.providerResourceRevision(secondProvider);
      return { first, second, warmReads, warmNotModified, coldStrict, warmStrict, coldReads: reads - warmReads, coldNotModified: notModified - warmNotModified };
    } finally {
      globalThis.fetch = original;
    }
  });
  assert.equal(http.first, http.second);
  assert.equal(http.warmReads, 1);
  assert.equal(http.warmNotModified, 1);
  assert.equal(http.coldStrict, http.warmStrict);
  assert.equal(http.coldReads, 1);
  assert.equal(http.coldNotModified, 1);
  const result = await evaluate(page, async () => {
    const api = BreraOverlayResourceTest;
    const encode = (text) => new TextEncoder().encode(text);
    const before = encode("before");
    const after = encode("after");
    const path = "sav/slot.sav";
    const entries = Array.from({ length: 1200 }, (_, index) => ({ path: "f" + String(index).padStart(4, "0") + ".sav", directory: false }));
    const make = (identity, list) => ({
      identity,
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list(directory) { return directory ? [] : list; },
      async readFile() { return null; },
      async writeFile() {},
      async deleteFile() {},
    });
    const nativeTransaction = IDBDatabase.prototype.transaction;
    let transactions = 0;
    IDBDatabase.prototype.transaction = function (...args) {
      if (this.name === "brera-overlay-states") transactions += 1;
      return nativeTransaction.apply(this, args);
    };
    try {
      const batch = new api.OverlayFileProvider(make("batch-base", entries), make("batch-overlay", []), "ext");
      const list = await batch.list("");
      const batchTransactions = transactions;
      const seed = async (id) => {
        const baseId = id + "-base";
        const overlayId = id + "-overlay";
        const scope = await api.overlayStateScope(baseId, "ext", overlayId);
        const db = await api.openOverlayStateDatabase();
        const key = api.overlayStateKey(scope, path);
        const beforeDigest = await api.digestBytes(before);
        const afterDigest = await api.digestBytes(after);
        const tx = db.transaction("entries", "readwrite");
        tx.objectStore("entries").put({
          key, scope, pathKey: path, path, state: "reserved", reservation: id,
          updatedAt: 0, transitionState: "written",
          beforeDigest, afterDigest,
        });
        await new Promise((resolve, reject) => { tx.oncomplete = resolve; tx.onerror = () => reject(tx.error); });
        db.close();
        return { baseId, overlayId, scope };
      };
      const retryIds = await seed("retry");
      let offline = true;
      const retryBase = { ...make(retryIds.baseId, []), async readFile() { if (offline) throw new Error("offline"); return after; } };
      const retryProvider = new api.OverlayFileProvider(retryBase, make(retryIds.overlayId, []), "ext");
      const first = await retryProvider.readFile(path).then(() => "success", (error) => error.message);
      offline = false;
      const recovered = new TextDecoder().decode(await retryProvider.readFile(path));

      const stallIds = await seed("stall");
      let stalled = true;
      let release;
      let started;
      const requestStarted = new Promise((resolve) => { started = resolve; });
      const gate = new Promise((resolve) => { release = resolve; });
      const stallBase = { ...make(stallIds.baseId, []), async readFile() { if (stalled) { started(); return gate; } return after; } };
      const stallProvider = new api.OverlayFileProvider(stallBase, make(stallIds.overlayId, []), "ext");
      const controller = new AbortController();
      const pending = stallProvider.readFile(path, controller.signal).then(() => "success", (error) => error.name);
      await requestStarted;
      controller.abort();
      const cancelled = await pending;
      stalled = false;
      await new Promise((resolve) => setTimeout(resolve, 700));
      const afterTimeout = new TextDecoder().decode(await stallProvider.readFile(path));
      release(before);
      await new Promise((resolve) => setTimeout(resolve, 20));
      const afterLate = new TextDecoder().decode(await stallProvider.readFile(path));
      return { listed: list.length, batchTransactions, first, recovered, cancelled, afterTimeout, afterLate };
    } finally {
      IDBDatabase.prototype.transaction = nativeTransaction;
    }
  });
  assert.equal(result.listed, 1200);
  assert.ok(result.batchTransactions <= 8, JSON.stringify(result));
  assert.equal(result.first, "offline");
  assert.equal(result.recovered, "after");
  assert.equal(result.cancelled, "AbortError");
  assert.equal(result.afterTimeout, "after");
  assert.equal(result.afterLate, "after");

  const volatile = await evaluate(page, async () => {
    const api = BreraOverlayResourceTest;
    const descriptor = Object.getOwnPropertyDescriptor(globalThis, "indexedDB");
    Object.defineProperty(globalThis, "indexedDB", { configurable: true, value: undefined });
    const digest = crypto.subtle.digest.bind(crypto.subtle);
    try {
      const before = new TextEncoder().encode("before");
      const after = new TextEncoder().encode("after");
      const beforeDigest = await api.digestBytes(before);
      const afterDigest = await api.digestBytes(after);
      const path = "sav/slot.sav";
      const scope = await api.overlayStateScope("volatile-base", "ext", "volatile-overlay");
      const key = api.overlayStateKey(scope, path);
      const record = { key, scope, pathKey: path, path, state: "reserved", reservation: "old", updatedAt: 0, transitionState: "written", beforeDigest, afterDigest };
      api.volatileOverlayStates.set(key, record);
      let release;
      let started;
      const entered = new Promise((resolve) => { started = resolve; });
      const gate = new Promise((resolve) => { release = resolve; });
      Object.defineProperty(crypto.subtle, "digest", { configurable: true, value: async (...args) => { started(); await gate; return digest(...args); } });
      const base = { identity: "volatile-base", writable: true, capabilities: { list: true, read: true, write: true, delete: true }, async list() { return []; }, async readFile() { return after; }, async writeFile() {}, async deleteFile() {} };
      const overlay = { ...base, identity: "volatile-overlay", async readFile() { return null; } };
      const provider = new api.OverlayFileProvider(base, overlay, "ext");
      const pending = provider.readFile(path).then(() => "success", (error) => error.name);
      await entered;
      api.volatileOverlayStates.set(key, { ...record, reservation: "new", updatedAt: Date.now() });
      release();
      const outcome = await pending;
      const owner = api.volatileOverlayStates.get(key)?.reservation;
      const memory = api.createMemoryWriteOverlay();
      memory.files.set("virtual/nested/file", { path: "Virtual/Nested/File", data: Uint8Array.of(1) });
      const store = new api.ProjectFileStore(base, () => true, memory);
      const found = await store.directoryExists("virtual/nested");
      memory.files.delete("virtual/nested/file");
      const removed = await store.directoryExists("virtual/nested");
      return { outcome, owner, found, removed };
    } finally {
      delete crypto.subtle.digest;
      if (descriptor) Object.defineProperty(globalThis, "indexedDB", descriptor);
      else delete globalThis.indexedDB;
    }
  });
  assert.equal(volatile.outcome, "OverlayStateBusyError");
  assert.equal(volatile.owner, "new");
  assert.equal(volatile.found, true);
  assert.equal(volatile.removed, false);

  const cachedPaths = await evaluate(page, async () => {
    const api = BreraOverlayResourceTest;
    let lists = 0;
    const provider = {
      kind: "http", identity: "cached-paths", writable: false,
      capabilities: { list: true, read: true, write: false, delete: false },
      async list(path) {
        lists += 1;
        return path ? ["Foo.png", "foo.png", "Only.png"].map((name) => ({ path: "resources/" + name, directory: false })) : [{ path: "resources", directory: true }];
      },
      async readFile() { return null; }, async writeFile() {}, async deleteFile() {},
    };
    const memory = api.createMemoryWriteOverlay();
    const store = new api.ProjectFileStore(provider, () => true, memory);
    await store.resolveReadPath("resources/Foo.png");
    await store.resolveReadPath("resources/Only.png");
    const before = lists;
    const exact = store.cachedReadPath("resources/Foo.png");
    const otherExact = store.cachedReadPath("resources/foo.png");
    const alias = store.cachedReadPath("resources/ONLY.PNG");
    const unknown = store.cachedReadPath("resources/missing.png") === undefined;
    const sigma = store.cachedReadPath("resources/\u03c2.png") === undefined;
    let ambiguous = false;
    try { store.cachedReadPath("resources/FOO.PNG"); } catch { ambiguous = true; }
    memory.files.set("resources/foo.png", { path: "resources/foo.png", data: Uint8Array.of(1) });
    const overridden = store.cachedReadPath("resources/Foo.png");
    memory.deleted.add("resources/foo.png");
    const deleted = store.cachedReadPath("resources/Foo.png");
    return { exact, otherExact, alias, unknown, sigma, ambiguous, overridden, deleted, listsBefore: before, listsAfter: lists };
  });
  assert.deepEqual(cachedPaths, {
    exact: "resources/Foo.png", otherExact: "resources/foo.png", alias: "resources/Only.png",
    unknown: true, sigma: true, ambiguous: true, overridden: "resources/foo.png", deleted: null,
    listsBefore: cachedPaths.listsBefore, listsAfter: cachedPaths.listsBefore,
  });

  const localPaths = await evaluate(page, async () => {
    const entries = ["Only.png"];
    const provider = {
      kind: "local", identity: "mutable-paths", writable: false,
      capabilities: { list: true, read: true, write: false, delete: false },
      async list(path) {
        return path ? entries.map((name) => ({ path: "resources/" + name, directory: false })) : [{ path: "resources", directory: true }];
      },
      async readFile() { return null; }, async writeFile() {}, async deleteFile() {},
    };
    const store = new BreraOverlayResourceTest.ProjectFileStore(provider, () => true, BreraOverlayResourceTest.createMemoryWriteOverlay());
    const fallback = await store.resolveReadPath("resources/ONLY.PNG");
    const cached = store.cachedReadPath("resources/ONLY.PNG");
    entries.push("ONLY.PNG");
    const exact = await store.resolveReadPath("resources/ONLY.PNG");
    return { fallback, cached, exact };
  });
  assert.deepEqual(localPaths, { fallback: "resources/Only.png", cached: undefined, exact: "resources/ONLY.PNG" });

  const databaseTimeout = await evaluate(page, async () => {
    const api = BreraOverlayResourceTest;
    const descriptor = Object.getOwnPropertyDescriptor(indexedDB, "open");
    const open = indexedDB.open.bind(indexedDB);
    const timeout = globalThis.setTimeout;
    let blocked = true;
    let release;
    let started;
    const entered = new Promise((resolve) => { started = resolve; });
    Object.defineProperty(indexedDB, "open", {
      configurable: true,
      value(name, ...args) {
        if (name !== "brera-overlay-states" || !blocked) return open(name, ...args);
        const delayed = {};
        release = () => {
          const request = open(name, ...args);
          request.onsuccess = () => { delayed.result = request.result; delayed.onsuccess?.(); };
          request.onerror = () => { delayed.error = request.error; delayed.onerror?.(); };
          request.onblocked = () => delayed.onblocked?.();
        };
        started();
        return delayed;
      },
    });
    globalThis.setTimeout = (callback, delay, ...args) => timeout(callback, delay === 30_000 ? 20 : delay, ...args);
    try {
      const make = (identity) => ({ identity, writable: true, capabilities: { list: true, read: true, write: true, delete: true }, async list() { return []; }, async readFile() { return null; }, async writeFile() {}, async deleteFile() {} });
      const provider = new api.OverlayFileProvider(make("db-stall-base"), make("db-stall-overlay"), "ext");
      const pending = provider.list("").then(() => "success", (error) => error.name);
      await entered;
      const first = await pending;
      blocked = false;
      const retry = await provider.list("").then(() => "success", (error) => error.name);
      release();
      await new Promise((resolve) => timeout(resolve, 50));
      const afterLate = await provider.list("").then(() => "success", (error) => error.name);
      return { first, retry, afterLate };
    } finally {
      globalThis.setTimeout = timeout;
      if (descriptor) Object.defineProperty(indexedDB, "open", descriptor);
      else delete indexedDB.open;
    }
  });
  assert.deepEqual(databaseTimeout, { first: "TimeoutError", retry: "success", afterLate: "success" });
  await page.close();
} finally {
  await browser.close();
}
console.log("overlay resource browser ok");
