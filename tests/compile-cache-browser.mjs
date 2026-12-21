import assert from "node:assert/strict";
import { createServer } from "node:http";
import { mkdir } from "node:fs/promises";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/compile-cache-browser.js";
await build({
  stdin: {
    contents: 'export { CompileArtifactCache, MAX_COMPILE_ARTIFACT_BYTES, compileArtifactBlob } from "./web/runtime/compile-cache.ts";',
    resolveDir: process.cwd(),
    sourcefile: "compile-cache-browser-entry.ts",
  },
  bundle: true,
  define: { __BRERA_CORE_HASH__: JSON.stringify("test-core") },
  format: "iife",
  globalName: "BreraCompileCacheTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
const server = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  response.end("<!doctype html><title>compile cache test</title>");
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
try {
  const page = await browser.newPage();
  const address = server.address();
  assert.ok(address && typeof address === "object");
  await page.goto(`http://127.0.0.1:${address.port}/`);
  await page.addScriptTag({ path: bundle });

  const result = await page.evaluate(async () => {
    await new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase("brera-compile-artifacts");
      request.onsuccess = () => resolve();
      request.onerror = () => reject(request.error);
    });
    const cache = new BreraCompileCacheTest.CompileArtifactCache();
    const clearStore = () => new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-compile-artifacts");
      request.onerror = () => reject(request.error);
      request.onsuccess = () => {
        const database = request.result;
        const transaction = database.transaction(["programs", "metadata"], "readwrite");
        transaction.oncomplete = () => {
          database.close();
          resolve();
        };
        transaction.onerror = () => {
          database.close();
          reject(transaction.error);
        };
        transaction.objectStore("programs").clear();
        transaction.objectStore("metadata").clear();
      };
    });
    const originalOpen = indexedDB.open;
    let opens = 0;
    Object.defineProperty(indexedDB, "open", {
      configurable: true,
      value(...args) {
        opens += 1;
        if (opens === 1) throw new Error("transient open failure");
        return originalOpen.call(indexedDB, ...args);
      },
    });
    await cache.put("open-retry", Uint8Array.of(1));
    Object.defineProperty(indexedDB, "open", { configurable: true, value: originalOpen });
    const reopened = [...(await cache.get("open-retry"))];

    await new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase("brera-compile-artifacts");
      request.onsuccess = () => resolve();
      request.onerror = () => reject(request.error);
    });
    await cache.put("version-retry", Uint8Array.of(2));
    const versioned = [...(await cache.get("version-retry"))];

    await new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase("brera-compile-artifacts");
      request.onsuccess = () => resolve();
      request.onerror = () => reject(request.error);
    });
    await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-compile-artifacts", 1);
      request.onsuccess = () => {
        request.result.close();
        resolve();
      };
      request.onerror = () => reject(request.error);
    });
    await cache.put("schema-recovery", Uint8Array.of(3));
    const recovered = [...(await cache.get("schema-recovery"))];

    await new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase("brera-compile-artifacts");
      request.onsuccess = () => resolve();
      request.onerror = () => reject(request.error);
    });
    await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-compile-artifacts", 1);
      request.onupgradeneeded = () => request.result.createObjectStore("programs", { keyPath: "id" });
      request.onsuccess = () => {
        request.result.close();
        resolve();
      };
      request.onerror = () => reject(request.error);
    });
    await cache.put("current-schema-recovery", Uint8Array.of(4));
    const currentRecovered = [...(await cache.get("current-schema-recovery"))];

    for (let index = 0; index < 8; index += 1) {
      await cache.put(`quota-old-${index}`, Uint8Array.of(index));
    }
    const originalPut = IDBObjectStore.prototype.put;
    const originalDelete = IDBObjectStore.prototype.delete;
    let quotaFailures = 0;
    let deletes = 0;
    Object.defineProperty(IDBObjectStore.prototype, "put", {
      configurable: true,
      value(value, key) {
        if (key === "quota-new" && deletes < 3) {
          quotaFailures += 1;
          throw new DOMException("quota", "QuotaExceededError");
        }
        return originalPut.call(this, value, key);
      },
    });
    Object.defineProperty(IDBObjectStore.prototype, "delete", {
      configurable: true,
      value(key) {
        if (this.name === "programs") deletes += 1;
        return originalDelete.call(this, key);
      },
    });
    await cache.put("quota-new", Uint8Array.of(8, 9, 10).subarray(1, 2));
    Object.defineProperty(IDBObjectStore.prototype, "put", { configurable: true, value: originalPut });
    Object.defineProperty(IDBObjectStore.prototype, "delete", { configurable: true, value: originalDelete });
    await cache.put("abort-survivor", Uint8Array.of(10));
    const abortController = new AbortController();
    let abortDeletes = 0;
    Object.defineProperty(IDBObjectStore.prototype, "put", {
      configurable: true,
      value(value, key) {
        if (key === "abort-quota") {
          abortController.abort();
          throw new DOMException("quota", "QuotaExceededError");
        }
        return originalPut.call(this, value, key);
      },
    });
    Object.defineProperty(IDBObjectStore.prototype, "delete", {
      configurable: true,
      value(key) {
        if (this.name === "programs") abortDeletes += 1;
        return originalDelete.call(this, key);
      },
    });
    let abortName = "";
    try {
      await cache.put("abort-quota", Uint8Array.of(11), abortController.signal);
    } catch (error) {
      abortName = error instanceof DOMException ? error.name : "";
    }
    Object.defineProperty(IDBObjectStore.prototype, "put", { configurable: true, value: originalPut });
    Object.defineProperty(IDBObjectStore.prototype, "delete", { configurable: true, value: originalDelete });
    const abortPreservedValue = await cache.get("abort-survivor");
    const abortPreserved = [...(abortPreservedValue ?? [])];
    const quotaValue = await cache.get("quota-new");

    await clearStore();
    await cache.put("old-cold", Uint8Array.of(20));
    await cache.put("old-hot", Uint8Array.of(21));
    const oldHotBefore = [...(await cache.get("old-hot"))];
    for (let index = 0; index < 6; index += 1) {
      await cache.put(`lru-${index}`, Uint8Array.of(index));
    }
    await cache.put("lru-new", Uint8Array.of(22));
    const oldCold = await cache.get("old-cold") === undefined;
    const oldHotValue = await cache.get("old-hot");
    const oldHot = [...(oldHotValue ?? [])];

    await clearStore();
    await cache.put("budget-old", Uint8Array.of(12));
    const cursorPrototype = Object.getOwnPropertyDescriptor(IDBCursorWithValue.prototype, "value")
      ? IDBCursorWithValue.prototype
      : IDBCursor.prototype;
    const cursorValue = Object.getOwnPropertyDescriptor(cursorPrototype, "value");
    if (!cursorValue?.get) throw new Error("cursor value getter unavailable");
    Object.defineProperty(cursorPrototype, "value", {
      ...cursorValue,
      get() {
        const value = cursorValue.get.call(this);
        const key = Array.isArray(this.key) ? this.key[1] : this.key;
        const mib = key === "budget-old" ? 384 : key === "budget-new" ? 256 : null;
        if (mib !== null) {
          const target = value && typeof value === "object" && "bytes" in value
            ? value
            : value?.artifact ?? value;
          const property = target && "bytes" in target ? "bytes" : "byteLength";
          Object.defineProperty(target, property, { value: mib * 1024 * 1024 });
        }
        return value;
      },
    });
    try {
      await cache.put("budget-new", Uint8Array.of(13));
    } finally {
      Object.defineProperty(cursorPrototype, "value", cursorValue);
    }
    const budgetEvicted = await cache.get("budget-old") === undefined;
    const budgetKeptValue = await cache.get("budget-new");
    const budgetKept = [...(budgetKeptValue ?? [])];
    const alreadyAborted = new AbortController();
    alreadyAborted.abort();
    const oversized = { byteLength: BreraCompileCacheTest.MAX_COMPILE_ARTIFACT_BYTES + 1 };
    await cache.put("oversized", oversized);
    const oversizedSkipped = await cache.get("oversized") === undefined;
    let oversizedAbortName = "";
    try {
      await cache.put("oversized-aborted", oversized, alreadyAborted.signal);
    } catch (error) {
      oversizedAbortName = error instanceof DOMException ? error.name : "";
    }
    const sourceRecord = text => ({ path: "MAIN.ERB", layer: 0, text });
    let keyAbortName = "";
    try {
      await cache.hashSources([sourceRecord("cancelled")], alreadyAborted.signal);
    } catch (error) {
      keyAbortName = error instanceof DOMException ? error.name : "";
    }
    const { descriptors, digests } = await cache.hashSources([sourceRecord("A\ufffdB")]);
    const unicodeKey = await cache.streamedKey(Uint8Array.of(1), digests);
    const unicodeRejected = [];
    for (const source of ["A\ud800B", "A\udc00B"]) {
      try {
        await cache.hashSources([sourceRecord(source)]);
        unicodeRejected.push(false);
      } catch (error) {
        unicodeRejected.push(/valid Unicode/.test(error.message));
      }
    }
    return {
      reopened,
      versioned,
      recovered,
      currentRecovered,
      quota: [...(quotaValue ?? [])],
      quotaFailures,
      deletes,
      abortName,
      abortDeletes,
      abortPreserved,
      oldHotBefore,
      oldCold,
      oldHot,
      keyAbortName,
      unicodeBytes: descriptors[0].bytes,
      unicodeKeyValid: typeof unicodeKey === "string",
      unicodeKeyNamespace: unicodeKey.startsWith("bundle-snapshot:test-core:"),
      unicodeRejected,
      oversizedSkipped,
      oversizedAbortName,
      budgetEvicted,
      budgetKept,
    };
  });
  const blobResult = await page.evaluate(async () => {
    const cache = new BreraCompileCacheTest.CompileArtifactCache();
    const original = new Blob([Uint8Array.of(4, 5, 6)]);
    await cache.put("blob-artifact", original);
    const bytes = await cache.get("blob-artifact");
    const blob = BreraCompileCacheTest.compileArtifactBlob(bytes);
    await cache.delete("blob-artifact");
    return { bytes: [...bytes], retained: [...new Uint8Array(await blob.arrayBuffer())], size: blob.size };
  });
  assert.deepEqual(blobResult, { bytes: [4, 5, 6], retained: [4, 5, 6], size: 3 });
  assert.deepEqual(result, {
    reopened: [1],
    versioned: [2],
    recovered: [3],
    currentRecovered: [4],
    quota: [9],
    quotaFailures: 3,
    deletes: 3,
    abortName: "AbortError",
    abortDeletes: 0,
    abortPreserved: [10],
    oldHotBefore: [21],
    oldCold: true,
    oldHot: [21],
    keyAbortName: "AbortError",
    unicodeBytes: 5,
    unicodeKeyValid: true,
    unicodeKeyNamespace: true,
    unicodeRejected: [true, true],
    oversizedSkipped: true,
    oversizedAbortName: "AbortError",
    budgetEvicted: true,
    budgetKept: [13],
  });
} finally {
  await browser.close();
  await new Promise((resolve, reject) =>
    server.close((error) => error ? reject(error) : resolve()),
  );
}

console.log("compile cache browser ok");
