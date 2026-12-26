import assert from "node:assert/strict";
import { build } from "esbuild";

const bundle = await build({
  stdin: {
    contents: `export { OverlayFileProvider, WebDavFileProvider } from "./web/runtime/provider.ts"; export { ProjectFileStore } from "./web/runtime/project-file.ts";`,
    resolveDir: process.cwd(),
    sourcefile: "provider-case-directory-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "browser",
  write: false,
});

const { OverlayFileProvider, ProjectFileStore, WebDavFileProvider } = await import(
  `data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].contents).toString("base64")}`
);

const savedIndexedDb = globalThis.indexedDB;
const navigatorDescriptor = Object.getOwnPropertyDescriptor(globalThis, "navigator");
try {
  globalThis.indexedDB = undefined;
  const provider = (identity, entries, files) => ({
    kind: "local",
    identity,
    writable: false,
    capabilities: { list: true, read: true, write: false, delete: false },
    async list(path) { return (entries.get(path) ?? []).map((entry) => ({ ...entry })); },
    async readFile(path) { return files.get(path)?.slice() ?? null; },
    async writeFile() { throw new Error("read-only fixture"); },
    async deleteFile() { throw new Error("read-only fixture"); },
  });
  const base = provider("case-base", new Map([
    ["", [{ path: "Resources", directory: true }]],
    ["Resources", [{ path: "Resources/Sub", directory: true }]],
    ["Resources/Sub", [{ path: "Resources/Sub/base.erb", directory: false }]],
  ]), new Map([["Resources/Sub/base.erb", Uint8Array.of(1)]]));
  const overlay = provider("case-overlay", new Map([
    ["", [{ path: "resources", directory: true }]],
    ["resources", [{ path: "resources/sub", directory: true }]],
    ["resources/sub", [{ path: "resources/sub/patch.erb", directory: false }]],
  ]), new Map([["resources/sub/patch.erb", Uint8Array.of(2)]]));
  const merged = new OverlayFileProvider(base, overlay, "case-directory");
  assert.deepEqual(await merged.list(""), [
    { path: "resources", directory: true },
  ]);
  assert.deepEqual(await merged.list("resources/sub"), [
    { path: "Resources/Sub/base.erb", directory: false },
    { path: "resources/sub/patch.erb", directory: false },
  ]);

  const baseFile = provider("base-file", new Map([
    ["", [{ path: "node", directory: false }]],
  ]), new Map([["node", Uint8Array.of(1)]]));
  const overlayDirectory = provider("overlay-directory", new Map([
    ["", [{ path: "node", directory: true }]],
    ["node", [{ path: "node/child", directory: false }]],
  ]), new Map([["node/child", Uint8Array.of(2)]]));
  assert.deepEqual(
    await new OverlayFileProvider(baseFile, overlayDirectory, "file-dir").list(""),
    [{ path: "node", directory: true }],
    "a higher-layer directory must shadow a lower-layer file",
  );
  const baseDirectory = provider("base-directory", new Map([
    ["", [{ path: "node", directory: true }]],
    ["node", [{ path: "node/child", directory: false }]],
  ]), new Map([["node/child", Uint8Array.of(1)]]));
  const overlayFile = provider("overlay-file", new Map([
    ["", [{ path: "node", directory: false }]],
  ]), new Map([["node", Uint8Array.of(2)]]));
  assert.deepEqual(
    await new OverlayFileProvider(baseDirectory, overlayFile, "dir-file").list(""),
    [{ path: "node", directory: false }],
    "a higher-layer file must shadow a lower-layer directory",
  );

  const values = {
    "RESOURCES/ICON.PNG": "upper-upper",
    "RESOURCES/icon.png": "upper-lower",
    "resources/ICON.PNG": "lower-upper",
    "resources/icon.png": "lower-lower",
  };
  const caseDirectoryProvider = (identity, rootEntries) => ({
    kind: "local",
    identity,
    writable: false,
    capabilities: { list: true, read: true, write: false, delete: false },
    async list(path) {
      if (path === "") return rootEntries.map((name) => ({ path: name, directory: true }));
      if (path === "RESOURCES" || path === "resources") {
        return [
          { path: `${path}/ICON.PNG`, directory: false },
          { path: `${path}/icon.png`, directory: false },
        ];
      }
      return [];
    },
    async readFile(path) {
      const value = values[path];
      return value === undefined ? null : new TextEncoder().encode(value);
    },
    async writeFile() { throw new Error("read-only fixture"); },
    async deleteFile() { throw new Error("read-only fixture"); },
  });
  const emptyOverlay = provider("case-empty-overlay", new Map(), new Map());
  const sigmaBase = provider("sigma-base", new Map([
    ["", [{ path: "Σdir", directory: true }]],
    ["Σdir", [{ path: "Σdir/base.dat", directory: false }]],
  ]), new Map([["Σdir/base.dat", Uint8Array.of(1)]]));
  const sigmaExtension = provider("sigma-extension", new Map([
    ["", [{ path: "ςdir", directory: true }]],
    ["ςdir", [{ path: "ςdir/extension.dat", directory: false }]],
  ]), new Map([["ςdir/extension.dat", Uint8Array.of(2)]]));
  const sigmaStore = new ProjectFileStore(new OverlayFileProvider(sigmaBase, sigmaExtension, "sigma"), () => false);
  assert.deepEqual(await sigmaStore.readFile("Σdir/base.dat"), Uint8Array.of(1));
  assert.deepEqual(await sigmaStore.readFile("ςdir/extension.dat"), Uint8Array.of(2));
  assert.deepEqual(await sigmaStore.listFiles("Σdir", true), { paths: ["Σdir/base.dat"], found: true });
  assert.deepEqual(await sigmaStore.listFiles("ςdir", true), { paths: ["ςdir/extension.dat"], found: true });
  await assert.rejects(sigmaStore.readFile("σdir/base.dat"), /ambiguous case-insensitive matches/);
  for (const rootEntries of [
    ["RESOURCES", "resources"],
    ["resources", "RESOURCES"],
  ]) {
    const baseCase = caseDirectoryProvider(`case-base-${rootEntries[0]}`, rootEntries);
    const mergedCase = new OverlayFileProvider(baseCase, emptyOverlay, `case-parent-${rootEntries[0]}`);
    assert.deepEqual(
      (await mergedCase.list("")).map(({ path }) => path).sort(),
      ["RESOURCES", "resources"],
      "case-distinct parent directories must remain addressable through an overlay",
    );
    const store = new ProjectFileStore(mergedCase, () => false);
    assert.equal(
      new TextDecoder().decode(await store.readFile("resources/icon.png")),
      "lower-lower",
      "exact-case lower parent lookup must survive an empty overlay",
    );
    assert.equal(
      new TextDecoder().decode(await store.readFile("resources/ICON.PNG")),
      "lower-upper",
      "exact-case lower parent file lookup must survive an empty overlay",
    );
    assert.equal(
      new TextDecoder().decode(await store.readFile("RESOURCES/icon.png")),
      "upper-lower",
      "exact-case upper parent lookup must survive an empty overlay",
    );
    assert.equal(
      new TextDecoder().decode(await store.readFile("RESOURCES/ICON.PNG")),
      "upper-upper",
      "exact-case upper parent file lookup must survive an empty overlay",
    );
    await assert.rejects(
      store.readFile("ReSoUrCeS/icon.png"),
      /ambiguous case-insensitive matches/,
      "a non-exact parent alias must remain ambiguous",
    );
  }

  const writableFiles = new Map([
    ["resources/item.dat", new TextEncoder().encode("base-old")],
    ["RESOURCES/item.dat", new TextEncoder().encode("extension")],
  ]);
  const writableWrites = [];
  const writableDeletes = [];
  const writableProvider = {
    kind: "overlay",
    identity: "write-namespace",
    writable: true,
    capabilities: { list: true, read: true, write: true, delete: true },
    async list(path) {
      if (path === "") return [{ path: "RESOURCES", directory: true }];
      if (path === "RESOURCES") return [{ path: "RESOURCES/item.dat", directory: false }];
      return [];
    },
    async listForWrite(path) {
      if (path === "") return [{ path: "resources", directory: true }];
      if (path === "resources") return [{ path: "resources/item.dat", directory: false }];
      return [];
    },
    async readFile(path) { return writableFiles.get(path)?.slice() ?? null; },
    async readFileForWrite(path) { return writableFiles.get(path)?.slice() ?? null; },
    async writeFile(path, data) {
      writableWrites.push(path);
      writableFiles.set(path, data.slice());
    },
    async writeFileIfUnchanged(path, data, expected) {
      const current = writableFiles.get(path);
      if (!current || current.length !== expected.length || !current.every((value, index) => value === expected[index])) {
        return false;
      }
      writableWrites.push(path);
      writableFiles.set(path, data.slice());
      return true;
    },
    async writeFileIfMissing(path, data) {
      if (writableFiles.has(path)) return false;
      writableWrites.push(path);
      writableFiles.set(path, data.slice());
      return true;
    },
    async deleteFile(path) {
      writableDeletes.push(path);
      writableFiles.delete(path);
    },
  };
  const writableStore = new ProjectFileStore(writableProvider, () => false);
  assert.deepEqual(
    (await writableStore.prepareWrite("resources/item.dat")).primary.data,
    new TextEncoder().encode("base-old"),
    "write reads must resolve the writable namespace instead of the merged read namespace",
  );
  await writableStore.writeFile("resources/item.dat", new TextEncoder().encode("written"));
  assert.deepEqual(writableWrites, ["resources/item.dat"]);
  assert.deepEqual(
    await writableStore.writePreparedFile(
      new TextEncoder().encode("cas"),
      await writableStore.prepareWrite("resources/item.dat"),
    ),
    true,
  );
  assert.deepEqual(writableWrites, ["resources/item.dat", "resources/item.dat"]);
  assert.equal(
    await writableStore.writePreparedFile(
      new TextEncoder().encode("created"),
      await writableStore.prepareWrite("resources/cas-new.dat"),
    ),
    true,
  );
  assert.equal(writableWrites.at(-1), "resources/cas-new.dat");
  await writableStore.writeFile("resources/new.dat", new TextEncoder().encode("new"));
  assert.equal(writableWrites.at(-1), "resources/new.dat");
  await writableStore.deleteFile("resources/item.dat");
  assert.deepEqual(writableDeletes, ["resources/item.dat"]);
  assert.equal(writableFiles.has("RESOURCES/item.dat"), true);

  const idbStores = new Map();
  globalThis.indexedDB = {
    open(name) {
      const request = {};
      const stores = idbStores.get(name) ?? new Map();
      const database = {
        objectStoreNames: { contains: (store) => stores.has(store) },
        createObjectStore(store) { stores.set(store, new Map()); },
        transaction(storeName) {
          const entries = stores.get(storeName);
          let pending = 0;
          let completed = false;
          const transaction = { error: null };
          const finish = () => {
            if (pending === 0 && !completed) {
              completed = true;
              queueMicrotask(() => transaction.oncomplete?.());
            }
          };
          const result = (value) => {
            pending += 1;
            const child = { result: value, error: null };
            queueMicrotask(() => {
              child.onsuccess?.();
              pending -= 1;
              finish();
            });
            return child;
          };
          transaction.objectStore = () => ({
            indexNames: { contains: () => true },
            createIndex() {},
            get: (key) => result(entries.get(key)),
            put: (value) => { entries.set(value.key, value); return result(undefined); },
            delete: (key) => { entries.delete(key); return result(undefined); },
            index: () => ({
              getAll: (value, limit) => result(
                [...entries.values()]
                  .filter((entry) => entry.provider === value || entry.scope === value)
                  .slice(0, limit),
              ),
            }),
          });
          transaction.abort = () => {
            if (completed) return;
            completed = true;
            transaction.onabort?.();
          };
          return transaction;
        },
        close() {},
      };
      idbStores.set(name, stores);
      request.result = database;
      request.transaction = { objectStore: () => database.transaction("entries").objectStore() };
      queueMicrotask(() => {
        if (!stores.size) request.onupgradeneeded?.({ oldVersion: 0, newVersion: 1 });
        request.onsuccess?.();
      });
      return request;
    },
  };
  const savedFetch = globalThis.fetch;
  const savedNavigator = navigatorDescriptor;
  let firstPutStarted = false;
  let releaseFirstPut;
  const firstPutReleased = new Promise((resolve) => { releaseFirstPut = resolve; });
  const requests = [];
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: { locks: { request: (_name, _options, operation) => operation() } },
  });
  const extensionOnlyFiles = new Map([["sav/extension-only.sav", Uint8Array.of(9)]]);
  const extensionOnlyProvider = (identity, files, writable) => ({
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
    async writeFile(path, data) { if (!writable) throw new Error("read-only"); files.set(path, data.slice()); },
    async deleteFile(path) { if (!writable) throw new Error("read-only"); files.delete(path); },
  });
  const extensionOnlyBase = extensionOnlyProvider(
    "extension-only-base",
    new Map([["SAVE/base-only.sav", Uint8Array.of(1)]]),
    true,
  );
  const extensionOnly = extensionOnlyProvider("extension-only", extensionOnlyFiles, false);
  const extensionOnlyOverlay = new OverlayFileProvider(
    extensionOnlyBase,
    extensionOnly,
    "extension-only-delete",
  );
  const extensionOnlyStore = new ProjectFileStore(extensionOnlyOverlay, () => false);
  assert.deepEqual(await extensionOnlyStore.readFile("sav/extension-only.sav"), Uint8Array.of(9));
  extensionOnly.readFile = async () => { throw new Error("deletion must not read extension contents"); };
  await extensionOnlyStore.deleteFile("sav/extension-only.sav");
  assert.equal(await extensionOnlyStore.readFile("sav/extension-only.sav"), null);
  assert.equal(extensionOnlyFiles.has("sav/extension-only.sav"), true);
  assert.deepEqual(
    await extensionOnlyStore.readFile("SAVE/base-only.sav"),
    Uint8Array.of(1),
  );
  const reloadedExtensionOnly = new OverlayFileProvider(
    extensionOnlyBase,
    extensionOnly,
    "extension-only-delete",
  );
  assert.equal(await reloadedExtensionOnly.readFile("sav/extension-only.sav"), null);
  const selectedBaseFiles = new Map([
    ["resources/other.sav", Uint8Array.of(1)],
    ["RESOURCES/item.sav", Uint8Array.of(2)],
  ]);
  const selectedExtensionFiles = new Map([["RESOURCES/item.sav", Uint8Array.of(9)]]);
  const selectedOverlay = new OverlayFileProvider(
    extensionOnlyProvider("selected-base", selectedBaseFiles, true),
    extensionOnlyProvider("selected-extension", selectedExtensionFiles, false),
    "selected-delete",
  );
  const selectedStore = new ProjectFileStore(selectedOverlay, () => false);
  assert.deepEqual(await selectedStore.readFile("resources/item.sav"), Uint8Array.of(9));
  await selectedStore.deleteFile("resources/item.sav");
  assert.equal(selectedBaseFiles.has("RESOURCES/item.sav"), true);
  assert.equal(selectedExtensionFiles.has("RESOURCES/item.sav"), true);
  assert.deepEqual(await selectedStore.readFile("resources/item.sav"), Uint8Array.of(2));
  globalThis.fetch = async (input, init = {}) => {
    const url = new URL(String(input));
    const method = init.method ?? "GET";
    const path = url.pathname;
    requests.push({ method, path });
    if (method === "MKCOL") return new Response(null, { status: 201 });
    if (method === "PUT" && path.includes(".brera-") && !firstPutStarted) {
      firstPutStarted = true;
      await firstPutReleased;
      return new Response(null, { status: 201, headers: { etag: '"temporary"' } });
    }
    if (method === "GET") return new Response(null, { status: 404 });
    if (method === "MOVE") return new Response(null, { status: 201, headers: { etag: '"final"' } });
    throw new Error(`unexpected ${method} ${path}`);
  };
  try {
    const webdav = new WebDavFileProvider("https://example.test/game/");
    const first = webdav.writeFileAtomic("sav/first.sav", Uint8Array.of(1));
    for (let attempt = 0; attempt < 100 && !firstPutStarted; attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    assert.equal(firstPutStarted, true);
    const controller = new AbortController();
    let settled = false;
    const second = webdav.writeFileAtomic("sav/second.sav", Uint8Array.of(2), controller.signal)
      .then(() => { settled = true; }, () => { settled = true; });
    controller.abort(new DOMException("cancel queued atomic write", "AbortError"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(settled, true, "queued atomic writes must observe cancellation immediately");
    releaseFirstPut();
    await first;
    await second;
    assert.equal(requests.some(({ path }) => path.includes("second.sav")), false);
  } finally {
    releaseFirstPut?.();
    globalThis.fetch = savedFetch;
    if (savedNavigator) Object.defineProperty(globalThis, "navigator", savedNavigator);
    else delete globalThis.navigator;
  }
} finally {
  if (savedIndexedDb === undefined) delete globalThis.indexedDB;
  else globalThis.indexedDB = savedIndexedDb;
}

console.log("provider case-directory and queued cancellation checks passed");
