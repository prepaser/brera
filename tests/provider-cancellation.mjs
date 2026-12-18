import assert from "node:assert/strict";
import { createServer } from "node:http";
import { build } from "esbuild";

const bundle = await build({
  stdin: {
    contents: `export { HttpFileProvider } from "./web/runtime/provider-http.ts";
export { withWebDavMutationLock } from "./web/runtime/provider-webdav-state.ts";
export { mapProviderTasks } from "./web/runtime/provider-revision.ts";`,
    resolveDir: process.cwd(),
    sourcefile: "provider-cancellation-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  write: false,
});

const { HttpFileProvider, mapProviderTasks, withWebDavMutationLock } = await import(
  `data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].text).toString("base64")}`
);

{
  const firstError = new Error("first task failed");
  let heldStarted;
  const held = new Promise((resolve) => { heldStarted = resolve; });
  let heldAbortReason;
  const pending = mapProviderTasks(["fail", "hold"], 2, undefined, async (value, signal) => {
    if (value === "hold") {
      signal?.addEventListener("abort", () => { heldAbortReason = signal.reason; }, { once: true });
      heldStarted();
      return new Promise(() => {});
    }
    throw firstError;
  });
  await held;
  await assert.rejects(
    Promise.race([
      pending,
      new Promise((_resolve, reject) => setTimeout(() => reject(new Error("task cancellation hung")), 250)),
    ]),
    (error) => error === firstError,
  );
  assert.equal(heldAbortReason, firstError);

  const controller = new AbortController();
  const reason = new DOMException("caller cancelled", "AbortError");
  const callerPending = mapProviderTasks([1], 1, controller.signal, async (_value, signal) =>
    new Promise((_resolve, reject) => signal?.addEventListener("abort", () => reject(signal.reason), { once: true })));
  controller.abort(reason);
  await assert.rejects(callerPending, (error) => error === reason);
}

globalThis.DOMParser = class {
  parseFromString(html) {
    return {
      querySelectorAll: () => [...html.matchAll(/<a\s+href="([^"]+)"/gi)]
        .map((match) => ({ getAttribute: () => match[1] })),
    };
  }
};

{
  const failingPath = "/fail.ERB";
  const heldPath = "/hold.ERB";
  const requests = [];
  const server = createServer((request, response) => {
    requests.push(request.url);
    if (request.url === "/game/") {
      response.writeHead(200, { "content-type": "text/html" });
      response.end('<a href=".brera-project.json">json</a><a href=".brera-project.msgpack">msgpack</a>');
      return;
    }
    if (request.url?.endsWith(failingPath)) {
      failResponse = response;
      if (holdStarted) {
        response.writeHead(500);
        response.end();
      }
      return;
    }
    if (request.url?.endsWith(heldPath)) {
      request.on("close", () => { holdClosed = true; });
      holdStarted = true;
      if (failResponse) {
        failResponse.writeHead(500);
        failResponse.end();
      }
      return;
    }
    response.writeHead(404);
    response.end();
  });
  let holdStarted = false;
  let holdClosed = false;
  let failResponse;
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  try {
    const address = server.address();
    assert.ok(address && typeof address === "object");
    const provider = new HttpFileProvider(`http://127.0.0.1:${address.port}/game/`);
    const request = provider.captureFileRevision(["fail.ERB", "hold.ERB"]);
    const failure = request
      .then(() => null, (error) => error);
    for (let attempt = 0; !holdStarted && attempt < 100; attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    assert.equal(holdStarted, true, JSON.stringify(requests));
    const failureError = await Promise.race([
      failure,
      new Promise((_resolve, reject) => setTimeout(() => reject(new Error("HTTP sibling cancellation hung")), 1_000)),
    ]);
    assert.match(failureError?.message ?? "", /HTTP 500/);
    for (let attempt = 0; !holdClosed && attempt < 100; attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    assert.equal(holdClosed, true);
  } finally {
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  }
}

{
  const stores = new Map();
  globalThis.indexedDB = {
    open(name) {
      const request = {};
      let databaseStores = stores.get(name);
      const fresh = !databaseStores;
      if (!databaseStores) {
        databaseStores = new Map();
        stores.set(name, databaseStores);
      }
      const database = {
        objectStoreNames: { contains: (store) => databaseStores.has(store) },
        createObjectStore(store) {
          databaseStores.set(store, new Map());
          return {};
        },
        transaction(storeName) {
          const entries = databaseStores.get(storeName);
          let pending = 0;
          let completeQueued = false;
          const transaction = {};
          const finish = () => {
            if (pending || completeQueued) return;
            completeQueued = true;
            queueMicrotask(() => transaction.oncomplete?.());
          };
          const requestFor = (run) => {
            const child = {};
            pending += 1;
            queueMicrotask(() => {
              child.result = run();
              child.onsuccess?.();
              pending -= 1;
              finish();
            });
            return child;
          };
          const objectStore = {
            get: (key) => requestFor(() => entries.get(key)),
            put(value) { entries.set(value.name, value); return requestFor(() => undefined); },
            delete: (key) => { entries.delete(key); return requestFor(() => undefined); },
          };
          transaction.objectStore = () => objectStore;
          return transaction;
        },
        close() {},
      };
      request.result = database;
      request.transaction = { abort() {} };
      if (fresh) queueMicrotask(() => request.onupgradeneeded?.({ oldVersion: 0, newVersion: 1 }));
      queueMicrotask(() => request.onsuccess?.());
      return request;
    },
  };
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: {} });
  let releaseFirst;
  let firstStarted;
  const firstReady = new Promise((resolve) => { firstStarted = resolve; });
  const first = withWebDavMutationLock("shared", async () => {
    firstStarted();
    await new Promise((resolve) => { releaseFirst = resolve; });
  });
  await firstReady;
  const controller = new AbortController();
  const reason = new DOMException("queued cancellation", "AbortError");
  const second = withWebDavMutationLock("shared", async () => {
    throw new Error("canceled operation started");
  }, controller.signal);
  await new Promise((resolve) => setTimeout(resolve, 0));
  controller.abort(reason);
  await assert.rejects(
    Promise.race([
      second,
      new Promise((_resolve, reject) => setTimeout(() => reject(new Error("WebDAV cancellation hung")), 250)),
    ]),
    (error) => error === reason,
  );
  let thirdStarted = false;
  const third = withWebDavMutationLock("shared", async () => { thirdStarted = true; });
  await new Promise((resolve) => setTimeout(resolve, 25));
  assert.equal(thirdStarted, false);
  releaseFirst();
  await first;
  await third;
  assert.equal(thirdStarted, true);
}

console.log("provider cancellation checks passed");
