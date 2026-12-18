import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { build } from "esbuild";

import { launchChromium } from "./lib/browser.mjs";

const script = "build/runtime/compile-source-store-browser.js";
await build({
  stdin: {
    contents: 'export { createCompileSourceSession, createReferencedCompileSourceSession } from "./web/runtime/compile-source-store.ts";',
    resolveDir: process.cwd(),
    sourcefile: "compile-source-store-browser-entry.ts",
  },
  outfile: script,
  bundle: true,
  format: "iife",
  globalName: "BreraCompileSourceStoreTest",
  platform: "browser",
  target: "chrome120",
});
const bundle = await readFile(script, "utf8");
const server = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html" });
  response.end(`<script>${bundle}</script>`);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const address = server.address();
const url = `http://127.0.0.1:${address.port}/`;
const browser = await launchChromium();
const context = await browser.newContext();
const sessions = [];
try {
  const regressionPage = await context.newPage();
  await regressionPage.goto(url);
  const regression = await regressionPage.evaluate(async () => {
    const original = `${"A".repeat(2_100_000)}\uD800tail\uDC00`;
    const sources = [original];
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession(sources, {
      signal: new AbortController().signal,
    });
    sources[0] = "mutated";
    const first = await session.readChunk(0, 0);
    const second = await session.readChunk(0, 4 * 1024 * 1024);
    const ahead = await session.readAhead(0);
    const read = await session.read(0);
    const neighbor = await BreraCompileSourceStoreTest.createCompileSourceSession(["neighbor"]);
    globalThis.neighborSession = neighbor;
    const cancel = new AbortController();
    const get = IDBObjectStore.prototype.get;
    let chunkReads = 0;
    IDBObjectStore.prototype.get = function (...args) {
      if (this.name === "chunks" && ++chunkReads === 1) queueMicrotask(() => cancel.abort());
      return get.apply(this, args);
    };
    let readAbort = "";
    try {
      await session.read(0, cancel.signal);
    } catch (error) {
      readAbort = error?.name ?? "";
    } finally {
      await new Promise((resolve) => setTimeout(resolve, 50));
      IDBObjectStore.prototype.get = get;
    }
    const peerRead = await neighbor.read(0);
    const sameSessionRead = await session.read(0) === original;
    const checksumKey = [session.id, "chunk", "0", "0"].join("\0");
    await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-compile-sources");
      request.onerror = () => reject(request.error);
      request.onsuccess = () => {
        const database = request.result;
        const transaction = database.transaction("chunks", "readwrite");
        const get = transaction.objectStore("chunks").get(checksumKey);
        get.onsuccess = () => {
          get.result.checksum = "corrupt";
          transaction.objectStore("chunks").put(get.result);
        };
        transaction.oncomplete = () => { database.close(); resolve(); };
        transaction.onerror = () => reject(transaction.error);
      };
    });
    let corruption = "";
    try {
      await session.readChunk(0, 0);
    } catch (error) {
      corruption = error instanceof Error ? error.message : String(error);
    }
    await session.delete();
    const abort = new AbortController();
    abort.abort(new DOMException("cancelled", "AbortError"));
    let aborted = "";
    try {
      await BreraCompileSourceStoreTest.createCompileSourceSession(["abort"], { signal: abort.signal });
    } catch (error) {
      aborted = error?.name ?? "";
    }
    return {
      original,
      read,
      persistent: session.persistent,
      firstBytes: first.data.byteLength,
      secondBytes: second.data.byteLength,
      aheadCount: ahead.length,
      aheadBytes: ahead.reduce((total, chunk) => total + chunk.data.byteLength, 0),
      firstChecksum: first.checksum,
      corruption,
      readAbort,
      chunkReads,
      peerRead,
      sameSessionRead,
      aborted,
      neighborId: neighbor.id,
      sessionId: session.id,
    };
  });
  assert.equal(regression.read, regression.original);
  assert.equal(regression.readAbort, "AbortError");
  assert.equal(regression.chunkReads, 1);
  assert.equal(regression.peerRead, "neighbor");
  assert.equal(regression.sameSessionRead, true);
  assert.equal(regression.persistent, true);
  assert.equal(regression.firstBytes, 4 * 1024 * 1024);
  assert.ok(regression.secondBytes > 0);
  assert.equal(regression.aheadCount, 1);
  assert.equal(regression.aheadBytes, 4 * 1024 * 1024);
  assert.match(regression.firstChecksum, /^[0-9a-f]{64}$/);
  assert.match(regression.corruption, /checksum/);
  assert.equal(regression.aborted, "AbortError");
  const neighborIds = await regressionPage.evaluate(() => new Promise((resolve, reject) => {
    const request = indexedDB.open("brera-compile-sources");
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const database = request.result;
      const get = database.transaction("sessions", "readonly").objectStore("sessions").getAll();
      get.onsuccess = () => { database.close(); resolve(get.result.map(({ id }) => id)); };
      get.onerror = () => reject(get.error);
    };
  }));
  assert.ok(neighborIds.includes(regression.neighborId));
  await regressionPage.evaluate(() => globalThis.neighborSession.delete());
  const batches = await regressionPage.evaluate(async () => {
    const transactions = new Map();
    const put = IDBObjectStore.prototype.put;
    let session;
    try {
      IDBObjectStore.prototype.put = function (value, ...args) {
        if (this.transaction.db.name === "brera-compile-sources" && this.name !== "sessions") {
          const batch = transactions.get(this.transaction) ?? { bytes: 0, records: 0 };
          batch.bytes += value.data?.byteLength ?? 0;
          batch.records += 1;
          transactions.set(this.transaction, batch);
        }
        return put.call(this, value, ...args);
      };
      session = await BreraCompileSourceStoreTest.createCompileSourceSession(
        Array.from({ length: 130 }, (_, index) => `${index}:${"x".repeat(1024)}`),
      );
    } finally {
      IDBObjectStore.prototype.put = put;
    }
    try {
      const chunks = await session.readAhead(1);
      return {
        transactions: [...transactions.values()],
        indexes: chunks.map(({ index }) => index),
        bytes: chunks.reduce((total, chunk) => total + chunk.data.byteLength, 0),
      };
    } finally {
      await session.delete();
    }
  });
  assert.equal(batches.transactions.length, 3, "small sources must share bounded write transactions");
  assert.ok(batches.transactions.every(({ records, bytes }) => records <= 128 && bytes <= 4 * 1024 * 1024));
  assert.deepEqual(batches.indexes, Array.from({ length: 32 }, (_, index) => index + 1));
  assert.ok(batches.bytes <= 4 * 1024 * 1024);
  await regressionPage.close();

  const referenced = await context.newPage();
  await referenced.goto(url);
  const referencedResult = await referenced.evaluate(async () => {
    const megabyte = "r".repeat(1024 * 1024);
    const sources = Array.from({ length: 65 }, () => megabyte);
    const session = BreraCompileSourceStoreTest.createReferencedCompileSourceSession(sources);
    sources[0] = "mutated";
    const value = await session.read(1);
    const first = await session.readChunk(0, 0);
    await session.close();
    let closed = "";
    try {
      await session.read(0);
    } catch (error) {
      closed = error instanceof Error ? error.message : String(error);
    }
    const overLimit = Array.from({ length: 257 }, () => megabyte);
    let limit = "";
    try {
      BreraCompileSourceStoreTest.createReferencedCompileSourceSession(overLimit);
    } catch (error) {
      limit = error instanceof Error ? error.message : String(error);
    }
    return { persistent: session.persistent, valueLength: value.length, firstBytes: first.data.byteLength, closed, limit };
  });
  assert.equal(referencedResult.persistent, false);
  assert.equal(referencedResult.valueLength, 1024 * 1024);
  assert.equal(referencedResult.firstBytes, 2 * 1024 * 1024);
  assert.match(referencedResult.closed, /closed/);
  assert.match(referencedResult.limit, /byte limit/);
  await referenced.close();

  const deniedLockPage = await context.newPage();
  await deniedLockPage.addInitScript(() => {
    Object.defineProperty(navigator, "locks", { configurable: true, value: {
      request: () => Promise.reject(new DOMException("lock denied", "SecurityError")),
    } });
  });
  await deniedLockPage.goto(url);
  const deniedLock = await deniedLockPage.evaluate(async () => {
    let smallError = "";
    try {
      await BreraCompileSourceStoreTest.createCompileSourceSession(["small"]);
    } catch (error) {
      smallError = error.message;
    }
    const source = "x".repeat(32 * 1024 * 1024 + 1);
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession([source]);
    const last = await session.readChunk(0, 64 * 1024 * 1024);
    const result = { smallError, persistent: session.persistent, lastBytes: last.data.byteLength };
    await session.close();
    return result;
  });
  assert.match(deniedLock.smallError, /lock is unavailable/);
  assert.equal(deniedLock.persistent, false);
  assert.equal(deniedLock.lastBytes, 2);
  await deniedLockPage.close();

  const deniedOpenPage = await context.newPage();
  await deniedOpenPage.addInitScript(() => {
    indexedDB.open = () => { throw new DOMException("storage denied", "SecurityError"); };
  });
  await deniedOpenPage.goto(url);
  const deniedOpen = await deniedOpenPage.evaluate(async () => {
    const source = "x".repeat(32 * 1024 * 1024 + 1);
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession([source]);
    const last = await session.readChunk(0, 64 * 1024 * 1024);
    const result = { persistent: session.persistent, lastBytes: last.data.byteLength };
    await session.close();
    return result;
  });
  assert.equal(deniedOpen.persistent, false);
  assert.equal(deniedOpen.lastBytes, 2);
  await deniedOpenPage.close();

  const deniedWritePage = await context.newPage();
  await deniedWritePage.addInitScript(() => {
    const transaction = IDBDatabase.prototype.transaction;
    IDBDatabase.prototype.transaction = function (stores, mode, ...rest) {
      if (this.name === "brera-compile-sources" && mode === "readwrite") {
        throw new DOMException("access denied", "SecurityError");
      }
      return transaction.call(this, stores, mode, ...rest);
    };
  });
  await deniedWritePage.goto(url);
  const deniedWrite = await deniedWritePage.evaluate(async () => {
    let smallError = "";
    try {
      await BreraCompileSourceStoreTest.createCompileSourceSession(["small"]);
    } catch (error) {
      smallError = error.name;
    }
    const source = "x".repeat(32 * 1024 * 1024 + 1);
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession([source]);
    const last = await session.readChunk(0, 64 * 1024 * 1024);
    const result = { smallError, persistent: session.persistent, lastBytes: last.data.byteLength };
    await session.close();
    return result;
  });
  assert.equal(deniedWrite.smallError, "SecurityError");
  assert.equal(deniedWrite.persistent, false);
  assert.equal(deniedWrite.lastBytes, 2);
  await deniedWritePage.close();

  const noLockPage = await context.newPage();
  await noLockPage.addInitScript(() => {
    Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
  });
  await noLockPage.goto(url);
  const noLock = await noLockPage.evaluate(async () => {
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession(["unmanaged"]);
    const id = session.id;
    const persistent = session.persistent;
    await session.read(0);
    await session.close();
    const records = await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-compile-sources");
      request.onerror = () => reject(request.error);
      request.onsuccess = () => {
        const database = request.result;
        const transaction = database.transaction(["sessions", "sources", "chunks"], "readonly");
        const result = {};
        for (const name of ["sessions", "sources", "chunks"]) {
          const get = transaction.objectStore(name).getAll();
          get.onsuccess = () => { result[name] = get.result; };
        }
        transaction.oncomplete = () => { database.close(); resolve(result); };
        transaction.onerror = () => reject(transaction.error);
      };
    });
    return { id, persistent, records };
  });
  assert.equal(noLock.persistent, false);
  assert.ok(Object.values(noLock.records).every((values) => values.every(({ id: recordId, session }) => recordId !== noLock.id && session !== noLock.id)));
  await noLockPage.close();

  const orphanPage = await context.newPage();
  await orphanPage.goto(url);
  const orphan = await orphanPage.evaluate(async () => {
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession(["orphan"]);
    globalThis.orphanSession = session;
    return { id: session.id, persistent: session.persistent };
  });
  assert.equal(orphan.persistent, true);

  const livePage = await context.newPage();
  await livePage.goto(url);
  const live = await livePage.evaluate(async () => {
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession(["live"]);
    globalThis.liveSession = session;
    return { id: session.id, persistent: session.persistent };
  });
  assert.equal(live.persistent, true);
  const sessionIdsWhileLive = await livePage.evaluate(() => new Promise((resolve, reject) => {
    const request = indexedDB.open("brera-compile-sources");
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const database = request.result;
      const transaction = database.transaction("sessions", "readonly");
      const get = transaction.objectStore("sessions").getAll();
      get.onsuccess = () => { database.close(); resolve(get.result.map(({ id }) => id)); };
      get.onerror = () => reject(get.error);
    };
  }));
  assert.ok(sessionIdsWhileLive.includes(orphan.id));
  assert.ok(sessionIdsWhileLive.includes(live.id));

  await orphanPage.close();
  const abortGcPage = await context.newPage();
  await abortGcPage.goto(url);
  const abortGc = await abortGcPage.evaluate(async () => {
    const originalRequest = navigator.locks.request.bind(navigator.locks);
    let releaseGc;
    navigator.locks.request = (name, options, callback) => {
      if (options.ifAvailable && !releaseGc) {
        return new Promise((_resolve, reject) => {
          releaseGc = () => reject(new Error("release orphan GC"));
        });
      }
      return originalRequest(name, options, callback);
    };
    const abort = new AbortController();
    const pending = BreraCompileSourceStoreTest.createCompileSourceSession(["aborted"], { signal: abort.signal });
    while (!releaseGc) await new Promise((resolve) => setTimeout(resolve, 0));
    abort.abort();
    const result = await Promise.race([
      pending.then(() => ({ errorName: "" }), (error) => ({ errorName: error?.name ?? "" })),
      new Promise((resolve) => setTimeout(() => resolve({ errorName: "timeout" }), 1000)),
    ]);
    releaseGc();
    navigator.locks.request = originalRequest;
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession(["after abort"]);
    const persistent = session.persistent;
    await session.delete();
    return { ...result, persistent };
  });
  assert.equal(abortGc.errorName, "AbortError");
  assert.equal(abortGc.persistent, true);
  await abortGcPage.close();

  const cleanupPage = await context.newPage();
  await cleanupPage.goto(url);
  const cleanup = await cleanupPage.evaluate(async () => {
    const session = await BreraCompileSourceStoreTest.createCompileSourceSession(["cleanup"]);
    globalThis.cleanupSession = session;
    return { id: session.id, persistent: session.persistent };
  });
  assert.equal(cleanup.persistent, true);
  const sessionIdsAfterCrash = await cleanupPage.evaluate(() => new Promise((resolve, reject) => {
    const request = indexedDB.open("brera-compile-sources");
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const database = request.result;
      const get = database.transaction("sessions", "readonly").objectStore("sessions").getAll();
      get.onsuccess = () => { database.close(); resolve(get.result.map(({ id }) => id)); };
      get.onerror = () => reject(get.error);
    };
  }));
  assert.ok(!sessionIdsAfterCrash.includes(orphan.id));
  assert.ok(sessionIdsAfterCrash.includes(live.id));
  sessions.push(livePage, cleanupPage);
  await livePage.evaluate(() => globalThis.liveSession.delete());
  await cleanupPage.evaluate(() => globalThis.cleanupSession.delete());

  const failedSetupPage = await context.newPage();
  await failedSetupPage.goto(url);
  const failedSetup = await failedSetupPage.evaluate(async () => {
    const existingLocks = new Set((await navigator.locks.query()).held.map(({ name }) => name));
    const originalPut = IDBObjectStore.prototype.put;
    const originalTransaction = IDBDatabase.prototype.transaction;
    const releases = [];
    IDBObjectStore.prototype.put = function (...args) {
      if (this.transaction.db.name === "brera-compile-sources" && this.name === "chunks") {
        throw new DOMException("controlled quota failure", "QuotaExceededError");
      }
      return originalPut.apply(this, args);
    };
    IDBDatabase.prototype.transaction = function (stores, mode, ...args) {
      if (this.name === "brera-compile-sources" && mode === "readwrite" && (stores === "chunks" || stores === "sources")) {
        const transaction = {
          abort() { this.onabort?.(); },
          objectStore() {
            return {
              getAllKeys() {
                const request = { result: [] };
                releases.push(() => { request.onsuccess?.(); transaction.oncomplete?.(); });
                return request;
              },
            };
          },
        };
        return transaction;
      }
      return originalTransaction.call(this, stores, mode, ...args);
    };
    try {
      const controller = new AbortController();
      const pending = BreraCompileSourceStoreTest.createCompileSourceSession(["partial"], { signal: controller.signal })
        .then(() => "success", (error) => error.name);
      for (let attempt = 0; !releases.length && attempt < 300; attempt += 1) {
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
      if (!releases.length) throw new Error("source cleanup did not start");
      const held = (await navigator.locks.query()).held.find(({ name }) =>
        name.startsWith("brera-compile-source/") && !existingLocks.has(name));
      if (!held) throw new Error("source cleanup lock is missing");
      controller.abort();
      const outcome = await Promise.race([
        pending,
        new Promise((resolve) => setTimeout(() => resolve("pending"), 250)),
      ]);
      const heldAfterAbort = (await navigator.locks.query()).held.some(({ name }) => name === held.name);
      for (let index = 0; index < 2; index += 1) {
        for (let attempt = 0; !releases[index] && attempt < 300; attempt += 1) {
          await new Promise((resolve) => setTimeout(resolve, 5));
        }
        if (!releases[index]) throw new Error("source cleanup did not continue");
        releases[index]();
      }
      let stillHeld = true;
      for (let attempt = 0; stillHeld && attempt < 300; attempt += 1) {
        await new Promise((resolve) => setTimeout(resolve, 5));
        stillHeld = (await navigator.locks.query()).held.some(({ name }) => name === held.name);
      }
      return { outcome, heldAfterAbort, heldAfterCleanup: stillHeld };
    } finally {
      IDBObjectStore.prototype.put = originalPut;
      IDBDatabase.prototype.transaction = originalTransaction;
      for (const release of releases) release();
    }
  });
  assert.deepEqual(failedSetup, { outcome: "AbortError", heldAfterAbort: true, heldAfterCleanup: false });
  await failedSetupPage.close();
  console.log("compile source store browser ok");
} finally {
  for (const page of sessions) await page.close().catch(() => undefined);
  await context.close();
  await browser.close();
  await new Promise((resolve) => server.close(resolve));
}
