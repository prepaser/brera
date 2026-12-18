import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/idb-browser.js";
await build({
  stdin: {
    contents: 'export * from "./web/runtime/idb.ts";',
    resolveDir: process.cwd(),
    sourcefile: "idb-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraIdbTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(async () => {
    const name = `brera-idb-test-${crypto.randomUUID()}`;
    const remove = async () => {
      await new Promise((resolve, reject) => {
        const request = indexedDB.deleteDatabase(name);
        request.onsuccess = () => resolve();
        request.onerror = () => reject(request.error);
      });
    };
    await remove();

    const originalOpen = indexedDB.open.bind(indexedDB);
    const originalDelete = indexedDB.deleteDatabase.bind(indexedDB);
    let opens = 0;
    let deletes = 0;
    Object.defineProperty(indexedDB, "open", {
      configurable: true,
      value(...args) {
        opens += 1;
        return originalOpen(...args);
      },
    });
    Object.defineProperty(indexedDB, "deleteDatabase", {
      configurable: true,
      value(...args) {
        deletes += 1;
        return originalDelete(...args);
      },
    });
    const preAbort = new AbortController();
    preAbort.abort();
    let preOpenError = "";
    try {
      await BreraIdbTest.openIdbDatabase(name, { signal: preAbort.signal });
    } catch (error) {
      preOpenError = error instanceof DOMException ? error.name : String(error);
    }
    let preDeleteError = "";
    try {
      await BreraIdbTest.deleteIdbDatabase(name, preAbort.signal);
    } catch (error) {
      preDeleteError = error instanceof DOMException ? error.name : String(error);
    }
    const preAbortCounts = { opens, deletes };
    Object.defineProperty(indexedDB, "open", { configurable: true, value: originalOpen });
    Object.defineProperty(indexedDB, "deleteDatabase", { configurable: true, value: originalDelete });

    let closeCount = 0;
    const originalClose = IDBDatabase.prototype.close;
    Object.defineProperty(IDBDatabase.prototype, "close", {
      configurable: true,
      value(...args) {
        closeCount += 1;
        return originalClose.apply(this, args);
      },
    });
    const delayedOpen = indexedDB.open.bind(indexedDB);
    const requestPrototype = IDBRequest.prototype;
    const originalSuccessDescriptor = Object.getOwnPropertyDescriptor(requestPrototype, "onsuccess");
    if (!originalSuccessDescriptor?.set) throw new Error("IDBRequest onsuccess setter missing");
    Object.defineProperty(requestPrototype, "onsuccess", {
      configurable: true,
      get: originalSuccessDescriptor.get,
      set(handler) {
        originalSuccessDescriptor.set.call(this, handler ? (event) => {
          setTimeout(() => handler(event), 25);
        } : null);
      },
    });
    Object.defineProperty(indexedDB, "open", {
      configurable: true,
      value(...args) {
        return delayedOpen(...args);
      },
    });
    const midAbort = new AbortController();
    const pendingOpen = BreraIdbTest.openIdbDatabase(name, { signal: midAbort.signal });
    midAbort.abort();
    let midOpenError = "";
    try {
      await pendingOpen;
    } catch (error) {
      midOpenError = error instanceof DOMException ? error.name : String(error);
    }
    const deadline = performance.now() + 5_000;
    while (closeCount === 0 && performance.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    Object.defineProperty(indexedDB, "open", { configurable: true, value: delayedOpen });
    Object.defineProperty(requestPrototype, "onsuccess", originalSuccessDescriptor);
    Object.defineProperty(IDBDatabase.prototype, "close", { configurable: true, value: originalClose });
    await remove();

    const versions = [];
    const first = await BreraIdbTest.openIdbDatabase(name, {
      version: 1,
      upgrade: ({ database, oldVersion, newVersion }) => {
        versions.push([oldVersion, newVersion]);
        database.createObjectStore("records", { keyPath: "id" });
      },
    });
    first.close();
    const second = await BreraIdbTest.openIdbDatabase(name, {
      version: 2,
      upgrade: ({ database, oldVersion, newVersion }) => {
        versions.push([oldVersion, newVersion]);
        database.createObjectStore("extra");
      },
    });
    const committed = await BreraIdbTest.runIdbTransaction(
      second,
      "records",
      "readwrite",
      (store, _transaction, track) => track(store.put({ id: "committed", value: 1 })),
    );
    let rolledBack = false;
    try {
      await BreraIdbTest.runIdbTransaction(second, "records", "readwrite", (store, _transaction, track) => {
        track(store.put({ id: "rolled-back", value: 2 }));
        throw new Error("rollback");
      });
    } catch {
      rolledBack = true;
    }
    const check = await BreraIdbTest.runIdbTransaction(
      second,
      "records",
      "readonly",
      (store) => store.get("rolled-back"),
    );
    second.close();
    await remove();
    return {
      preOpenError,
      preDeleteError,
      preAbortCounts,
      midOpenError,
      closeCount,
      versions,
      committed,
      rolledBack,
      rollbackValue: check ?? null,
    };
  });
  assert.deepEqual(result, {
    preOpenError: "AbortError",
    preDeleteError: "AbortError",
    preAbortCounts: { opens: 0, deletes: 0 },
    midOpenError: "AbortError",
    closeCount: 1,
    versions: [[0, 1], [1, 2]],
    committed: "committed",
    rolledBack: true,
    rollbackValue: null,
  });
} finally {
  await browser.close();
}

console.log("idb browser ok");
