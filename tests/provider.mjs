import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { encode } from "@msgpack/msgpack";
import { build } from "esbuild";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const idbStores = new Map();
const idbBlockedNames = new Set();
const idbBlockedThenSuccessNames = new Set();
const idbFailNextNames = new Set();
const idbLastDatabase = new Map();
let idbOpenDelay = 0;
let idbOpenCount = 0;
let idbCloseCount = 0;
let idbFailNextPut = false;
let localLockAttemptObserver;

async function withDeadline(promise, description, milliseconds = 5_000) {
  let timer;
  try {
    return await Promise.race([
      promise,
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error(`timed out waiting for ${description}`)), milliseconds);
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

function watchLocalLockAttempt(path) {
  assert.equal(localLockAttemptObserver, undefined);
  let observe;
  const observed = new Promise((resolve) => { observe = resolve; });
  const listener = (key) => {
    if (typeof key === "string" && key.endsWith(`\0${path}`)) observe();
  };
  localLockAttemptObserver = listener;
  return {
    observed,
    stop() {
      if (localLockAttemptObserver === listener) localLockAttemptObserver = undefined;
    },
  };
}

globalThis.indexedDB = {
  open(name) {
    idbOpenCount += 1;
    const request = {};
    if (idbFailNextNames.delete(name)) {
      queueMicrotask(() => {
        request.error = new Error("IndexedDB open failed");
        request.onerror?.();
      });
      return request;
    }
    const complete = () => {
      const fresh = !idbStores.has(name);
      const stores = idbStores.get(name) ?? new Map();
      idbStores.set(name, stores);
      let closed = false;
      const database = {
        objectStoreNames: { contains: (store) => stores.has(store) },
        createObjectStore(store) {
          stores.set(store, new Map());
        },
        transaction(store) {
          if (closed) throw new DOMException("Database is closed", "InvalidStateError");
          const transaction = {};
          let pendingRequests = 0;
          let completed = false;
          let observedLocalLock;
          const complete = () => {
            if (pendingRequests !== 0 || completed) return;
            completed = true;
            queueMicrotask(() => {
              transaction.oncomplete?.();
              if (observedLocalLock) localLockAttemptObserver?.(observedLocalLock);
            });
          };
          const result = (value, error) => {
            const pending = {};
            pendingRequests += 1;
            queueMicrotask(() => {
              pending.result = value;
              if (error) {
                pending.error = error;
                pending.onerror?.();
                transaction.error = error;
                completed = true;
                transaction.onabort?.();
              } else {
                pending.onsuccess?.();
              }
              pendingRequests -= 1;
              complete();
            });
            return pending;
          };
          transaction.objectStore = () => {
            const entries = stores.get(store);
            return {
              indexNames: { contains: () => true },
              createIndex() {},
              index: () => ({
                getAll: (value, limit) => result(
                  [...entries.values()]
                    .filter((entry) => entry.provider === value || entry.scope === value)
                    .slice(0, limit),
                ),
              }),
              get: (key) => {
                const value = entries.get(key);
                if (name === "brera-local-locks" && store === "locks" && value) {
                  observedLocalLock = key;
                }
                return result(value);
              },
              getAll: () => result([...entries.values()]),
              put: (value) => {
                if (idbFailNextPut) {
                  idbFailNextPut = false;
                  return result(undefined, new Error("IndexedDB write failed"));
                }
                const key = value.key ?? value.id ?? value.name;
                entries.set(key, value);
                return result(key);
              },
              delete: (key) => {
                entries.delete(key);
                return result(undefined);
              },
            };
          };
          return transaction;
        },
        close() { closed = true; idbCloseCount += 1; },
      };
      idbLastDatabase.set(name, database);
      request.result = database;
      if (fresh) request.onupgradeneeded?.();
      queueMicrotask(() => request.onsuccess?.());
    };
    if (idbBlockedNames.has(name)) {
      queueMicrotask(() => request.onblocked?.());
      if (idbBlockedThenSuccessNames.has(name)) queueMicrotask(complete);
    }
    else if (idbOpenDelay) setTimeout(complete, idbOpenDelay);
    else queueMicrotask(complete);
    return request;
  },
};

const directory = await makeWorkspaceTemp("provider-test-");
try {
const outfile = join(directory, "provider-test.mjs");
await build({
  stdin: {
    contents: `export * from "./web/runtime/provider.ts";
export { runtimeProjectFingerprint, runtimeProjectFingerprintWithInventory } from "./web/runtime/project-fingerprint.ts";
export { resolveProviderPathForWrite } from "./web/runtime/project-file.ts";
export { loadWebDavCleanups, removeWebDavCleanup, saveWebDavCleanup } from "./web/runtime/provider-webdav-state.ts";
export { loadOverlayStates, loadOverlayStatePaths, loadOverlayStateBranch, OverlayStateReader, overlayStateScope, overlayStateKey, saveOverlayState } from "./web/runtime/provider-internals.ts";
export { volatileOverlayStates } from "./web/runtime/provider-overlay-state.ts";
export { markWriteUncertain } from "./web/runtime/provider-types.ts";
export { digestBytes } from "./web/runtime/provider-digest.ts"; export { digestBoundedResponse, readBoundedResponse } from "./web/runtime/provider-http.ts";
export { scanProviderBundleSnapshot } from "./web/runtime/project-scan.ts";`,
    resolveDir: process.cwd(),
    sourcefile: "provider-test-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "browser",
  outfile,
});

const {
  HttpFileProvider,
  LocalFileProvider: RuntimeLocalFileProvider,
  OverlayFileProvider,
  ScopedFileProvider,
  persistentProviderIdentity,
  providerPhysicalLockIdentity,
  WebDavFileProvider,
  loadWebDavCleanups,
  loadOverlayStates,
  loadOverlayStatePaths,
  loadOverlayStateBranch,
  overlayStateScope,
  overlayStateKey,
  OverlayStateReader,
  saveOverlayState,
  volatileOverlayStates,
  markWriteUncertain,
  removeWebDavCleanup,
  saveWebDavCleanup,
  digestBytes,
  digestBoundedResponse,
  readBoundedResponse,
  captureProviderSourceRevision,
  providerSourceReceiptMatches,
  providerSourceRevision,
  scanProviderBundleSnapshot,
  providerInventoryRevision,
  providerResourceRevision,
  providerResourceInventory,
  runtimeProjectFingerprint,
  runtimeProjectFingerprintWithInventory,
  resolveProviderPathForWrite,
  MAX_RESOURCE_BYTES,
} = await import(
  `${pathToFileURL(outfile).href}?${Date.now()}`
);

{
  const files = [
    { path: "ERB/é.ERB", digest: "a" },
    { path: "ERB/e\u0301.ERB", digest: "b" },
    { path: "ERB/e\u0301.ERB", digest: "c" },
  ];
  assert.equal(providerSourceReceiptMatches({ kind: "files", files }, { kind: "files", files: [...files].reverse() }), true);
  assert.equal(providerSourceReceiptMatches({ kind: "files", files }, { kind: "files", files: [...files.slice(0, 2), { ...files[2], digest: "changed" }] }), false);
}

class LocalFileProvider extends RuntimeLocalFileProvider {
  constructor(root) {
    root.isSameEntry ??= async (other) => other === root;
    root.resolve ??= async (other) => await root.isSameEntry(other) ? [] : null;
    super(root);
  }
}

{
  const content = new TextEncoder().encode("@MAIN\nRETURN\n");
  const file = { kind: "file", async getFile() { return new Blob([content]); } };
  const root = {
    kind: "directory",
    async *entries() {
      yield ["MAIN.ERB", file];
      yield ["EXTRA\\FUNC.ERB", file];
      yield ["EXTRA", { kind: "directory" }];
    },
    async getFileHandle() { return file; },
  };
  const local = new LocalFileProvider(root);
  assert.ok((await local.list("")).some((entry) => entry.path === "EXTRA\\FUNC.ERB" && entry.literalBackslash));
  await assert.rejects(scanProviderBundleSnapshot(local), /filename contains a backslash.*Rename/);
}

const oneChunk = Uint8Array.of(1, 2, 3);
const oneChunkResult = await readBoundedResponse(
  new Response(new ReadableStream({
    start(controller) {
      controller.enqueue(oneChunk);
      controller.close();
    },
  })),
  "one-chunk",
  16,
);
assert.equal(oneChunkResult, oneChunk);
assert.deepEqual([...oneChunkResult], [1, 2, 3]);
const paddedChunk = Uint8Array.of(9, 1, 2, 3, 9).subarray(1, 4);
const trimmedChunk = await readBoundedResponse(new Response(new ReadableStream({
  start(controller) { controller.enqueue(paddedChunk); controller.close(); },
})), "padded-chunk", 3);
assert.deepEqual([...trimmedChunk], [1, 2, 3]);
assert.equal(trimmedChunk.buffer.byteLength, 3, "do not retain oversized backing storage");
assert.equal((await readBoundedResponse(new Response(null), "empty", 0)).byteLength, 0);
let boundedStreamCancelled = false;
await assert.rejects(readBoundedResponse(new Response(new ReadableStream({
  start(controller) { controller.enqueue(Uint8Array.of(1, 2)); },
  cancel() { boundedStreamCancelled = true; },
})), "over-limit", 1), /exceeds byte limit/);
assert.equal(boundedStreamCancelled, true);
const multiChunkResult = await readBoundedResponse(
  new Response(new ReadableStream({
    start(controller) {
      controller.enqueue(Uint8Array.of(4, 5));
      controller.enqueue(Uint8Array.of(6));
      controller.close();
    },
  })),
  "multi-chunk",
  16,
);
assert.deepEqual([...multiChunkResult], [4, 5, 6]);
for (const length of [55, 56, 63, 64, 65, 120, 191]) {
  const input = Uint8Array.from({ length }, (_, i) => i);
  const response = new Response(new ReadableStream({
    start(controller) {
      controller.enqueue(input.subarray(0, 7));
      controller.enqueue(input.subarray(7));
      controller.close();
    },
  }));
  assert.equal(await digestBoundedResponse(response, "streamed-digest", length), await digestBytes(input));
}
assert.equal(
  await digestBoundedResponse(new Response(null), "empty-digest", 0),
  await digestBytes(new Uint8Array()),
);
let streamedDigestCancelled = false;
await assert.rejects(digestBoundedResponse(new Response(new ReadableStream({
  start(controller) { controller.enqueue(Uint8Array.of(1, 2)); },
  cancel() { streamedDigestCancelled = true; },
})), "over-limit-digest", 1), /exceeds byte limit/);
assert.equal(streamedDigestCancelled, true);
await assert.rejects(
  digestBoundedResponse(new Response(Uint8Array.of(1), {
    headers: { "content-length": "2" },
  }), "content-length-digest", 1),
  /exceeds byte limit/,
);
const digestInput = Uint8Array.of(2, 3);
const digestPromise = digestBytes(digestInput);
digestInput[0] = 9;
assert.equal(await digestPromise, "ee9040f65c341855e070ff438eb0ea9d5b831b2a2c270fb7ef592d750408e3b3");
const digestBuffer = new ArrayBuffer(4);
new Uint8Array(digestBuffer).set([0, 2, 3, 0]);
assert.equal(
  await digestBytes(new Uint8Array(digestBuffer, 1, 2)),
  "ee9040f65c341855e070ff438eb0ea9d5b831b2a2c270fb7ef592d750408e3b3",
);
if (typeof SharedArrayBuffer === "function") {
  const sharedBuffer = new SharedArrayBuffer(2);
  new Uint8Array(sharedBuffer).set([2, 3]);
  assert.equal(
    await digestBytes(new Uint8Array(sharedBuffer)),
    "ee9040f65c341855e070ff438eb0ea9d5b831b2a2c270fb7ef592d750408e3b3",
  );
}

const scopedCalls = [];
const scopedBase = {
  kind: "webdav",
  capabilities: { list: true, read: true, write: true, delete: true },
  identity: "webdav:https://example.test/extensions/",
  physicalWriteIdentity: "physical:webdav",
  writable: true,
  async list(path) {
    scopedCalls.push(["list", path]);
    if (path === "mods/alpha") {
      return [
        { path: "mods/alpha/ERB", directory: true },
        { path: "mods/alpha/extension.json", directory: false },
        { path: "outside", directory: true },
      ];
    }
    if (path === "mods/alpha/ERB") {
      return [
        { path: "mods/alpha/ERB/MAIN.ERB", directory: false },
        { path: "mods/beta", directory: true },
      ];
    }
    return [];
  },
  async loadProjectFiles() {
    scopedCalls.push(["pack"]);
    return [
      { path: "mods/alpha/ERB/MAIN.ERB", data: Uint8Array.of(1) },
      { path: "mods/beta/ERB/OTHER.ERB", data: Uint8Array.of(2) },
    ];
  },
  async listProjectFiles() {
    scopedCalls.push(["index"]);
    return ["mods/alpha/ERB/MAIN.ERB", "mods/beta/ERB/OTHER.ERB"];
  },
  async readFile(path) {
    scopedCalls.push(["read", path]);
    if (path === "mods/alpha/.brera-project.msgpack") {
      return encode({
        version: 1,
        files: [{ path: "ERB/MAIN.ERB", data: Uint8Array.of(1) }],
      });
    }
    if (path === "mods/alpha/.brera-project.json") {
      return new TextEncoder().encode(JSON.stringify({
        version: 1,
        files: ["ERB/MAIN.ERB"],
      }));
    }
    return Uint8Array.of(7);
  },
  async readFileForWrite(path) {
    scopedCalls.push(["read-write", path]);
    return Uint8Array.of(8);
  },
  async writeFile(path, data) {
    scopedCalls.push(["write", path, [...data]]);
  },
  async writeFileIfUnchanged(path, data, expected) {
    scopedCalls.push(["unchanged", path, [...data], [...expected]]);
    return true;
  },
  async writeFileIfMissing(path, data) {
    scopedCalls.push(["missing", path, [...data]]);
    return true;
  },
  async writeFileAtomic(path, data) {
    scopedCalls.push(["atomic", path, [...data]]);
  },
  async restoreFileIfOwned(path, data, written) {
    scopedCalls.push(["restore", path, [...data], [...written]]);
    return true;
  },
  async deleteFile(path) {
    scopedCalls.push(["delete", path]);
  },
  invalidate() {
    scopedCalls.push(["invalidate"]);
  },
};
const scoped = new ScopedFileProvider(scopedBase, "mods/alpha");
assert.equal(scoped.kind, "webdav");
assert.equal(scoped.identity, "scoped:webdav:https://example.test/extensions/\0mods/alpha");
assert.equal(scoped.physicalWriteIdentity, "scoped:physical:webdav\0mods/alpha");
assert.equal(scoped.writable, true);
assert.deepEqual(await scoped.list(""), [
  { path: "ERB", directory: true },
  { path: "extension.json", directory: false },
]);
assert.deepEqual(await scoped.list("ERB"), [
  { path: "ERB/MAIN.ERB", directory: false },
]);
assert.deepEqual(await scoped.loadProjectFiles(), [
  { path: "ERB/MAIN.ERB", data: Uint8Array.of(1) },
]);
assert.deepEqual(await scoped.listProjectFiles(), ["ERB/MAIN.ERB"]);
assert.deepEqual(await scoped.readFile("ERB/MAIN.ERB"), Uint8Array.of(7));
assert.deepEqual(await scoped.readFileForWrite?.("ERB/MAIN.ERB"), Uint8Array.of(8));
await scoped.writeFile("ERB/MAIN.ERB", Uint8Array.of(1));
assert.equal(await scoped.writeFileIfUnchanged?.("ERB/MAIN.ERB", Uint8Array.of(2), Uint8Array.of(1)), true);
assert.equal(await scoped.writeFileIfMissing?.("ERB/NEW.ERB", Uint8Array.of(3)), true);
await scoped.writeFileAtomic?.("ERB/MAIN.ERB", Uint8Array.of(4));
assert.equal(await scoped.restoreFileIfOwned?.("ERB/MAIN.ERB", Uint8Array.of(1), Uint8Array.of(4)), true);
await scoped.deleteFile("ERB/MAIN.ERB");
scoped.invalidate();
assert.throws(() => scoped.readFile("../outside"), /unsafe provider path/);
assert.throws(() => new ScopedFileProvider(scopedBase, "mods/../outside"), /unsafe provider path/);
assert.deepEqual(scopedCalls, [
  ["list", "mods/alpha"],
  ["list", "mods/alpha/ERB"],
  ["read", "mods/alpha/.brera-project.msgpack"],
  ["read", "mods/alpha/.brera-project.json"],
  ["read", "mods/alpha/ERB/MAIN.ERB"],
  ["read-write", "mods/alpha/ERB/MAIN.ERB"],
  ["write", "mods/alpha/ERB/MAIN.ERB", [1]],
  ["unchanged", "mods/alpha/ERB/MAIN.ERB", [2], [1]],
  ["missing", "mods/alpha/ERB/NEW.ERB", [3]],
  ["atomic", "mods/alpha/ERB/MAIN.ERB", [4]],
  ["restore", "mods/alpha/ERB/MAIN.ERB", [1], [4]],
  ["delete", "mods/alpha/ERB/MAIN.ERB"],
  ["invalidate"],
]);

const nestedFiles = new Map([
  ["Collections/Outer/Inner/ERB/MAIN.ERB", Uint8Array.of(1)],
  ["Collections/Outer/Inner/.brera-project.msgpack", encode({
    version: 1,
    files: [{ path: "ERB/MAIN.ERB", data: Uint8Array.of(1) }],
  })],
  ["Collections/Outer/Inner/.brera-project.json", new TextEncoder().encode(JSON.stringify({
    version: 1,
    files: ["ERB/MAIN.ERB"],
  }))],
]);
const nestedPathKey = (path) => [...nestedFiles.keys()].find((candidate) =>
  candidate.toLowerCase() === path.toLowerCase());
const nestedRoot = {
  kind: "local",
  identity: "nested-root",
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list(path) {
    const prefix = path ? `${path.replace(/\/$/, "")}/` : "";
    const entries = new Map();
    for (const candidate of nestedFiles.keys()) {
      if (!candidate.toLowerCase().startsWith(prefix.toLowerCase())) continue;
      const rest = candidate.slice(prefix.length);
      const slash = rest.indexOf("/");
      const name = slash < 0 ? rest : rest.slice(0, slash);
      const child = prefix + name;
      entries.set(child.toLowerCase(), { path: child, directory: slash >= 0 });
    }
    return [...entries.values()];
  },
  async readFile(path) {
    const existing = nestedPathKey(path);
    return existing ? nestedFiles.get(existing).slice() : null;
  },
  async readFileForWrite(path) { return this.readFile(path); },
  async writeFile(path, data) {
    const existing = nestedPathKey(path);
    nestedFiles.set(existing ?? path, data.slice());
  },
  async writeFileIfUnchanged(path, data, expected) {
    const existing = nestedPathKey(path);
    const current = existing ? nestedFiles.get(existing) : null;
    if (!current || current.length !== expected.length || current.some((value, index) => value !== expected[index])) return false;
    nestedFiles.set(existing, data.slice());
    return true;
  },
  async writeFileIfMissing(path, data) {
    if (nestedPathKey(path)) return false;
    nestedFiles.set(path, data.slice());
    return true;
  },
  async deleteFile(path) {
    const existing = nestedPathKey(path);
    if (existing) nestedFiles.delete(existing);
  },
};
const nestedOuter = new ScopedFileProvider(nestedRoot, "Collections/Outer");
const nestedInner = new ScopedFileProvider(nestedOuter, "inner");
assert.equal(nestedInner.identity, "scoped:scoped:nested-root\0Collections/Outer\0inner");
assert.equal(
  await persistentProviderIdentity(nestedInner.identity),
  "nested-root\0Collections/Outer\0inner",
);
assert.deepEqual(await nestedInner.list("erb"), [
  { path: "Collections/Outer/inner/ERB/MAIN.ERB", directory: false },
].map(({ path, directory }) => ({
  path: `erb/${path.slice("Collections/Outer/inner/ERB/".length)}`,
  directory,
})));
assert.deepEqual(await nestedInner.readFile("erb/main.erb"), Uint8Array.of(1));
assert.deepEqual(await nestedInner.loadProjectFiles(), [
  { path: "ERB/MAIN.ERB", data: Uint8Array.of(1) },
]);
assert.deepEqual(await nestedInner.listProjectFiles(), ["ERB/MAIN.ERB"]);
await nestedInner.writeFile("erb/main.erb", Uint8Array.of(2));
assert.deepEqual(await nestedInner.readFile("ERB/MAIN.ERB"), Uint8Array.of(2));
await nestedInner.deleteFile("ERB/MAIN.ERB");
assert.equal(await nestedInner.readFile("ERB/MAIN.ERB"), null);

const scopedMinimal = new ScopedFileProvider({
  kind: "http",
  capabilities: { list: true, read: true, write: false, delete: false },
  identity: "https://example.test/",
  writable: false,
  async list() { return []; },
  async readFile() { return null; },
  async writeFile() { throw new Error("read-only"); },
  async deleteFile() { throw new Error("read-only"); },
}, "extension");
assert.equal(scopedMinimal.physicalWriteIdentity, "scoped:https://example.test/\0extension");
assert.equal(scopedMinimal.readFileForWrite, undefined);
assert.equal(scopedMinimal.writeFileIfUnchanged, undefined);
assert.equal(scopedMinimal.writeFileIfMissing, undefined);
assert.equal(scopedMinimal.writeFileAtomic, undefined);
assert.equal(scopedMinimal.restoreFileIfOwned, undefined);
assert.equal(scopedMinimal.revision, undefined);
assert.equal(await scopedMinimal.loadProjectFiles(), null);
assert.equal(await scopedMinimal.listProjectFiles(), null);

const firstHandle = { name: "game" };
const secondHandle = { name: "game" };
const firstLocal = new LocalFileProvider(firstHandle);
assert.equal(firstLocal.identity, new LocalFileProvider(firstHandle).identity);
assert.notEqual(firstLocal.identity, new LocalFileProvider(secondHandle).identity);
assert.match(firstLocal.identity, /^local:game:/);
let revisionBytes = Uint8Array.of(1);
const revisionFile = {
  get size() { return revisionBytes.byteLength; },
  lastModified: 1,
  async arrayBuffer() { return revisionBytes.slice().buffer; },
};
const revisionRoot = {
  name: "revision-root",
  async getFileHandle() { return { async getFile() { return revisionFile; } }; },
};
const localRevisionProvider = new LocalFileProvider(revisionRoot);
const readRevision = async (...args) => (await captureProviderSourceRevision(...args)).revision;
const localRevision = await readRevision(localRevisionProvider, ["MAIN.ERB"]);
revisionBytes = Uint8Array.of(2);
assert.notEqual(localRevision, await readRevision(localRevisionProvider, ["MAIN.ERB"]));
{
  let opens = 0;
  let current = revisionRoot;
  const local = new LocalFileProvider({
    name: "revision-folders",
    async getDirectoryHandle() { opens++; return current; },
  });
  const paths = ["ERB/A.ERB", "ERB/B.ERB"];
  const before = await readRevision(local, paths);
  assert.equal(opens, 1);
  current = { async getFileHandle() { throw new DOMException("missing", "NotFoundError"); } };
  assert.notEqual(await readRevision(local, paths), before, "verification must reopen a replaced parent");
}
let oversizedRevisionRead = false;
const oversizedRevisionProvider = new LocalFileProvider({
  name: "oversized-revision",
  async getFileHandle() {
    return {
      async getFile() {
        return {
          size: 16 * 1024 * 1024 + 1,
          lastModified: 1,
          async arrayBuffer() {
            oversizedRevisionRead = true;
            return new ArrayBuffer(0);
          },
        };
      },
    };
  },
});
await assert.rejects(
  readRevision(oversizedRevisionProvider, ["TOO-LARGE.ERB"]),
  /exceeds byte limit/,
);
assert.equal(oversizedRevisionRead, false);
await assert.rejects(
  oversizedRevisionProvider.writeFileIfUnchanged(
    "TOO-LARGE.ERB",
    Uint8Array.of(1),
    Uint8Array.of(0),
  ),
  /exceeds byte limit/,
);
assert.equal(oversizedRevisionRead, false);

let oversizedWriteMutation = false;
const oversizedWriteProvider = new LocalFileProvider({
  name: "oversized-write",
  async getFileHandle() {
    oversizedWriteMutation = true;
    throw new Error("oversized write reached the filesystem");
  },
});
const oversizedWrite = new Uint8Array(16 * 1024 * 1024 + 1);
for (const operation of [
  () => oversizedWriteProvider.writeFile("TOO-LARGE.ERB", oversizedWrite),
  () => oversizedWriteProvider.writeFileAtomic("TOO-LARGE.ERB", oversizedWrite),
  () => oversizedWriteProvider.writeFileIfMissing("TOO-LARGE.ERB", oversizedWrite),
  () => oversizedWriteProvider.writeFileIfUnchanged(
    "TOO-LARGE.ERB",
    oversizedWrite,
    Uint8Array.of(0),
  ),
]) {
  await assert.rejects(Promise.resolve().then(operation), /exceeds byte limit/);
}
assert.equal(oversizedWriteMutation, false);

const navigatorDescriptor = Object.getOwnPropertyDescriptor(globalThis, "navigator");
const localLockNames = [];
const localLockTails = new Map();
let sharedGateActive = 0;
const sharedGateQueue = [];
function runSharedGate() {
  if (sharedGateActive < 0 || !sharedGateQueue.length || (sharedGateActive && sharedGateQueue[0].exclusive)) return;
  while (sharedGateQueue.length && sharedGateActive >= 0) {
    const next = sharedGateQueue[0];
    if (next.exclusive && sharedGateActive) break;
    sharedGateQueue.shift();
    if (next.exclusive) sharedGateActive = -1;
    else sharedGateActive += 1;
    Promise.resolve().then(next.callback).then(next.resolve, next.reject).finally(() => {
      if (next.exclusive) sharedGateActive = 0;
      else sharedGateActive -= 1;
      runSharedGate();
    });
    if (next.exclusive) break;
  }
}
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  value: {
    locks: {
      request(name, options, callback) {
        localLockNames.push(name);
        if (name === "brera-local-physical-gate") {
          return new Promise((resolve, reject) => {
            sharedGateQueue.push({ exclusive: options.mode === "exclusive", callback, resolve, reject });
            runSharedGate();
          });
        }
        const tail = localLockTails.get(name) ?? Promise.resolve();
        const result = tail.then(callback);
        localLockTails.set(name, result.then(() => undefined, () => undefined));
        return result;
      },
    },
  },
});
try {
  const encoder = new TextEncoder();
  const original = encoder.encode("original\n");
  const external = encoder.encode("external\n");
  let localData = original.slice();
  let replaceAfterWrite = false;
  let replaceDuringWrite = false;
  let replaceBeforeWrite = false;
  const localFile = {
    async getFile() {
      return { arrayBuffer: async () => localData.slice().buffer };
    },
    async createWritable() {
      if (replaceBeforeWrite) localData = external.slice();
      let next = new Uint8Array();
      return {
        async write(data) {
          next = new Uint8Array(data);
          if (replaceDuringWrite) localData = external.slice();
        },
        async close() {
          localData = replaceAfterWrite ? external.slice() : next;
        },
        async abort() {},
      };
    },
  };
  const localRoot = {
    name: "local-write",
    async getFileHandle() { return localFile; },
  };
  const localWriter = new LocalFileProvider(localRoot);
  assert.deepEqual(
    await Promise.all([
      localWriter.writeFileIfUnchanged("MAIN.ERB", encoder.encode("first\n"), original),
      localWriter.writeFileIfUnchanged("MAIN.ERB", encoder.encode("second\n"), original),
    ]),
    [true, false],
  );
  assert.equal(new TextDecoder().decode(localData), "first\n");
  const localWriteKey = `brera-local-write:${await providerPhysicalLockIdentity(localWriter.identity)}\0MAIN.ERB`;
  assert.equal(localLockNames.filter((name) => name === localWriteKey).length, 2);
  localData = original.slice();
  replaceAfterWrite = true;
  assert.equal(
    await localWriter.writeFileIfUnchanged("MAIN.ERB", encoder.encode("written\n"), original),
    true,
  );
  assert.deepEqual(localData, external);
  localData = original.slice();
  replaceAfterWrite = false;
  replaceBeforeWrite = true;
  assert.equal(
    await localWriter.writeFileIfUnchanged("MAIN.ERB", encoder.encode("stale\n"), original),
    false,
  );
  assert.deepEqual(localData, external);
  replaceBeforeWrite = false;
  localData = original.slice();
  replaceDuringWrite = true;
  assert.equal(
    await localWriter.writeFileIfUnchanged("MAIN.ERB", encoder.encode("staged\n"), original),
    false,
  );
  assert.deepEqual(localData, external);
  replaceDuringWrite = false;

  const swappedData = new Map([
    ["old", original.slice()],
    ["new", external.slice()],
  ]);
  let activeDirectory;
  let swapArmed = false;
  const swapFile = (owner) => ({
    kind: "file",
    name: "quick.brq",
    async isSameEntry(other) { return this === other; },
    async getFile() {
      const data = swappedData.get(owner).slice();
      return {
        async arrayBuffer() {
          if (owner === "old" && swapArmed) {
            swapArmed = false;
            activeDirectory = newDirectory;
          }
          return data.buffer;
        },
      };
    },
    async createWritable() {
      let next;
      return {
        async write(value) { next = new Uint8Array(value); },
        async close() { swappedData.set(owner, next); },
      };
    },
  });
  const directory = (owner) => {
    const file = swapFile(owner);
    return {
      kind: "directory",
      name: "sav",
      async isSameEntry(other) { return this === other; },
      async getFileHandle() { return file; },
      async removeEntry() { swappedData.delete(owner); },
    };
  };
  const oldDirectory = directory("old");
  const newDirectory = directory("new");
  activeDirectory = oldDirectory;
  const swapRoot = {
    name: "parent-swap",
    async resolve(other) { return other === this ? [] : other === oldDirectory || other === newDirectory ? ["sav"] : null; },
    async getDirectoryHandle() { return activeDirectory; },
  };
  const swapProvider = new LocalFileProvider(swapRoot);
  swapArmed = true;
  assert.equal(
    await swapProvider.writeFileIfUnchanged("sav/quick.brq", Uint8Array.of(9), original),
    false,
  );
  assert.deepEqual(swappedData.get("new"), external);
  activeDirectory = oldDirectory;
  swapArmed = true;
  assert.equal(
    await swapProvider.deleteFileIfUnchanged("sav/quick.brq", original),
    false,
  );
  assert.deepEqual(swappedData.get("new"), external);

  const delayedRoot = (name, initial, delayed) => {
    let data = initial.slice();
    let reads = 0;
    let release;
    let entered;
    const waiting = new Promise((resolve) => {
      entered = resolve;
    });
    const released = new Promise((resolve) => {
      release = resolve;
    });
    const file = {
          async getFile() {
            reads += 1;
            return { arrayBuffer: async () => data.slice().buffer };
          },
          async createWritable() {
            let next = new Uint8Array();
            return {
              async write(value) {
                next = new Uint8Array(value);
              },
              async close() {
                if (delayed) {
                  entered();
                  await released;
                }
                data = next;
              },
            };
          },
        };
    return {
      name,
      async isSameEntry(other) { return other === this; },
      async getFileHandle() { return file; },
      waiting,
      release,
      reads: () => reads,
    };
  };
  const sharedRoot = delayedRoot("shared-root", Uint8Array.of(0), true);
  const sharedFirst = new LocalFileProvider(sharedRoot);
  const sharedSecond = new LocalFileProvider(sharedRoot);
  const firstWrite = sharedFirst.writeFileIfUnchanged("quick.brq", Uint8Array.of(1), Uint8Array.of(0));
  await sharedRoot.waiting;
  const secondWrite = sharedSecond.writeFileIfUnchanged("quick.brq", Uint8Array.of(2), Uint8Array.of(0));
  await Promise.resolve();
  assert.equal(sharedRoot.reads(), 4, "same root entered the conditional write concurrently");
  sharedRoot.release();
  assert.deepEqual(await Promise.all([firstWrite, secondWrite]), [true, false]);

  const slowRoot = delayedRoot("slow-root", Uint8Array.of(0), true);
  const otherRoot = delayedRoot("other-root", Uint8Array.of(0), false);
  const slowWrite = new LocalFileProvider(slowRoot).writeFileIfUnchanged(
    "quick.brq",
    Uint8Array.of(1),
    Uint8Array.of(0),
  );
  await slowRoot.waiting;
  assert.equal(
    await new LocalFileProvider(otherRoot).writeFileIfUnchanged(
      "quick.brq",
      Uint8Array.of(2),
      Uint8Array.of(0),
    ),
    true,
  );
  slowRoot.release();
  assert.equal(await slowWrite, true);

  const savedIndexedDb = globalThis.indexedDB;
  globalThis.indexedDB = undefined;
  const fallbackRoot = () => ({
    name: "fallback-root",
    async isSameEntry() { return true; },
  });
  await assert.rejects(
    persistentProviderIdentity(new LocalFileProvider(fallbackRoot()).identity),
    /durable local identity storage is unavailable/,
  );
  assert.deepEqual(
    await Promise.all([
      providerPhysicalLockIdentity(new LocalFileProvider(fallbackRoot()).identity),
      providerPhysicalLockIdentity(new LocalFileProvider(fallbackRoot()).identity),
    ]),
    ["local:fallback-root", "local:fallback-root"],
  );
  globalThis.indexedDB = savedIndexedDb;
} finally {
  if (navigatorDescriptor) Object.defineProperty(globalThis, "navigator", navigatorDescriptor);
  else delete globalThis.navigator;
}

globalThis.DOMParser = class {
  parseFromString(html) {
    return {
      querySelectorAll() {
        return [...html.matchAll(/<a\s+href="([^"]+)"/gi)].map((match) => ({
          getAttribute: () => match[1],
        }));
      },
    };
  }
};

const http = new HttpFileProvider("https://example.test/game/");
assert.deepEqual(http.capabilities, { list: true, read: true, write: false, delete: false });
await assert.rejects(http.deleteFile("sav/save01.sav"), /read-only/);
const nonConditionalOverlay = new OverlayFileProvider(
  {
    kind: "local",
    identity: "base",
    writable: true,
    capabilities: { list: true, read: true, write: true, delete: true },
    async list() { return []; },
    async readFile() { return null; },
    async writeFile() {},
    async deleteFile() {},
  },
  {
    kind: "http",
    identity: "overlay",
    writable: false,
    capabilities: { list: true, read: true, write: false, delete: false },
    async list() { return []; },
    async readFile() { return null; },
    async writeFile() { throw new Error("read-only"); },
    async deleteFile() { throw new Error("read-only"); },
  },
  "test",
);
assert.equal(nonConditionalOverlay.writeFileIfUnchanged, undefined);
const sharedBase = {
  ...nonConditionalOverlay,
  identity: "shared-base",
  async writeFileIfUnchanged() { return true; },
  async writeFileIfMissing() { return true; },
};
assert.equal(
  new OverlayFileProvider(sharedBase, nonConditionalOverlay, "one").physicalWriteIdentity,
  new OverlayFileProvider(sharedBase, nonConditionalOverlay, "two").physicalWriteIdentity,
);
const overlayBaseFiles = new Map([
  ["sav/slot.sav", Uint8Array.of(1)],
  ["resources/item.dat", Uint8Array.of(2)],
]);
const overlayExtensionFiles = new Map([
  ["sav/slot.sav", Uint8Array.of(9)],
  ["resources/item.dat", Uint8Array.of(8)],
]);
const mapFileKey = (files, path) => [...files.keys()].find((key) => key.toLowerCase() === path.toLowerCase());
const mapProvider = (identity, files, writable) => ({
  kind: writable ? "local" : "http",
  identity,
  writable,
  capabilities: { list: true, read: true, write: writable, delete: writable },
  async list(directory) {
    return [...files.keys()]
      .filter((path) => path.split("/").slice(0, -1).join("/").toLowerCase() === directory.toLowerCase())
      .map((path) => ({ path, directory: false }));
  },
  async readFile(path) {
    const key = mapFileKey(files, path);
    return key ? files.get(key).slice() : null;
  },
  async writeFile(path, data) {
    if (!writable) throw new Error("read-only");
    files.set(path, data.slice());
  },
  async writeFileAtomic(path, data) {
    if (!writable) throw new Error("read-only");
    files.set(path, data.slice());
  },
  async writeFileIfUnchanged(path, data, expected) {
    const key = mapFileKey(files, path);
    const current = key ? files.get(key) : null;
    if (!current || current.length !== expected.length || current.some((value, index) => value !== expected[index])) {
      return false;
    }
    files.set(key, data.slice());
    return true;
  },
  async writeFileIfMissing(path, data) {
    if (mapFileKey(files, path)) return false;
    files.set(path, data.slice());
    return true;
  },
  async restoreFileIfOwned(path, data) {
    files.set(path, data.slice());
    return true;
  },
  async deleteFile(path) {
    if (!writable) throw new Error("read-only");
    files.delete(path);
  },
});
const caseFiles = new Map();
const exactCaseBase = {
  kind: "local",
  identity: "case-base",
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list(path) {
    if (!path) return [{ path: "sav", directory: true }];
    return [...caseFiles.keys()]
      .filter((candidate) => candidate.slice(0, candidate.lastIndexOf("/")) === path)
      .map((candidate) => ({ path: candidate, directory: false }));
  },
  async readFile(path) { return caseFiles.get(path)?.slice() ?? null; },
  async writeFile(path, data) { caseFiles.set(path, data.slice()); },
  async writeFileIfMissing(path, data) {
    if (caseFiles.has(path)) return false;
    caseFiles.set(path, data.slice());
    return true;
  },
  async deleteFile(path) { caseFiles.delete(path); },
};
const caseShadow = new OverlayFileProvider(
  exactCaseBase,
  mapProvider("case-extension", new Map(), false),
  "case-rename",
);
await caseShadow.writeFile("sav/Slot.sav", Uint8Array.of(7));
caseFiles.set("sav/slot.sav", caseFiles.get("sav/Slot.sav"));
caseFiles.delete("sav/Slot.sav");
assert.deepEqual(await caseShadow.readFile("sav/slot.sav"), Uint8Array.of(7));
assert.equal(await caseShadow.writeFileIfMissing?.("sav/Slot.sav", Uint8Array.of(8)), false);
assert.equal(caseFiles.size, 1);
const shadowed = new OverlayFileProvider(
  mapProvider("shadow-base", overlayBaseFiles, true),
  mapProvider("shadow-extension", overlayExtensionFiles, false),
  "shadow",
);
assert.deepEqual(await shadowed.readFile("SAV/SLOT.SAV"), Uint8Array.of(9));
await shadowed.writeFile("sav/slot.sav", Uint8Array.of(3));
assert.deepEqual(await shadowed.readFile("SAV/SLOT.SAV"), Uint8Array.of(3));
assert.deepEqual(await shadowed.list("sav"), [{ path: "sav/slot.sav", directory: false }]);
await shadowed.writeFileAtomic("resources/item.dat", Uint8Array.of(4));
assert.deepEqual(await shadowed.readFile("resources/item.dat"), Uint8Array.of(4));
assert.equal(
  await shadowed.writeFileIfUnchanged?.("resources/item.dat", Uint8Array.of(5), Uint8Array.of(4)),
  true,
);
assert.deepEqual(await shadowed.readFile("resources/item.dat"), Uint8Array.of(5));
assert.equal(await shadowed.writeFileIfMissing?.("sav/new.sav", Uint8Array.of(6)), true);
assert.deepEqual(await shadowed.readFile("sav/new.sav"), Uint8Array.of(6));
assert.equal(await shadowed.restoreFileIfOwned("resources/item.dat", Uint8Array.of(7), Uint8Array.of(5)), true);
assert.deepEqual(await shadowed.readFile("resources/item.dat"), Uint8Array.of(7));
let conflictBaseListCalls = 0;
let conflictBasePathListCalls = 0;
const conflictBase = {
  ...mapProvider("conflict-base", new Map([["resources/item", Uint8Array.of(1)]]), true),
  async list(path) {
    conflictBaseListCalls += 1;
    if (path === "resources/item") {
      conflictBasePathListCalls += 1;
      throw new DOMException("is a file", "TypeMismatchError");
    }
    if (path === "resources") return [{ path: "resources/item", directory: false }];
    return [];
  },
};
const conflictExtension = {
  ...mapProvider("conflict-extension", new Map(), false),
  async list(path) {
    if (path === "resources") return [{ path: "resources/item", directory: true }];
    if (path === "resources/item") return [{ path: "resources/item/child.png", directory: false }];
    return [];
  },
};
const conflictOverlay = new OverlayFileProvider(conflictBase, conflictExtension, "conflict");
assert.deepEqual(await conflictOverlay.list("resources/item"), [
  { path: "resources/item/child.png", directory: false },
]);
assert.equal(conflictBaseListCalls, 1);
assert.equal(conflictBasePathListCalls, 0);
const restoreFailureFiles = new Map([["sav/slot.sav", Uint8Array.of(9)]]);
const restoreFailureBase = mapProvider("restore-failure-base", restoreFailureFiles, true);
restoreFailureBase.restoreFileIfOwned = async (path, data) => {
  restoreFailureFiles.set(path, data.slice());
  idbFailNextPut = true;
  return true;
};
const restoreFailureOverlay = new OverlayFileProvider(
  restoreFailureBase,
  mapProvider("restore-failure-extension", new Map(), false),
  "restore-failure",
);
await assert.rejects(
  restoreFailureOverlay.restoreFileIfOwned("sav/slot.sav", Uint8Array.of(7), Uint8Array.of(9)),
  /IndexedDB write failed/,
);
assert.deepEqual(restoreFailureFiles.get("sav/slot.sav"), Uint8Array.of(9));
await shadowed.deleteFile("sav/slot.sav");
assert.equal(await shadowed.readFile("sav/slot.sav"), null);
assert.deepEqual(await shadowed.list("sav"), [{ path: "sav/new.sav", directory: false }]);
const reloadedShadow = new OverlayFileProvider(
  mapProvider("shadow-base", overlayBaseFiles, true),
  mapProvider("shadow-extension", overlayExtensionFiles, false),
  "shadow",
);
assert.equal(await reloadedShadow.readFile("sav/slot.sav"), null);
assert.deepEqual(await reloadedShadow.readFile("resources/item.dat"), Uint8Array.of(7));
overlayBaseFiles.set("sav/slot.sav", Uint8Array.of(10));
assert.deepEqual(await reloadedShadow.readFile("sav/slot.sav"), Uint8Array.of(10));
const isolatedShadow = new OverlayFileProvider(
  mapProvider("shadow-base", overlayBaseFiles, true),
  mapProvider("shadow-extension", overlayExtensionFiles, false),
  "isolated",
);
assert.deepEqual(await isolatedShadow.readFile("sav/slot.sav"), Uint8Array.of(9));
const orderedBaseFiles = new Map([["sav/ordered.sav", Uint8Array.of(1)]]);
const orderedExtensionFiles = new Map([["sav/ordered.sav", Uint8Array.of(9)]]);
const orderedFirst = new OverlayFileProvider(
  mapProvider("ordered-base", orderedBaseFiles, true),
  mapProvider("ordered-extension", orderedExtensionFiles, false),
  "ordered",
);
const orderedSecond = new OverlayFileProvider(
  mapProvider("ordered-base", orderedBaseFiles, true),
  mapProvider("ordered-extension", orderedExtensionFiles, false),
  "ordered",
);
await Promise.all([
  orderedFirst.readFile("sav/ordered.sav"),
  orderedSecond.readFile("sav/ordered.sav"),
]);
const deletedFirst = orderedFirst.deleteFile("sav/ordered.sav");
const writtenSecond = orderedSecond.writeFile("sav/ordered.sav", Uint8Array.of(11));
await Promise.all([deletedFirst, writtenSecond]);
const orderedReload = new OverlayFileProvider(
  mapProvider("ordered-base", orderedBaseFiles, true),
  mapProvider("ordered-extension", orderedExtensionFiles, false),
  "ordered",
);
assert.deepEqual(await orderedReload.readFile("sav/ordered.sav"), Uint8Array.of(11));
const peerBaseFiles = new Map([["sav/live.sav", Uint8Array.of(1)]]);
const peerExtensionFiles = new Map([["sav/live.sav", Uint8Array.of(9)]]);
const peerBase = {
  ...mapProvider("peer-base", peerBaseFiles, true),
  async readFile(path) { return peerBaseFiles.get(path)?.slice() ?? null; },
};
const peerExtension = mapProvider("peer-extension", peerExtensionFiles, false);
const peerFirst = new OverlayFileProvider(peerBase, peerExtension, "peer");
assert.deepEqual(await peerFirst.readFile("SAV/LIVE.SAV"), Uint8Array.of(9));
const peerSecond = new OverlayFileProvider(peerBase, peerExtension, "peer");
await peerSecond.writeFile("sav/live.sav", Uint8Array.of(13));
assert.deepEqual(await peerFirst.readFile("SAV/LIVE.SAV"), Uint8Array.of(13));
const deepPrefix = `${"a/".repeat(70)}parent`;
const deepTarget = `${deepPrefix}/child`;
const deepSibling = `${deepPrefix}al/child`;
const deepBase = mapProvider("deep-base", new Map([
  [deepTarget, Uint8Array.of(8)],
  [deepSibling, Uint8Array.of(9)],
]), true);
const deepExtension = mapProvider("deep-extension", new Map(), false);
const deepFirst = new OverlayFileProvider(deepBase, deepExtension, "deep");
assert.deepEqual(await deepFirst.readFile(deepTarget), Uint8Array.of(8));
const deepSecond = new OverlayFileProvider(deepBase, deepExtension, "deep");
await deepSecond.writeFile(deepPrefix, Uint8Array.of(7));
assert.equal(await deepFirst.readFile(deepTarget), null);
assert.deepEqual(await deepFirst.readFile(deepSibling), Uint8Array.of(9));
const deepReceipts = await deepFirst.captureFileRevision([deepTarget, deepSibling]);
assert.equal(deepReceipts.find(({ path }) => path === deepTarget)?.digest, "missing");
assert.equal(deepReceipts.find(({ path }) => path === deepSibling)?.digest, await digestBytes(Uint8Array.of(9)));

let deepDirectoryReads = 0;
const emptyScopedDirectory = {
  kind: "directory",
  async *entries() { deepDirectoryReads += 1; },
  async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
};
const deepRoot = {
  kind: "directory",
  async getDirectoryHandle(name) {
    if (name === "package") return emptyScopedDirectory;
    throw new DOMException("missing", "NotFoundError");
  },
};
const deepScoped = new ScopedFileProvider(new LocalFileProvider(deepRoot), "package");
const deepOverlay = new OverlayFileProvider(mapProvider("deep-empty", new Map(), true), deepScoped, "deep-scoped");
assert.equal(await deepOverlay.readFile(`${"a/".repeat(7999)}a`), null);
assert.ok(deepDirectoryReads <= 2);

const orphanExtension = {
  ...mapProvider("orphan-extension", new Map(), false),
  async list(path) { return path === "alpha" ? [{ path: "alpha/bravo", directory: false }] : []; },
};
const orphanOverlay = new OverlayFileProvider(
  mapProvider("orphan-base", new Map([["alpha/bravo/target", Uint8Array.of(1)]]), true),
  orphanExtension,
  "orphan",
);
assert.equal(await orphanOverlay.readFile("alpha/bravo/target"), null);
const overlayRaceFiles = new Map([["sav/race.sav", Uint8Array.of(1)]]);
const overlayRaceNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
Object.defineProperty(globalThis, "navigator", { configurable: true, value: {} });
const overlayRaceSource = mapProvider("overlay-race-base", overlayRaceFiles, true);
let delayOverlayDelete = false;
let releaseOverlayDelete;
let overlayDeleteStarted;
const overlayDeleteWaiting = new Promise((resolve) => { overlayDeleteStarted = resolve; });
const overlayDeleteReleased = new Promise((resolve) => { releaseOverlayDelete = resolve; });
const overlayRaceBase = {
  ...overlayRaceSource,
  async deleteFile(path) {
    if (delayOverlayDelete) {
      overlayDeleteStarted();
      await overlayDeleteReleased;
    }
    return overlayRaceSource.deleteFile(path);
  },
};
const overlayRaceExtension = mapProvider(
  "overlay-race-extension",
  new Map([["sav/race.sav", Uint8Array.of(9)]]),
  false,
);
const overlayRaceFirst = new OverlayFileProvider(
  overlayRaceBase,
  overlayRaceExtension,
  "cross-context",
);
await overlayRaceFirst.writeFile("sav/race.sav", Uint8Array.of(1));
const { OverlayFileProvider: CrossContextOverlayFileProvider } = await import(
  `${pathToFileURL(outfile).href}?overlay-cross-context-${Date.now()}`
);
const overlayRaceSecond = new CrossContextOverlayFileProvider(
  overlayRaceSource,
  overlayRaceExtension,
  "cross-context",
);
delayOverlayDelete = true;
const staleOverlayDelete = overlayRaceFirst.deleteFile("sav/race.sav");
await overlayDeleteWaiting;
await assert.rejects(
  overlayRaceSecond.writeFile("sav/race.sav", Uint8Array.of(2)),
  /overlay state transition is in progress/,
);
releaseOverlayDelete();
await staleOverlayDelete;
await overlayRaceSecond.writeFile("sav/race.sav", Uint8Array.of(2));
assert.deepEqual(overlayRaceFiles.get("sav/race.sav"), Uint8Array.of(2));
if (overlayRaceNavigator) Object.defineProperty(globalThis, "navigator", overlayRaceNavigator);
else delete globalThis.navigator;

const atomicNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
Object.defineProperty(globalThis, "navigator", { configurable: true, value: {} });
let atomicData = Uint8Array.of(0);
let atomicWrites = 0;
let releaseAtomicWrite;
let atomicWriteEntered;
const atomicWriteWaiting = new Promise((resolve) => { atomicWriteEntered = resolve; });
const atomicWriteReleased = new Promise((resolve) => { releaseAtomicWrite = resolve; });
const atomicFile = {
  name: "atomic.sav",
  async isSameEntry(other) { return other === atomicFile; },
  async getFile() {
    return {
      size: atomicData.byteLength,
      async arrayBuffer() { return atomicData.slice().buffer; },
    };
  },
  async createWritable() {
    atomicWrites += 1;
    let next = atomicData;
    return {
      async write(value) {
        next = new Uint8Array(value);
        if (next[0] === 1) {
          atomicWriteEntered();
          await atomicWriteReleased;
        }
      },
      async close() { atomicData = next; },
      async abort() {},
    };
  },
};
const atomicRoot = {
  name: "atomic-root",
  async isSameEntry(other) { return other === atomicRoot; },
  async getFileHandle() { return atomicFile; },
};
const atomicFirst = new LocalFileProvider(atomicRoot);
const { LocalFileProvider: CrossContextLocalFileProvider } = await import(
  `${pathToFileURL(outfile).href}?local-atomic-cross-context-${Date.now()}`
);
const atomicSecond = new CrossContextLocalFileProvider(atomicRoot);
const firstAtomicWrite = atomicFirst.writeFileAtomic("atomic.sav", Uint8Array.of(1));
try {
  await withDeadline(Promise.race([
    atomicWriteWaiting,
    firstAtomicWrite.then(() => { throw new Error("first local write did not pause"); }),
  ]), "first local write");
} catch (error) {
  releaseAtomicWrite();
  throw error;
}
const atomicAttempt = watchLocalLockAttempt("atomic.sav");
const secondAtomicWrite = atomicSecond.writeFileAtomic("atomic.sav", Uint8Array.of(2));
try {
  await withDeadline(Promise.race([
    atomicAttempt.observed,
    secondAtomicWrite.then(() => { throw new Error("second local write bypassed the lock"); }),
  ]), "contended local write lock");
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(atomicWrites, 1);
} finally {
  atomicAttempt.stop();
  releaseAtomicWrite();
}
await Promise.all([firstAtomicWrite, secondAtomicWrite]);
assert.deepEqual(atomicData, Uint8Array.of(2));

let deleteRaceData = Uint8Array.of(0);
let deleteRacePresent = true;
let releaseDeleteRaceWrite;
let enterDeleteRaceWrite;
const deleteRaceWriteEntered = new Promise((resolve) => { enterDeleteRaceWrite = resolve; });
const deleteRaceWriteReleased = new Promise((resolve) => { releaseDeleteRaceWrite = resolve; });
const deleteRaceFile = {
  name: "delete-race.sav",
  async isSameEntry(other) { return other === deleteRaceFile; },
  async getFile() {
    if (!deleteRacePresent) throw new DOMException("missing", "NotFoundError");
    return {
      size: deleteRaceData.byteLength,
      async arrayBuffer() { return deleteRaceData.slice().buffer; },
    };
  },
  async createWritable() {
    let next = deleteRaceData;
    return {
      async write(value) {
        next = new Uint8Array(value);
        enterDeleteRaceWrite();
        await deleteRaceWriteReleased;
      },
      async close() {
        deleteRaceData = next;
        deleteRacePresent = true;
      },
      async abort() {},
    };
  },
};
const deleteRaceRoot = {
  name: "delete-race-root",
  async isSameEntry(other) { return other === deleteRaceRoot; },
  async getFileHandle() {
    if (!deleteRacePresent) throw new DOMException("missing", "NotFoundError");
    return deleteRaceFile;
  },
  async removeEntry() { deleteRacePresent = false; },
};
const deleteRaceFirst = new LocalFileProvider(deleteRaceRoot);
const deleteRaceSecond = new CrossContextLocalFileProvider(deleteRaceRoot);
const deleteRaceWrite = deleteRaceFirst.writeFileAtomic("delete-race.sav", Uint8Array.of(1));
try {
  await withDeadline(Promise.race([
    deleteRaceWriteEntered,
    deleteRaceWrite.then(() => { throw new Error("write before local deletion did not pause"); }),
  ]), "write before local deletion");
} catch (error) {
  releaseDeleteRaceWrite();
  throw error;
}
let deleteRaceDone = false;
const deleteAttempt = watchLocalLockAttempt("delete-race.sav");
const deleteRaceDelete = deleteRaceSecond.deleteFile("delete-race.sav").then(() => {
  deleteRaceDone = true;
});
try {
  await withDeadline(Promise.race([
    deleteAttempt.observed,
    deleteRaceDelete.then(() => { throw new Error("local delete bypassed the lock"); }),
  ]), "contended local delete lock");
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(deleteRaceDone, false);
  assert.equal(deleteRacePresent, true);
} finally {
  deleteAttempt.stop();
  releaseDeleteRaceWrite();
}
await Promise.all([deleteRaceWrite, deleteRaceDelete]);
assert.equal(deleteRacePresent, false);
assert.deepEqual(deleteRaceData, Uint8Array.of(1));
if (atomicNavigator) Object.defineProperty(globalThis, "navigator", atomicNavigator);
else delete globalThis.navigator;
const largeData = new Uint8Array(4 * 1024 * 1024);
largeData[0] = 17;
largeData[largeData.length - 1] = 23;
const countedBaseFiles = new Map();
const countedBaseSource = mapProvider("counted-base", countedBaseFiles, true);
let countedBaseReads = 0;
const countedBase = {
  ...countedBaseSource,
  async readFile(path) {
    countedBaseReads += 1;
    return countedBaseSource.readFile(path);
  },
};
const countedOverlay = new OverlayFileProvider(
  countedBase,
  mapProvider("counted-extension", new Map([["sav/large.sav", Uint8Array.of(9)]]), false),
  "counted",
);
await countedOverlay.writeFile("sav/large.sav", largeData);
const originalDigest = crypto.subtle.digest;
let countedDigests = 0;
crypto.subtle.digest = async (...args) => {
  countedDigests += 1;
  return originalDigest.apply(crypto.subtle, args);
};
try {
  countedBaseReads = 0;
  let opens = idbOpenCount;
  const largeRead = await countedOverlay.readFile("sav/large.sav");
  assert.equal(largeRead.length, largeData.length);
  assert.equal(largeRead[0], 17);
  assert.equal(largeRead.at(-1), 23);
  assert.equal(countedBaseReads, 1);
  assert.equal(countedDigests, 0);
  assert.equal(idbOpenCount - opens, 1);

  countedBaseReads = 0;
  opens = idbOpenCount;
  assert.deepEqual(await countedOverlay.list("sav"), [
    { path: "sav/large.sav", directory: false },
  ]);
  assert.equal(countedBaseReads, 0);
  assert.equal(countedDigests, 0);
  assert.equal(idbOpenCount - opens, 1);
} finally {
  crypto.subtle.digest = originalDigest;
}
const mixedBaseFiles = new Map([["SAV/Mixed.SAV", Uint8Array.of(1)]]);
const mixedExtensionFiles = new Map([["SAV/Mixed.SAV", Uint8Array.of(9)]]);
const mixedShadow = new OverlayFileProvider(
  mapProvider("mixed-base", mixedBaseFiles, true),
  mapProvider("mixed-extension", mixedExtensionFiles, false),
  "mixed",
);
await mixedShadow.deleteFile("SAV/Mixed.SAV");
mixedBaseFiles.set("SAV/Mixed.SAV", Uint8Array.of(12));
assert.deepEqual(await mixedShadow.readFile("sav/mixed.sav"), Uint8Array.of(12));
const failedShadow = new OverlayFileProvider(
  mapProvider("failing-base", new Map(), false),
  mapProvider("failing-extension", new Map([["sav/slot.sav", Uint8Array.of(9)]]), false),
  "failing",
);
await assert.rejects(
  failedShadow.writeFile("sav/slot.sav", Uint8Array.of(1)),
  /read-only/,
);
assert.deepEqual(await failedShadow.readFile("sav/slot.sav"), Uint8Array.of(9));

const treeProvider = (identity, entries, files, writable = false, writeListing = writable) => ({
  kind: writable ? "local" : "http",
  identity,
  writable,
  capabilities: { list: true, read: true, write: writable, delete: writable },
  async list(path) { return entries.get(path) ?? []; },
  ...(writeListing ? { listForWrite: async (path) => entries.get(path) ?? [] } : {}),
  async readFile(path) { return files.get(path)?.slice() ?? null; },
  async writeFile(path, data) {
    if (!writable) throw new Error("read-only");
    files.set(path, data.slice());
  },
  async writeFileIfMissing(path, data) {
    if (!writable) throw new Error("read-only");
    if (files.has(path)) return false;
    files.set(path, data.slice());
    return true;
  },
  async deleteFile(path) {
    if (!writable) throw new Error("read-only");
    files.delete(path);
  },
});
const priorityTree = (identity, files, writable = false) => ({
  kind: writable ? "local" : "http",
  identity,
  writable,
  capabilities: { list: true, read: true, write: writable, delete: writable },
  async list(path) {
    const prefix = path ? `${path}/` : "";
    const entries = new Map();
    for (const name of files.keys()) {
      if (!name.startsWith(prefix)) continue;
      const [part, ...rest] = name.slice(prefix.length).split("/");
      const entryPath = `${prefix}${part}`;
      entries.set(entryPath, { path: entryPath, directory: rest.length > 0 });
    }
    return [...entries.values()];
  },
  async readFile(path) { return files.get(path)?.slice() ?? null; },
  async writeFile(path, data) { if (!writable) throw new Error("read-only"); files.set(path, data.slice()); },
  async deleteFile(path) { if (!writable) throw new Error("read-only"); files.delete(path); },
});
const priorityBaseFiles = new Map([
  ["resources/shared.txt", Uint8Array.of(1)],
  ["resources/base-dir/base.txt", Uint8Array.of(2)],
  ["resources/base-file", Uint8Array.of(3)],
]);
const priorityLowerFiles = new Map([
  ["resources/shared.txt", Uint8Array.of(9)],
  ["resources/lower.txt", Uint8Array.of(8)],
  ["resources/base-dir", Uint8Array.of(7)],
  ["resources/base-file/lower.txt", Uint8Array.of(6)],
]);
const priorityBase = priorityTree("priority-base", priorityBaseFiles, true);
const priorityLower = priorityTree("priority-lower", priorityLowerFiles);
const priorityFallback = new OverlayFileProvider(priorityBase, priorityLower, "priority-lower", true);
assert.deepEqual(await priorityFallback.readFile("resources/shared.txt"), Uint8Array.of(1));
assert.deepEqual(await priorityFallback.readFile("resources/lower.txt"), Uint8Array.of(8));
assert.deepEqual(await priorityFallback.readFile("resources/base-file"), Uint8Array.of(3));
assert.equal(await priorityFallback.readFile("resources/base-file/lower.txt"), null);
assert.equal(await priorityFallback.readFile("resources/base-dir"), null);
assert.deepEqual(await priorityFallback.list("resources/base-dir"), [{ path: "resources/base-dir/base.txt", directory: false }]);
assert.deepEqual(await priorityFallback.list("resources/base-file"), []);
await priorityFallback.writeFile("resources/shared.txt", Uint8Array.of(4));
assert.deepEqual(priorityBaseFiles.get("resources/shared.txt"), Uint8Array.of(4));
await priorityFallback.deleteFile("resources/shared.txt");
assert.equal(await priorityFallback.readFile("resources/shared.txt"), null);
assert.equal(priorityLowerFiles.has("resources/shared.txt"), true);
const priorityCaseFiles = new Map([["Resources/Lower.TXT", Uint8Array.of(11)]]);
const priorityCase = new OverlayFileProvider(priorityBase, priorityTree("priority-case", priorityCaseFiles), "priority-case", true);
assert.deepEqual(await priorityCase.readFile("resources/lower.txt"), Uint8Array.of(11));
assert.ok((await priorityCase.list("resources")).some((entry) => entry.path === "resources/Lower.TXT"));
const priorityHighLower = priorityTree("priority-high-lower", new Map([["resources/middle.txt", Uint8Array.of(5)]]));
const priorityLowLower = priorityTree("priority-low-lower", new Map([
  ["resources/middle.txt", Uint8Array.of(10)],
  ["resources/last.txt", Uint8Array.of(11)],
]));
const priorityChain = new OverlayFileProvider(
  new OverlayFileProvider(priorityBase, priorityHighLower, "priority-high-lower", true),
  priorityLowLower,
  "priority-low-lower",
  true,
);
assert.deepEqual(await priorityChain.readFile("resources/middle.txt"), Uint8Array.of(5));
assert.deepEqual(await priorityChain.readFile("resources/last.txt"), Uint8Array.of(11));
let listingCount = 0;
const countedPriorityTree = (identity, files, writable = false) => {
  const provider = priorityTree(identity, files, writable);
  return {
    ...provider,
    async list(path) {
      listingCount += 1;
      return provider.list(path);
    },
  };
};
const cachedBaseFiles = new Map([["resources/nested/value.txt", Uint8Array.of(1)]]);
const cachedFallbackFiles = new Map([["resources/nested/value.txt", Uint8Array.of(3)]]);
let cachedChain = countedPriorityTree("cached-priority-base", cachedBaseFiles, true);
for (let index = 0; index < 6; index += 1) {
  cachedChain = new OverlayFileProvider(
    cachedChain,
    countedPriorityTree(`cached-priority-${index}`, index === 0 ? cachedFallbackFiles : new Map()),
    `cached-priority-${index}`,
    true,
  );
}
assert.deepEqual(await cachedChain.readFile("resources/nested/value.txt"), Uint8Array.of(1));
assert.ok(listingCount <= 15, `negative priority read enumerated ${listingCount} directories`);
cachedBaseFiles.set("resources/nested/value.txt", Uint8Array.of(2));
listingCount = 0;
assert.deepEqual(await cachedChain.readFile("resources/nested/value.txt"), Uint8Array.of(2));
assert.ok(listingCount <= 15, `second negative priority read enumerated ${listingCount} directories`);
cachedBaseFiles.delete("resources/nested/value.txt");
assert.deepEqual(await cachedChain.readFile("resources/nested/value.txt"), Uint8Array.of(3));
assert.deepEqual(await cachedChain.list("resources/nested"), [{ path: "resources/nested/value.txt", directory: false }]);
let mixedChain = cachedChain;
for (let index = 0; index < 4; index += 1) {
  mixedChain = new OverlayFileProvider(
    mixedChain,
    countedPriorityTree(`cached-upper-${index}`, new Map()),
    `cached-upper-${index}`,
  );
}
listingCount = 0;
assert.deepEqual(await mixedChain.list("resources/nested"), [{ path: "resources/nested/value.txt", directory: false }]);
assert.ok(listingCount <= 60, `mixed priority listing enumerated ${listingCount} directories`);
cachedFallbackFiles.set("resources/nested/new.txt", Uint8Array.of(4));
assert.deepEqual(
  (await mixedChain.list("resources/nested")).map(({ path }) => path).sort(),
  ["resources/nested/new.txt", "resources/nested/value.txt"],
);
const priorityUpper = new OverlayFileProvider(priorityChain, priorityTree("priority-upper", new Map([["resources/middle.txt", Uint8Array.of(12)]])), "priority-upper");
assert.deepEqual(await priorityUpper.readFile("resources/middle.txt"), Uint8Array.of(12));
await priorityUpper.writeFile("resources/middle.txt", Uint8Array.of(13));
assert.deepEqual(priorityBaseFiles.get("resources/middle.txt"), Uint8Array.of(13));
assert.deepEqual(await priorityUpper.readFile("resources/middle.txt"), Uint8Array.of(13));
await priorityUpper.deleteFile("resources/middle.txt");
assert.equal(await priorityUpper.readFile("resources/middle.txt"), null);
const writePathBase = new ScopedFileProvider(
  treeProvider("write-path-base", new Map([
    ["projects/one", [{ path: "projects/one/SAV", directory: true }]],
    ["projects/one/SAV", [{ path: "projects/one/SAV/existing.sav", directory: false }]],
  ]), new Map([["projects/one/SAV/existing.sav", Uint8Array.of(1)]]), true),
  "projects/one",
);
const writePathExtension = new ScopedFileProvider(
  treeProvider("write-path-extension", new Map([
    ["projects/one", [{ path: "projects/one/sav", directory: true }]],
    ["projects/one/sav", [{ path: "projects/one/sav/unrelated.sav", directory: false }]],
  ]), new Map([["projects/one/sav/unrelated.sav", Uint8Array.of(9)]])),
  "projects/one",
);
const writePathOverlay = new OverlayFileProvider(writePathBase, writePathExtension, "write-path");
assert.equal(
  await resolveProviderPathForWrite(writePathOverlay, "sav/brera_quick.brq"),
  "SAV/brera_quick.brq",
);
const collision = new OverlayFileProvider(
  treeProvider("collision-base", new Map([
    ["", [{ path: "resources", directory: true }]],
    ["resources", [{ path: "resources/item", directory: true }]],
    ["resources/item", [{ path: "resources/item/base.png", directory: false }]],
    ["data", []],
  ]), new Map([["resources/item/base.png", Uint8Array.of(1)]])),
  treeProvider("collision-overlay", new Map([
    ["", [
      { path: "resources", directory: true },
      { path: "data", directory: true },
    ]],
    ["resources", [{ path: "resources/item", directory: false }]],
    ["data", [{ path: "data/extension.csv", directory: false }]],
  ]), new Map([
    ["resources/item", Uint8Array.of(2)],
    ["data/extension.csv", Uint8Array.of(3)],
  ])),
  "collision",
);
assert.deepEqual(await collision.list(""), [
  { path: "data", directory: true },
  { path: "resources", directory: true },
]);
assert.deepEqual(await collision.readFile("resources/item"), Uint8Array.of(2));
assert.equal(await collision.readFile("resources/item/base.png"), null);
assert.deepEqual(await collision.list("resources/item"), []);
assert.equal(await collision.readFile("data"), null);
assert.deepEqual(await collision.list("data"), [{ path: "data/extension.csv", directory: false }]);

const persistentRoot = (name, key) => ({
  name,
  key,
  async isSameEntry(other) { return other?.key === key; },
});
const stableIdentityRoot = persistentRoot("identity-transient", "identity-transient");
const stableIdentity = await persistentProviderIdentity(new LocalFileProvider(stableIdentityRoot).identity);
const identityRecords = idbStores.get("brera-local-identities").get("directories");
const identityRecordCount = identityRecords.size;
let rejectIdentityComparison = true;
const transientIdentityRoot = {
  name: "identity-transient",
  key: "identity-transient",
  async isSameEntry(other) {
    if (rejectIdentityComparison) {
      rejectIdentityComparison = false;
      throw new DOMException("temporarily unavailable", "InvalidStateError");
    }
    return other?.key === this.key;
  },
};
const transientIdentityProvider = new LocalFileProvider(transientIdentityRoot);
await assert.rejects(
  persistentProviderIdentity(transientIdentityProvider.identity),
  /durable local identity storage is unavailable/,
);
assert.equal(
  await persistentProviderIdentity(transientIdentityProvider.identity),
  stableIdentity,
);
assert.equal(identityRecords.size, identityRecordCount);
const fallbackNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
const identityLockRequests = [];
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  value: { locks: { async request(name, options, operation) {
    identityLockRequests.push([name, options.mode]);
    return operation();
  } } },
});
try {
  const fallbackProvider = new LocalFileProvider(persistentRoot("identity-lock-fallback", "identity-lock-fallback"));
  idbFailNextNames.add("brera-local-locks");
  const fallbackIdentity = await persistentProviderIdentity(fallbackProvider.identity);
  assert.match(fallbackIdentity, /^local:/);
  assert.deepEqual(identityLockRequests, [
    ["brera-local-identity", "exclusive"],
    ["brera-local-physical-gate", "exclusive"],
  ]);
  assert.equal(await persistentProviderIdentity(fallbackProvider.identity), fallbackIdentity);
  identityLockRequests.length = 0;
  const failingProvider = new LocalFileProvider({
    name: "identity-comparison-failure",
    async isSameEntry() { throw new Error("comparison failed"); },
  });
  await assert.rejects(persistentProviderIdentity(failingProvider.identity), /durable local identity storage is unavailable/);
  assert.deepEqual(identityLockRequests, [["brera-local-identity", "exclusive"]]);
} finally {
  if (fallbackNavigator) Object.defineProperty(globalThis, "navigator", fallbackNavigator);
  else delete globalThis.navigator;
}
const persistentBaseFiles = new Map([["sav/slot.sav", Uint8Array.of(1)]]);
const persistentExtensionFiles = new Map([["sav/slot.sav", Uint8Array.of(9)]]);
const firstPersistentBase = new LocalFileProvider(persistentRoot("project", "overlay-project"));
const firstPersistentExtension = new LocalFileProvider(persistentRoot("extension", "overlay-extension"));
const persistentShadow = new OverlayFileProvider(
  mapProvider(firstPersistentBase.identity, persistentBaseFiles, true),
  mapProvider(firstPersistentExtension.identity, persistentExtensionFiles, false),
  "persistent-shadow",
);
await persistentShadow.writeFile("sav/slot.sav", Uint8Array.of(4));
const reloadedPersistentBase = new LocalFileProvider(persistentRoot("project", "overlay-project"));
const reloadedPersistentExtension = new LocalFileProvider(persistentRoot("extension", "overlay-extension"));
const reloadedPersistentShadow = new OverlayFileProvider(
  mapProvider(reloadedPersistentBase.identity, persistentBaseFiles, true),
  mapProvider(reloadedPersistentExtension.identity, persistentExtensionFiles, false),
  "persistent-shadow",
);
assert.deepEqual(await reloadedPersistentShadow.readFile("sav/slot.sav"), Uint8Array.of(4));

const scopedLocalBaseFiles = new Map([
  ["sav/written.sav", Uint8Array.of(1)],
  ["sav/deleted.sav", Uint8Array.of(2)],
]);
const scopedLocalExtensionFiles = new Map([
  ["sav/written.sav", Uint8Array.of(9)],
  ["sav/deleted.sav", Uint8Array.of(8)],
]);
const firstScopedLocalBase = new ScopedFileProvider(
  new LocalFileProvider(persistentRoot("collection-project", "collection-project")),
  "collections/alpha",
);
const firstScopedLocalExtension = new ScopedFileProvider(
  new LocalFileProvider(persistentRoot("collection-extension", "collection-extension")),
  "collections/alpha",
);
const scopedLocalShadow = new OverlayFileProvider(
  mapProvider(firstScopedLocalBase.identity, scopedLocalBaseFiles, true),
  mapProvider(firstScopedLocalExtension.identity, scopedLocalExtensionFiles, false),
  "collection-shadow",
);
await scopedLocalShadow.writeFile("sav/written.sav", Uint8Array.of(4));
await scopedLocalShadow.deleteFile("sav/deleted.sav");
const reloadedScopedLocalBase = new ScopedFileProvider(
  new LocalFileProvider(persistentRoot("collection-project", "collection-project")),
  "collections/alpha",
);
const reloadedScopedLocalExtension = new ScopedFileProvider(
  new LocalFileProvider(persistentRoot("collection-extension", "collection-extension")),
  "collections/alpha",
);
assert.equal(
  await persistentProviderIdentity(firstScopedLocalBase.identity),
  await persistentProviderIdentity(reloadedScopedLocalBase.identity),
);
assert.equal(
  await providerPhysicalLockIdentity(firstScopedLocalBase.physicalWriteIdentity),
  await providerPhysicalLockIdentity(reloadedScopedLocalBase.physicalWriteIdentity),
);
assert.match(
  await providerPhysicalLockIdentity(firstScopedLocalBase.physicalWriteIdentity),
  /\0collections\/alpha$/,
);
const reloadedScopedLocalShadow = new OverlayFileProvider(
  mapProvider(reloadedScopedLocalBase.identity, scopedLocalBaseFiles, true),
  mapProvider(reloadedScopedLocalExtension.identity, scopedLocalExtensionFiles, false),
  "collection-shadow",
);
assert.deepEqual(await reloadedScopedLocalShadow.readFile("sav/written.sav"), Uint8Array.of(4));
assert.equal(await reloadedScopedLocalShadow.readFile("sav/deleted.sav"), null);

const overlayStateStore = idbStores.get("brera-overlay-states").get("entries");
const validOverlayState = [...overlayStateStore.values()].find((entry) => entry.path === "resources/item.dat");
const capacityBaseFiles = new Map();
const capacityOverlayFiles = new Map();
const capacityShadow = new OverlayFileProvider(
  mapProvider("capacity-base", capacityBaseFiles, true),
  mapProvider("capacity-overlay", capacityOverlayFiles, false),
  "capacity",
);
await capacityShadow.writeFile("sav/first.sav", Uint8Array.of(1));
const capacityState = [...overlayStateStore.values()].find((entry) => entry.path === "sav/first.sav");
assert.ok(capacityState);
for (let index = 0; index < 4095; index += 1) {
  const path = `sav/fill-${index}.sav`;
  overlayStateStore.set(`${capacityState.scope}\0${path}`, {
    ...capacityState,
    key: `${capacityState.scope}\0${path}`,
    pathKey: path,
    path,
  });
}
await assert.rejects(
  capacityShadow.writeFile("sav/overflow.sav", Uint8Array.of(2)),
  /overlay state exceeds/,
);
assert.equal(capacityBaseFiles.has("sav/overflow.sav"), false);
const overlayDigest = async (data) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", data))]
  .map((value) => value.toString(16).padStart(2, "0"))
  .join("");

const convergencePath = "sav/convergence.sav";
const convergenceFiles = new Map([[convergencePath, Uint8Array.of(4)]]);
const convergenceBase = mapProvider("convergence-base", convergenceFiles, true);
const convergenceExtension = mapProvider("convergence-extension", new Map(), false);
const convergenceSeed = new OverlayFileProvider(convergenceBase, convergenceExtension, "convergence");
await convergenceSeed.writeFile(convergencePath, Uint8Array.of(4));
const convergenceState = [...overlayStateStore.values()].find((entry) => entry.path === convergencePath);
assert.ok(convergenceState);
overlayStateStore.set(convergenceState.key, {
  ...convergenceState,
  state: "reserved",
  reservation: crypto.randomUUID(),
  updatedAt: 0,
  transitionState: "written",
  beforeDigest: await overlayDigest(Uint8Array.of(3)),
  afterDigest: await overlayDigest(Uint8Array.of(4)),
});
const convergenceFirst = new OverlayFileProvider(
  mapProvider("convergence-base", convergenceFiles, true),
  convergenceExtension,
  "convergence",
);
const convergenceSecond = new OverlayFileProvider(
  mapProvider("convergence-base", convergenceFiles, true),
  convergenceExtension,
  "convergence",
);
assert.deepEqual(
  await Promise.all([
    convergenceFirst.readFile(convergencePath),
    convergenceSecond.readFile(convergencePath),
  ]),
  [Uint8Array.of(4), Uint8Array.of(4)],
);

overlayStateStore.set(convergenceState.key, {
  ...convergenceState,
  state: "reserved",
  reservation: crypto.randomUUID(),
  updatedAt: Date.now(),
  transitionState: "written",
  beforeDigest: await overlayDigest(Uint8Array.of(3)),
  afterDigest: await overlayDigest(Uint8Array.of(4)),
});
const busyProvider = new CrossContextOverlayFileProvider(
  mapProvider("convergence-base", convergenceFiles, true),
  convergenceExtension,
  "convergence",
);
await assert.rejects(busyProvider.readFile(convergencePath), /in progress/);
overlayStateStore.set(convergenceState.key, {
  ...convergenceState,
  state: "written",
  updatedAt: Date.now(),
});
assert.deepEqual(await busyProvider.readFile(convergencePath), Uint8Array.of(4));

const malformedPath = "sav/malformed-reservation.sav";
const malformedKey = `${convergenceState.scope}\0${malformedPath}`;
overlayStateStore.set(malformedKey, {
  key: malformedKey,
  scope: convergenceState.scope,
  pathKey: malformedPath,
  path: malformedPath,
  state: "reserved",
  reservation: "",
  updatedAt: Number.NaN,
});
const malformedStateProvider = new OverlayFileProvider(
  mapProvider("convergence-base", convergenceFiles, true),
  convergenceExtension,
  "convergence",
);
assert.deepEqual(await malformedStateProvider.readFile("sav/absent.sav"), null);
assert.equal(overlayStateStore.has(malformedKey), false);

capacityBaseFiles.set("sav/crash-write.sav", Uint8Array.of(4));
capacityOverlayFiles.set("sav/crash-write.sav", Uint8Array.of(9));
capacityOverlayFiles.set("sav/crash-delete.sav", Uint8Array.of(8));
capacityOverlayFiles.set("sav/crash-before-write.sav", Uint8Array.of(7));
for (const [path, transitionState, before, after] of [
  ["sav/crash-write.sav", "written", null, Uint8Array.of(4)],
  ["sav/crash-delete.sav", "deleted", Uint8Array.of(2), null],
  ["sav/crash-before-write.sav", "written", null, Uint8Array.of(5)],
]) {
  const key = `${capacityState.scope}\0${path}`;
  overlayStateStore.set(key, {
    key,
    scope: capacityState.scope,
    pathKey: path,
    path,
    state: "reserved",
    reservation: crypto.randomUUID(),
    updatedAt: 0,
    transitionState,
    beforeDigest: before ? await overlayDigest(before) : null,
    afterDigest: after ? await overlayDigest(after) : null,
  });
}
const { OverlayFileProvider: RecoveredOverlayFileProvider } = await import(
  `${pathToFileURL(outfile).href}?overlay-recovery=${Date.now()}`,
);
const recoveredShadow = new RecoveredOverlayFileProvider(
  mapProvider("capacity-base", capacityBaseFiles, true),
  mapProvider("capacity-overlay", capacityOverlayFiles, false),
  "capacity",
);
assert.deepEqual(await recoveredShadow.readFile("sav/crash-write.sav"), Uint8Array.of(4));
assert.equal(await recoveredShadow.readFile("sav/crash-delete.sav"), null);
assert.deepEqual(await recoveredShadow.readFile("sav/crash-before-write.sav"), Uint8Array.of(7));
assert.deepEqual(await recoveredShadow.readFile("sav/crash-before-write.sav"), Uint8Array.of(7));
assert.equal(overlayStateStore.get(`${capacityState.scope}\0sav/crash-write.sav`).state, "written");
assert.equal(overlayStateStore.get(`${capacityState.scope}\0sav/crash-delete.sav`).state, "deleted");
assert.equal(overlayStateStore.has(`${capacityState.scope}\0sav/crash-before-write.sav`), false);
overlayStateStore.set("invalid-overlay-state", {
  key: "invalid-overlay-state",
  scope: validOverlayState.scope,
  path: "../invalid",
  state: "written",
});
const { OverlayFileProvider: FreshOverlayFileProvider } = await import(
  `${pathToFileURL(outfile).href}?overlay-state=${Date.now()}`
);
const malformedStateShadow = new FreshOverlayFileProvider(
  mapProvider("shadow-base", overlayBaseFiles, true),
  mapProvider("shadow-extension", overlayExtensionFiles, false),
  "shadow",
);
assert.deepEqual(await malformedStateShadow.readFile("resources/item.dat"), Uint8Array.of(7));

idbBlockedNames.add("brera-overlay-states");
try {
  const { OverlayFileProvider: BlockedOverlayFileProvider } = await import(
    `${pathToFileURL(outfile).href}?overlay-blocked=${Date.now()}`
  );
  const blockedStateShadow = new BlockedOverlayFileProvider(
    mapProvider("blocked-base", new Map(), true),
    mapProvider("blocked-extension", new Map([["resources/item.dat", Uint8Array.of(18)]]), false),
    "blocked",
  );
  await assert.rejects(
    Promise.race([
      blockedStateShadow.readFile("resources/item.dat"),
      new Promise((_resolve, reject) => setTimeout(() => reject(new Error("blocked IDB open hung")), 250)),
    ]),
    /overlay state database is blocked/,
  );
  const blockedBaseFiles = new Map([["resources/item.dat", Uint8Array.of(1)]]);
  const blockedWriteShadow = new BlockedOverlayFileProvider(
    mapProvider("blocked-write-base", blockedBaseFiles, true),
    mapProvider("blocked-write-extension", new Map([[
      "resources/item.dat",
      Uint8Array.of(18),
    ]]), false),
    "blocked-write",
  );
  await assert.rejects(
    blockedWriteShadow.writeFile("resources/item.dat", Uint8Array.of(2)),
    /overlay state database is blocked/,
  );
  assert.deepEqual(blockedBaseFiles.get("resources/item.dat"), Uint8Array.of(1));
} finally {
  idbBlockedNames.delete("brera-overlay-states");
}

const noIndexedDb = globalThis.indexedDB;
globalThis.indexedDB = undefined;
try {
  const noIndexedDbFiles = new Map();
  const noIndexedDbShadow = new OverlayFileProvider(
    mapProvider("no-indexeddb-base", noIndexedDbFiles, true),
    mapProvider("no-indexeddb-extension", new Map([["sav/slot.sav", Uint8Array.of(9)]]), false),
    "no-indexeddb",
  );
  await noIndexedDbShadow.writeFile("sav/slot.sav", Uint8Array.of(3));
  assert.deepEqual(await noIndexedDbShadow.readFile("sav/slot.sav"), Uint8Array.of(3));
  await noIndexedDbShadow.deleteFile("sav/slot.sav");
  assert.equal(await noIndexedDbShadow.readFile("sav/slot.sav"), null);
} finally {
  globalThis.indexedDB = noIndexedDb;
}

const overlayLockNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
Object.defineProperty(globalThis, "navigator", { configurable: true, value: {} });
const overlayLockIndexedDb = globalThis.indexedDB;
globalThis.indexedDB = undefined;
try {
  let releaseOverlayRead;
  let enterOverlayRead;
  const overlayReadEntered = new Promise((resolve) => { enterOverlayRead = resolve; });
  const overlayReadReleased = new Promise((resolve) => { releaseOverlayRead = resolve; });
  let overlayReadCount = 0;
  let stallNextOverlayRead = false;
  let releaseStalledOverlayRead;
  let enterStalledOverlayRead;
  const stalledOverlayReadEntered = new Promise((resolve) => { enterStalledOverlayRead = resolve; });
  const stalledOverlayReadReleased = new Promise((resolve) => { releaseStalledOverlayRead = resolve; });
  const lockBase = mapProvider("overlay-lock-base", new Map(), true);
  const lockExtension = {
    ...mapProvider("overlay-lock-extension", new Map([["resources/item.dat", Uint8Array.of(7)]]), false),
    async readFile() {
      overlayReadCount += 1;
      if (stallNextOverlayRead) {
        stallNextOverlayRead = false;
        enterStalledOverlayRead();
        await stalledOverlayReadReleased;
        return Uint8Array.of(9);
      }
      enterOverlayRead();
      await overlayReadReleased;
      return Uint8Array.of(7);
    },
  };
  const activeOverlay = new OverlayFileProvider(lockBase, lockExtension, "cancel-lock");
  const queuedOverlay = new OverlayFileProvider(lockBase, lockExtension, "cancel-lock");
  const activeRead = activeOverlay.readFile("resources/item.dat");
  await overlayReadEntered;
  const queuedAbort = new AbortController();
  const queuedRead = queuedOverlay.readFile("resources/item.dat", queuedAbort.signal);
  await new Promise((resolve) => setTimeout(resolve, 0));
  queuedAbort.abort(new DOMException("aborted", "AbortError"));
  await assert.rejects(
    Promise.race([
      queuedRead,
      new Promise((_resolve, reject) => setTimeout(() => reject(new Error("queued overlay read hung")), 250)),
    ]),
    (error) => error?.name === "AbortError",
  );
  const thirdRead = queuedOverlay.readFile("resources/item.dat");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(overlayReadCount, 1, "a canceled waiter must not release the active lock");
  releaseOverlayRead();
  assert.deepEqual(await activeRead, Uint8Array.of(7));
  assert.deepEqual(await thirdRead, Uint8Array.of(7));
  stallNextOverlayRead = true;
  const stalledAbort = new AbortController();
  const stalledRead = queuedOverlay.readFile("resources/item.dat", stalledAbort.signal);
  await stalledOverlayReadEntered;
  stalledAbort.abort(new DOMException("aborted", "AbortError"));
  await assert.rejects(
    Promise.race([
      stalledRead,
      new Promise((_resolve, reject) => setTimeout(() => reject(new Error("active overlay read hung")), 250)),
    ]),
    (error) => error?.name === "AbortError",
  );
  const replacementRead = queuedOverlay.readFile("resources/item.dat");
  assert.deepEqual(await replacementRead, Uint8Array.of(7));
  assert.equal(overlayReadCount, 4);
  releaseStalledOverlayRead();
} finally {
  globalThis.indexedDB = overlayLockIndexedDb;
  if (overlayLockNavigator) Object.defineProperty(globalThis, "navigator", overlayLockNavigator);
  else delete globalThis.navigator;
}

const lateCommitBaseFiles = new Map([["resources/item.dat", Uint8Array.of(1)]]);
const lateCommitShadow = new OverlayFileProvider(
  mapProvider("late-commit-base", lateCommitBaseFiles, true),
  mapProvider("late-commit-extension", new Map([["resources/item.dat", Uint8Array.of(18)]]), false),
  "late-commit",
);
await lateCommitShadow.readFile("resources/item.dat");
idbFailNextNames.add("brera-overlay-states");
await assert.rejects(
  lateCommitShadow.writeFile("resources/item.dat", Uint8Array.of(2)),
  /overlay state/,
);
assert.deepEqual(lateCommitBaseFiles.get("resources/item.dat"), Uint8Array.of(1));

const transitionBaseFiles = new Map([
  ["resources/ambiguous.dat", Uint8Array.of(1)],
  ["resources/precommit.dat", Uint8Array.of(1)],
  ["resources/delete-after.dat", Uint8Array.of(1)],
  ["resources/delete-before.dat", Uint8Array.of(1)],
  ["resources/cas-false.dat", Uint8Array.of(1)],
]);

{
  const baseFiles = new Map([["equal.dat", Uint8Array.of(1)]]);
  const extensionFiles = new Map([["equal.dat", Uint8Array.of(9)], ["missing.dat", Uint8Array.of(8)]]);
  const inner = mapProvider("equal-failure-base", baseFiles, true);
  const base = {
    ...inner,
    async writeFile() { throw new Error("write failed before commit"); },
    async deleteFile() { throw new Error("delete failed before commit"); },
  };
  const extension = mapProvider("equal-failure-extension", extensionFiles, false);
  const overlay = new OverlayFileProvider(base, extension, "equal-failure");
  await assert.rejects(overlay.writeFile("equal.dat", Uint8Array.of(1)), /write failed before commit/);
  assert.deepEqual(await overlay.readFile("equal.dat"), Uint8Array.of(9));
  await assert.rejects(overlay.deleteFile("missing.dat"), /delete failed before commit/);
  assert.deepEqual(await overlay.readFile("missing.dat"), Uint8Array.of(8));
  const reloaded = new OverlayFileProvider(base, extension, "equal-failure");
  assert.deepEqual(await reloaded.readFile("equal.dat"), Uint8Array.of(9));
  assert.deepEqual(await reloaded.readFile("missing.dat"), Uint8Array.of(8));
}
const transitionExtensionFiles = new Map([
  ["resources/ambiguous.dat", Uint8Array.of(9)],
  ["resources/precommit.dat", Uint8Array.of(8)],
  ["resources/delete-after.dat", Uint8Array.of(7)],
  ["resources/delete-before.dat", Uint8Array.of(6)],
  ["resources/cas-false.dat", Uint8Array.of(5)],
]);
const transitionBaseSource = mapProvider("transition-base", transitionBaseFiles, true);
let transitionWriteMode = "after";
let failTransitionRelease = false;
let transitionDeleteMode = "after";
const transitionBase = {
  ...transitionBaseSource,
  async writeFileIfUnchanged(path, data, expected) {
    if (transitionWriteMode === "false") {
      if (failTransitionRelease) {
        failTransitionRelease = false;
        idbFailNextPut = true;
      }
      return false;
    }
    if (transitionWriteMode === "before") throw new Error("write failed before commit");
    const written = await transitionBaseSource.writeFileIfUnchanged(path, data, expected);
    if (written && transitionWriteMode === "after") throw new Error("write response lost after commit");
    return written;
  },
  async deleteFileIfUnchanged(path, expected) {
    const current = transitionBaseFiles.get(path);
    if (!current || current.length !== expected.length || !current.every((value, index) => value === expected[index])) return false;
    if (transitionDeleteMode === "before") throw new Error("delete failed before commit");
    transitionBaseFiles.delete(path);
    if (transitionDeleteMode === "after") throw new Error("delete response lost after commit");
    return true;
  },
};
const transitionExtension = mapProvider("transition-extension", transitionExtensionFiles, false);
const transitionShadow = new OverlayFileProvider(transitionBase, transitionExtension, "transition");
await assert.rejects(
  transitionShadow.writeFileIfUnchanged(
    "resources/ambiguous.dat",
    Uint8Array.of(2),
    Uint8Array.of(1),
  ),
  /write response lost after commit/,
);
assert.deepEqual(await transitionShadow.readFile("resources/ambiguous.dat"), Uint8Array.of(2));
const transitionReload = new OverlayFileProvider(transitionBase, transitionExtension, "transition");
assert.deepEqual(await transitionReload.readFile("resources/ambiguous.dat"), Uint8Array.of(2));

transitionWriteMode = "before";
await assert.rejects(
  transitionShadow.writeFileIfUnchanged(
    "resources/precommit.dat",
    Uint8Array.of(2),
    Uint8Array.of(1),
  ),
  /write failed before commit/,
);
assert.deepEqual(await transitionShadow.readFile("resources/precommit.dat"), Uint8Array.of(8));
transitionWriteMode = "false";
assert.equal(
  await transitionShadow.writeFileIfUnchanged(
    "resources/cas-false.dat",
    Uint8Array.of(2),
    Uint8Array.of(0),
  ),
  false,
);
assert.deepEqual(await transitionShadow.readFile("resources/cas-false.dat"), Uint8Array.of(5));
await transitionShadow.writeFile("resources/cas-false.dat", Uint8Array.of(3));
transitionWriteMode = "false";
failTransitionRelease = true;
await assert.rejects(
  transitionShadow.writeFileIfUnchanged(
    "resources/cas-false.dat",
    Uint8Array.of(4),
    Uint8Array.of(3),
  ),
  /IndexedDB write failed/,
);
transitionWriteMode = "success";
assert.equal(
  await transitionShadow.writeFileIfUnchanged(
    "resources/cas-false.dat",
    Uint8Array.of(4),
    Uint8Array.of(3),
  ),
  true,
);
assert.deepEqual(await transitionShadow.readFile("resources/cas-false.dat"), Uint8Array.of(4));

transitionDeleteMode = "after";
await assert.rejects(
  transitionShadow.deleteFileIfUnchanged("resources/delete-after.dat", Uint8Array.of(1)),
  /delete response lost after commit/,
);
assert.equal(await transitionShadow.readFile("resources/delete-after.dat"), null);
transitionDeleteMode = "before";
await assert.rejects(
  transitionShadow.deleteFileIfUnchanged("resources/delete-before.dat", Uint8Array.of(1)),
  /delete failed before commit/,
);
assert.deepEqual(await transitionShadow.readFile("resources/delete-before.dat"), Uint8Array.of(6));
const transitionReloadFinal = new OverlayFileProvider(transitionBase, transitionExtension, "transition");
assert.equal(await transitionReloadFinal.readFile("resources/delete-after.dat"), null);
assert.deepEqual(await transitionReloadFinal.readFile("resources/delete-before.dat"), Uint8Array.of(6));

{
  const previousIndexedDb = globalThis.indexedDB;
  globalThis.indexedDB = undefined;
  try {
    const base = mapProvider("slow-init-base", new Map([["demo.dat", Uint8Array.of(1)]]), true);
    base.readFileForWrite = async (path) => {
      await new Promise((resolve) => setTimeout(resolve, 650));
      return base.readFile(path);
    };
    const extension = mapProvider("slow-init-extension", new Map([["other.dat", Uint8Array.of(8)]]), false);
    const scope = await overlayStateScope(base.identity, "slow-init", extension.identity);
    await saveOverlayState({
      key: overlayStateKey(scope, "demo.dat"), scope, pathKey: "demo.dat", path: "demo.dat",
      state: "reserved", reservation: "expired", updatedAt: Date.now() - 301_000,
      transitionState: "written", beforeDigest: await digestBytes(Uint8Array.of(1)),
      afterDigest: await digestBytes(Uint8Array.of(2)),
    });
    const overlay = new OverlayFileProvider(base, extension, "slow-init");
    assert.deepEqual(await withDeadline(overlay.readFile("other.dat"), "slow overlay recovery", 3000), Uint8Array.of(8));
  } finally {
    globalThis.indexedDB = previousIndexedDb;
  }
}

{
  const files = new Map([["demo.dat", Uint8Array.of(1)]]);
  const underlying = mapProvider("uncertain-overlay-base", files, true);
  let complete;
  const completed = new Promise((resolve) => { complete = resolve; });
  const base = {
    ...underlying,
    async writeFile(path, data) {
      void completed.then(() => files.set(path, data.slice()));
      const error = new Error("write result unknown");
      markWriteUncertain(error);
      throw error;
    },
  };
  const extension = mapProvider("uncertain-overlay-extension", new Map([["demo.dat", Uint8Array.of(9)], ["other.dat", Uint8Array.of(8)]]), false);
  const overlay = new OverlayFileProvider(base, extension, "uncertain-overlay");
  await assert.rejects(overlay.writeFile("demo.dat", Uint8Array.of(2)), /write result unknown/);
  assert.deepEqual(await overlay.readFile("other.dat"), Uint8Array.of(8));
  await assert.rejects(overlay.readFile("demo.dat"), /transition.*in progress/);
  complete();
  await completed;
  await assert.rejects(overlay.readFile("demo.dat"), /transition.*in progress/);
  await assert.rejects(overlay.writeFile("demo.dat", Uint8Array.of(3)), /transition.*in progress/);
  assert.deepEqual(files.get("demo.dat"), Uint8Array.of(2));
}

const stalledTransitionFiles = new Map([["resources/stalled.dat", Uint8Array.of(1)]]);
const stalledTransitionSource = mapProvider("stalled-transition-base", stalledTransitionFiles, true);
let stallTransitionReadback = false;
let stalledTransitionMode = "throw";
const stalledTransitionBase = {
  ...stalledTransitionSource,
  async readFile(path, signal) {
    if (stallTransitionReadback && path === "resources/stalled.dat") {
      return new Promise(() => {});
    }
    return stalledTransitionSource.readFile(path, signal);
  },
  async writeFileIfUnchanged(path, data, expected) {
    const written = await stalledTransitionSource.writeFileIfUnchanged(path, data, expected);
    if (written && stalledTransitionMode === "throw") {
      stallTransitionReadback = true;
      throw new Error("stalled write response lost after commit");
    }
    return written;
  },
};
const stalledTransitionShadow = new OverlayFileProvider(
  stalledTransitionBase,
  mapProvider("stalled-transition-extension", new Map([["resources/stalled.dat", Uint8Array.of(9)]]), false),
  "stalled-transition",
);
const stalledTransitionStart = Date.now();
await assert.rejects(
  stalledTransitionShadow.writeFileIfUnchanged(
    "resources/stalled.dat",
    Uint8Array.of(2),
    Uint8Array.of(1),
  ),
  /stalled write response lost after commit/,
);
assert.ok(Date.now() - stalledTransitionStart < 1500, "stalled recovery must preserve the original error promptly");
stallTransitionReadback = false;
stalledTransitionMode = "success";
assert.equal(
  await stalledTransitionShadow.writeFileIfUnchanged(
    "resources/stalled.dat",
    Uint8Array.of(3),
    Uint8Array.of(2),
  ),
  true,
);
assert.deepEqual(await stalledTransitionShadow.readFile("resources/stalled.dat"), Uint8Array.of(3));

const closeCountBeforeLateSuccess = idbCloseCount;
idbBlockedNames.add("brera-overlay-states");
idbBlockedThenSuccessNames.add("brera-overlay-states");
try {
  const { OverlayFileProvider: LateOverlayFileProvider } = await import(
    `${pathToFileURL(outfile).href}?overlay-late-success=${Date.now()}`,
  );
  const lateStateShadow = new LateOverlayFileProvider(
    mapProvider("late-base", new Map(), true),
    mapProvider("late-extension", new Map([["resources/item.dat", Uint8Array.of(19)]]), false),
    "late",
  );
  await assert.rejects(
    lateStateShadow.readFile("resources/item.dat"),
    /overlay state database is blocked/,
  );
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(idbCloseCount > closeCountBeforeLateSuccess);
  idbBlockedNames.delete("brera-overlay-states");
  const retryStateShadow = new LateOverlayFileProvider(
    mapProvider("late-base", new Map(), true),
    mapProvider("late-extension", new Map([["resources/item.dat", Uint8Array.of(19)]]), false),
    "late",
  );
  assert.deepEqual(await retryStateShadow.readFile("resources/item.dat"), Uint8Array.of(19));
} finally {
  idbBlockedNames.delete("brera-overlay-states");
  idbBlockedThenSuccessNames.delete("brera-overlay-states");
}

const requests = [];
let status = 204;
let manifest = null;
let pack = null;
let oversizedPack = false;
let childManifest = null;
let childPack = null;
let listManifests = true;
let revisionTag = '"one"';
let missingSource = false;
let moveTag = null;
let writeTag = null;
let webdavData = null;
let conditionalPutHeaders = null;
let conditionalCreateHeaders = null;
let losePutResponse = false;
let transientDirectoryFailures = 0;
function delayedResponse(chunks, signal) {
  let index = 0;
  const body = new ReadableStream({
    async pull(controller) {
      if (signal?.aborted) {
        controller.error(signal.reason);
        return;
      }
      if (index >= chunks.length) {
        controller.close();
        return;
      }
      await new Promise((resolve) => setTimeout(resolve, 5));
      if (signal?.aborted) {
        controller.error(signal.reason);
        return;
      }
      controller.enqueue(chunks[index++]);
    },
  });
  return new Response(body, { status: 200 });
}
const cancelledDirectoryRequests = [];
globalThis.fetch = async (url, init) => {
  requests.push({
    url: String(url),
    method: init?.method,
    ...(init?.cache ? { cache: init.cache } : {}),
  });
  if (init?.method === "HEAD") {
    if (missingSource && String(url).endsWith("ERB/MISSING.ERB")) {
      return new Response(null, { status: 404 });
    }
    return new Response(null, {
      status: 200,
      headers: { etag: revisionTag, "content-length": "12" },
    });
  }
  if (String(url) === "https://example.test/retry/ERB/") {
    transientDirectoryFailures += 1;
    if (transientDirectoryFailures === 1) return new Response(null, { status: 503 });
    return new Response('<a href="MAIN.ERB">main</a>', { status: 200 });
  }
  if (String(url) === "https://example.test/cancel-cache/ERB/") {
    return new Promise((resolve, reject) => {
      const request = {
        resolve: () => resolve(new Response('<a href="MAIN.ERB">main</a>', { status: 200 })),
        reject,
      };
      cancelledDirectoryRequests.push(request);
      const signal = init?.signal;
      if (signal?.aborted) {
        reject(signal.reason);
        return;
      }
      signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
    });
  }
  if (String(url) === "https://example.test/stream/") {
    return delayedResponse([
      new TextEncoder().encode('<a href="ER'),
      new TextEncoder().encode('B/">erb</a>'),
    ], init?.signal);
  }
  if (String(url) === "https://example.test/stream/ERB/") {
    return delayedResponse([
      new TextEncoder().encode('<a href="MAIN.'),
      new TextEncoder().encode('ERB">main</a>'),
    ], init?.signal);
  }
  if (String(url) === "https://example.test/stream/ERB/MAIN.ERB") {
    return delayedResponse([
      new TextEncoder().encode("@MAIN\n"),
      new TextEncoder().encode("RETURN\n"),
    ], init?.signal);
  }
  if (String(url) === "https://example.test/stream-cancel/ERB/MAIN.ERB") {
    return delayedResponse([
      new TextEncoder().encode("@MAIN\n"),
      new TextEncoder().encode("RETURN\n"),
    ], init?.signal);
  }
  if (init?.method === "MOVE") {
    return new Response(null, { status, headers: moveTag ? { etag: moveTag } : undefined });
  }
  if (init?.method === "PUT" && losePutResponse) {
    throw new Error("lost PUT response");
  }
  if (
    (!init?.method || init.method === "GET") &&
    String(url).endsWith("/mods/alpha/.brera-project.msgpack")
  ) {
    return childPack === null
      ? new Response(null, { status: 404 })
      : new Response(encode(childPack), { status });
  }
  if (
    (!init?.method || init.method === "GET") &&
    String(url).endsWith("/mods/alpha/.brera-project.json")
  ) {
    return childManifest === null
      ? new Response(null, { status: 404 })
      : Response.json(childManifest, { status });
  }
  if (
    (!init?.method || init.method === "GET") &&
    String(url).includes(".brera-") &&
    !String(url).includes(".brera-project")
  ) {
    return new Response(Uint8Array.of(1), {
      status: 200,
      headers: { etag: '"current"' },
    });
  }
  if ((!init?.method || init.method === "GET") && String(url).endsWith("ERB/MAIN.ERB")) {
    return new Response(webdavData ?? Uint8Array.of(1), {
      status: 200,
      headers: { etag: '"current"' },
    });
  }
  if (init?.method === "PUT" && init.headers?.["If-Match"]) {
    conditionalPutHeaders = init.headers;
  }
  if (init?.method === "PUT" && init.headers?.["If-None-Match"]) {
    conditionalCreateHeaders = init.headers;
  }
  if (String(url) === "https://example.test/game/") {
    const links = listManifests
      ? '<a href=".brera-project.json">index</a><a href=".brera-project.msgpack">pack</a>'
      : '<a href="ERB/">ERB</a>';
    return new Response(links, {
      status: 200,
      headers: { "content-type": "text/html" },
    });
  }
  if (String(url).endsWith("/.brera-project.msgpack") && pack !== null) {
    return new Response(encode(pack), { status });
  }
  if ((!init?.method || init.method === "GET") && oversizedPack && String(url).endsWith("/.brera-project.msgpack")) {
    return new Response(null, {
      status,
      headers: { "content-length": String(64 * 1024 * 1024 + 1) },
    });
  }
  if (String(url).endsWith("/.brera-project.json") && manifest !== null) {
    return Response.json(manifest, { status });
  }
  if ((!init?.method || init.method === "GET") && /\/\.brera-project\.(?:msgpack|json)$/.test(String(url))) {
    return new Response(null, { status: 404 });
  }
  return new Response(null, {
    status,
    headers: init?.method === "PUT"
      ? { etag: writeTag ?? '"temporary"' }
      : undefined,
  });
};

manifest = {
  version: 1,
  files: ["ERB/MAIN.ERB", "erb/main.erb", "CSV/GAMEBASE.CSV"],
};
status = 200;
const streamHttp = new HttpFileProvider("https://example.test/stream/");
const streamListProgress = [];
assert.deepEqual(
  await streamHttp.list("", undefined, (bytes) => streamListProgress.push(bytes)),
  [{ path: "ERB", directory: true }],
);
assert.ok(streamListProgress.length >= 2);
assert.deepEqual(
  await streamHttp.list("ERB", undefined, (bytes) => streamListProgress.push(bytes)),
  [{ path: "ERB/MAIN.ERB", directory: false }],
);
const streamReadProgress = [];
assert.deepEqual(
  [...await streamHttp.readFile("ERB/MAIN.ERB", undefined, (bytes) => streamReadProgress.push(bytes))],
  [...new TextEncoder().encode("@MAIN\nRETURN\n")],
);
assert.deepEqual(streamReadProgress, [6, 7]);
const streamCancel = new AbortController();
const streamCancelProvider = new HttpFileProvider("https://example.test/stream-cancel/");
const streamCancelRead = streamCancelProvider.readFile(
  "ERB/MAIN.ERB",
  streamCancel.signal,
  () => {},
);
setTimeout(() => streamCancel.abort(new DOMException("cancelled", "AbortError")), 1);
await assert.rejects(
  Promise.race([
    streamCancelRead,
    new Promise((_resolve, reject) => setTimeout(() => reject(new Error("stream cancellation hung")), 250)),
  ]),
  (error) => error?.name === "AbortError",
);
assert.deepEqual(await http.listProjectFiles(), [
  "ERB/MAIN.ERB",
  "erb/main.erb",
  "CSV/GAMEBASE.CSV",
]);
manifest = { version: 2, files: [] };
await assert.rejects(http.listProjectFiles(), /invalid/);
manifest = null;
status = 404;
assert.equal(await http.listProjectFiles(), null);

pack = {
  version: 1,
  files: [
    { path: "ERB/MAIN.ERB", data: new Uint8Array([1]) },
    { path: "erb/main.erb", data: new Uint8Array([2]) },
    { path: "CSV/GAMEBASE.CSV", data: new Uint8Array([3]) },
  ],
};
status = 200;
assert.deepEqual(await http.loadProjectFiles(), [
  { path: "ERB/MAIN.ERB", data: new Uint8Array([1]) },
  { path: "erb/main.erb", data: new Uint8Array([2]) },
  { path: "CSV/GAMEBASE.CSV", data: new Uint8Array([3]) },
]);
requests.length = 0;
const packedSourceRevision = await http.captureSourceRevision(["ERB/MAIN.ERB"]);
assert.equal(requests.filter(({ url }) => url.endsWith("/.brera-project.msgpack")).length, 1);
assert.equal(requests.some(({ url }) => url.endsWith("/ERB/MAIN.ERB")), false);
assert.ok(providerSourceReceiptMatches(packedSourceRevision.receipt, packedSourceRevision.receipt));
assert.equal(packedSourceRevision.revision, await providerSourceRevision(packedSourceRevision.receipt));
assert.notEqual(
  await providerSourceRevision({ ...packedSourceRevision.receipt, origin: "root" }),
  await providerSourceRevision({ ...packedSourceRevision.receipt, origin: "child" }),
  "identical pack bytes from different scopes must invalidate the watched revision",
);
pack = { version: 1, files: [{ path: "ERB/MAIN.ERB", data: "invalid" }] };
await assert.rejects(http.loadProjectFiles(), /invalid/);
pack = null;
status = 404;
assert.equal(await http.loadProjectFiles(), null);

status = 200;
oversizedPack = true;
manifest = { version: 1, files: ["ERB/LOOSE.ERB"] };
assert.equal(await http.loadProjectFiles(), null);
assert.deepEqual(await http.listProjectFiles(), ["ERB/LOOSE.ERB"]);
oversizedPack = false;

status = 200;
revisionTag = 'W/"stable"';
webdavData = Uint8Array.of(1);
const weakRevision = await http.captureFileRevision(["ERB/MAIN.ERB"]);
webdavData = Uint8Array.of(2);
assert.notDeepEqual(weakRevision, await http.captureFileRevision(["ERB/MAIN.ERB"]));
revisionTag = '"one"';
webdavData = null;
manifest = { version: 1, files: ["ERB/ROOT.ERB"] };
pack = { version: 1, files: [{ path: "ERB/ROOT.ERB", data: Uint8Array.of(0) }] };
childManifest = { version: 1, files: ["ERB/ALPHA.ERB"] };
childPack = { version: 1, files: [{ path: "ERB/ALPHA.ERB", data: Uint8Array.of(1) }] };
const childHttp = new ScopedFileProvider(http, "mods/alpha");
assert.deepEqual(await childHttp.listProjectFiles(), ["ERB/ALPHA.ERB"]);
assert.deepEqual(await childHttp.loadProjectFiles(), [
  { path: "ERB/ALPHA.ERB", data: Uint8Array.of(1) },
]);
const childRevision = await readRevision(childHttp, ["ERB/ALPHA.ERB"]);
childManifest = { version: 1, files: ["ERB/OTHER.ERB"] };
childPack = { version: 1, files: [{ path: "ERB/ALPHA.ERB", data: Uint8Array.of(2) }] };
childHttp.invalidate();
assert.notEqual(childRevision, await readRevision(childHttp, ["ERB/ALPHA.ERB"]));
const childStableRevision = await readRevision(childHttp, ["ERB/ALPHA.ERB"]);
manifest = { version: 1, files: ["mods/alpha/ERB/FALLBACK.ERB"] };
pack = { version: 1, files: [{ path: "mods/alpha/ERB/FALLBACK.ERB", data: Uint8Array.of(4) }] };
assert.equal(childStableRevision, await readRevision(childHttp, ["ERB/ALPHA.ERB"]));
childManifest = null;
childPack = null;
const rootArtifactScoped = new ScopedFileProvider(http, "mods/alpha");
const rootArtifactCapture = await rootArtifactScoped.captureSourceRevision(["ERB/MAIN.ERB"]);
assert.equal(rootArtifactCapture.receipt.kind, "artifact");
assert.equal(rootArtifactCapture.receipt.origin, http.identity);
assert.equal(await rootArtifactScoped.verifyScanReceipt(rootArtifactCapture.receipt), true);
assert.deepEqual(await childHttp.listProjectFiles(), ["ERB/FALLBACK.ERB"]);
assert.deepEqual(await childHttp.loadProjectFiles(), [
  { path: "ERB/FALLBACK.ERB", data: Uint8Array.of(4) },
]);
assert.notEqual(childStableRevision, await readRevision(childHttp, ["ERB/ALPHA.ERB"]));
const scopedOrder = [
  { path: "mods/alpha/ERB/A.ERB", data: Uint8Array.of(1) },
  { path: "mods/alpha/ERB/B.ERB", data: Uint8Array.of(2) },
];
pack = { version: 1, files: scopedOrder };
const orderedRevision = await readRevision(childHttp, []);
pack = { version: 1, files: scopedOrder.toReversed() };
assert.notEqual(await readRevision(childHttp, []), orderedRevision, "scoped pack source order changes its receipt");
manifest = {
  version: 1,
  files: ["mods/alpha/ERB/EXACT.ERB", "mods/Alpha/ERB/OTHER.ERB"],
};
pack = {
  version: 1,
  files: [
    { path: "mods/alpha/ERB/EXACT.ERB", data: Uint8Array.of(6) },
    { path: "mods/Alpha/ERB/OTHER.ERB", data: Uint8Array.of(7) },
  ],
};
assert.deepEqual(await childHttp.listProjectFiles(), ["ERB/EXACT.ERB"]);
assert.deepEqual(await childHttp.loadProjectFiles(), [
  { path: "ERB/EXACT.ERB", data: Uint8Array.of(6) },
]);
manifest = { version: 1, files: ["mods/beta/ERB/OTHER.ERB"] };
pack = { version: 1, files: [{ path: "mods/beta/ERB/OTHER.ERB", data: Uint8Array.of(5) }] };
assert.equal(await childHttp.listProjectFiles(), null);
assert.equal(await childHttp.loadProjectFiles(), null);
childManifest = { version: 1, files: [] };
childPack = { version: 1, files: [] };
assert.deepEqual(await childHttp.listProjectFiles(), []);
assert.deepEqual(await childHttp.loadProjectFiles(), []);
childManifest = { version: 1, files: ["ERB/ALPHA.ERB"] };
childPack = { version: 1, files: [{ path: "ERB/ALPHA.ERB", data: Uint8Array.of(2) }] };

const boundedFetch = globalThis.fetch;
globalThis.fetch = async (url, init = {}) => {
  if (String(url) === "https://example.test/bounded/") {
    return new Response('<a href=".brera-project.json">index</a>');
  }
  if (String(url) === "https://example.test/directory-too-large/") {
    return new Response('<a href="ERB/">ERB</a>', {
      headers: { "content-length": String(4 * 1024 * 1024 + 1) },
    });
  }
  if (String(url).endsWith("ERB/TOO-LARGE.ERB")) {
    return new Response("{}", {
      headers: { "content-length": String(16 * 1024 * 1024 + 1) },
    });
  }
  if (String(url).endsWith("sav/brera_quick.brq")) {
    if (init.method === "PUT") return new Response(null, { status: 204, headers: { etag: '"quick"' } });
    return new Response(Uint8Array.of(1), {
      headers: { etag: '"quick"', "content-length": String(16 * 1024 * 1024 + 1) },
    });
  }
  if (String(url).endsWith("sav/save01.sav")) {
    if (init.method === "PUT") return new Response(null, { status: 204, headers: { etag: '"save"' } });
    return new Response(Uint8Array.of(1), {
      headers: { etag: '"save"', "content-length": String(64 * 1024 * 1024 + 1) },
    });
  }
  return new Response("{}", {
    headers: { "content-length": String(64 * 1024 * 1024 + 1) },
  });
};
try {
  const bounded = new HttpFileProvider("https://example.test/bounded/");
  await assert.rejects(bounded.listProjectFiles(), /byte limit/);
  await assert.rejects(bounded.readFile("ERB/TOO-LARGE.ERB"), /byte limit/);
  await assert.rejects(
    new HttpFileProvider("https://example.test/directory-too-large/").list(""),
    /byte limit/,
  );
  const boundedWebDav = new WebDavFileProvider("https://example.test/bounded/");
  await assert.rejects(boundedWebDav.list("ERB"), /byte limit/);
  assert.equal(
    await boundedWebDav.writeFileIfUnchanged(
      "sav/brera_quick.brq",
      Uint8Array.of(2),
      Uint8Array.of(1),
    ),
    true,
  );
  assert.equal(
    await boundedWebDav.writeFileIfUnchanged("sav/save01.sav", Uint8Array.of(2), Uint8Array.of(1)),
    true,
  );
  await assert.rejects(
    boundedWebDav.writeFileIfUnchanged("ERB/TOO-LARGE.ERB", Uint8Array.of(2), Uint8Array.of(1)),
    /byte limit/,
  );
} finally {
  globalThis.fetch = boundedFetch;
}

const conditionalFetch = globalThis.fetch;
const realDateNow = Date.now;
let conditionalNow = realDateNow();
Date.now = () => conditionalNow;
const conditionalRequests = [];
let conditionalBody = Uint8Array.of(1, 2, 3);
let conditionalEtag = '"one"';
let conditionalArtifact = new TextEncoder().encode('{"version":1,"files":["ERB/MAIN.ERB"]}');
let conditionalNetworkFailure = false;
let conditionalAbortFailure = false;
globalThis.fetch = async (url, init = {}) => {
  const href = String(url);
  conditionalRequests.push({ href, headers: init.headers ?? {} });
  if (href.endsWith("/conditional/.brera-project.json")) {
    if (init.headers?.["If-None-Match"] === '"one"') {
      return new Response(null, { status: 304, headers: { etag: '"one"' } });
    }
    return new Response(conditionalArtifact, { headers: { etag: '"artifact"' } });
  }
  if (href.includes("/conditional/") && href.endsWith("/ERB/MAIN.ERB")) {
    if (init.headers?.["If-None-Match"] === conditionalEtag && conditionalEtag === '"one"') {
      if (conditionalAbortFailure) throw new DOMException("aborted", "AbortError");
      if (conditionalNetworkFailure) throw new TypeError("CORS preflight failed");
      return new Response(null, { status: 304, headers: { etag: conditionalEtag } });
    }
    return new Response(conditionalBody, { headers: { etag: conditionalEtag } });
  }
  if (href.endsWith("/redirect/ERB/MAIN.ERB")) {
    const response = new Response(Uint8Array.of(8), { headers: { etag: '"redirect"' } });
    Object.defineProperty(response, "url", { value: "https://cdn.example.test/ERB/MAIN.ERB" });
    return response;
  }
  return new Response(null, { status: 404 });
};
try {
  const conditional = new HttpFileProvider("https://example.test/conditional/");
  const firstConditional = await conditional.readFileWithReceipt("ERB/MAIN.ERB");
  assert.deepEqual([...firstConditional.data], [1, 2, 3]);
  assert.match(firstConditional.digest, /^[a-f0-9]{64}$/);
  const unchanged = await conditional.readFileWithReceipt("ERB/MAIN.ERB", {
    expectedDigest: firstConditional.digest,
  });
  assert.equal(unchanged.data, null, "304 may reuse only the known digest, never a cached body");
  assert.equal(unchanged.digest, firstConditional.digest);
  assert.equal(conditionalRequests.at(-1).headers["If-None-Match"], '"one"');

  conditionalNetworkFailure = true;
  const fallback = await conditional.readFileWithReceipt("ERB/MAIN.ERB", {
    expectedDigest: firstConditional.digest,
  });
  conditionalNetworkFailure = false;
  assert.deepEqual([...fallback.data], [1, 2, 3]);
  assert.equal(conditionalRequests.at(-1).headers["If-None-Match"], undefined);
  await conditional.readFileWithReceipt("ERB/MAIN.ERB", { expectedDigest: firstConditional.digest });
  assert.equal(conditionalRequests.at(-1).headers["If-None-Match"], undefined);
  conditionalNow += 30_001;
  conditionalAbortFailure = true;
  const conditionalAbortRequests = conditionalRequests.length;
  await assert.rejects(
    conditional.readFileWithReceipt("ERB/MAIN.ERB", { expectedDigest: firstConditional.digest }),
    (error) => error?.name === "AbortError",
  );
  conditionalAbortFailure = false;
  assert.equal(conditionalRequests.length, conditionalAbortRequests + 1);

  const artifactRead = await conditional.readProjectArtifact(".brera-project.json");
  const artifactDigest = await digestBytes(artifactRead);
  const verified = await conditional.verifyScanReceipt({
    kind: "artifact",
    path: ".brera-project.json",
    digest: artifactDigest,
    files: [{ path: "ERB/MAIN.ERB", digest: firstConditional.digest }],
  });
  assert.equal(verified, true);
  assert.equal(conditionalRequests.at(-1).headers["If-None-Match"], '"one"');

  const captured = await conditional.captureSourceRevision(["ERB/MAIN.ERB"]);
  const capturedAgain = await conditional.captureSourceRevision(["ERB/MAIN.ERB"]);
  assert.equal(capturedAgain.revision, captured.revision);
  assert.equal(conditionalRequests.at(-1).headers["If-None-Match"], '"one"');
  assert.equal(await conditional.verifyScanReceipt({
    kind: "files",
    files: [{ path: "ERB/MAIN.ERB", digest: firstConditional.digest }],
  }), true);

  conditionalBody = Uint8Array.of(4, 5, 6);
  conditionalEtag = '"two"';
  const changed = await conditional.readFileWithReceipt("ERB/MAIN.ERB", {
    expectedDigest: firstConditional.digest,
  });
  assert.deepEqual([...changed.data], [4, 5, 6]);
  assert.notEqual(changed.digest, firstConditional.digest);

  conditionalBody = Uint8Array.of(7);
  conditionalEtag = 'W/"weak"';
  const weak = await conditional.readFileWithReceipt("ERB/MAIN.ERB", {
    expectedDigest: changed.digest,
  });
  assert.deepEqual([...weak.data], [7]);
  const weakRequestCount = conditionalRequests.length;
  await conditional.readFileWithReceipt("ERB/MAIN.ERB", { expectedDigest: weak.digest });
  assert.equal(conditionalRequests.length, weakRequestCount + 1);
  assert.equal(conditionalRequests.at(-1).headers["If-None-Match"], undefined);

  conditionalBody = Uint8Array.of(1, 2, 3);
  conditionalEtag = '"one"';
  const redirected = new HttpFileProvider("https://example.test/redirect/");
  const redirectedFirst = await redirected.readFileWithReceipt("ERB/MAIN.ERB");
  await redirected.readFileWithReceipt("ERB/MAIN.ERB", { expectedDigest: redirectedFirst.digest });
  assert.equal(conditionalRequests.at(-1).headers["If-None-Match"], undefined);

  const scopedConditional = new ScopedFileProvider(
    new HttpFileProvider("https://example.test/conditional/"),
    "mods/alpha",
  );
  const scopedFirst = await scopedConditional.readFileWithReceipt?.("ERB/MAIN.ERB");
  assert.ok(scopedFirst);
  await scopedConditional.readFileWithReceipt?.("ERB/MAIN.ERB", { expectedDigest: scopedFirst.digest });
  assert.equal(conditionalRequests.at(-1).headers["If-None-Match"], '"one"');

  const aborted = new AbortController();
  aborted.abort();
  await assert.rejects(
    conditional.readFileWithReceipt("ERB/MAIN.ERB", { signal: aborted.signal }),
    (error) => error?.name === "AbortError",
  );
} finally {
  globalThis.fetch = conditionalFetch;
  Date.now = realDateNow;
}
manifest = {
  version: 1,
  files: Array.from({ length: 20_001 }, (_value, index) => `resources/${index}.png`),
};
pack = {
  version: 1,
  files: Array.from({ length: 20_001 }, (_value, index) => ({
    path: `resources/${index}.png`,
    data: Uint8Array.of(index & 0xff),
  })),
};
assert.equal((await http.listProjectFiles())?.length, 20_001);
assert.equal((await http.loadProjectFiles())?.length, 20_001);
childManifest = manifest;
childPack = pack;
assert.equal((await childHttp.listProjectFiles())?.length, 20_001);
assert.equal((await childHttp.loadProjectFiles())?.length, 20_001);
manifest = { version: 1, files: ["ERB/MAIN.ERB"] };
pack = { version: 1, files: [{ path: "ERB/MAIN.ERB", data: Uint8Array.of(1) }] };
childManifest = { version: 1, files: ["ERB/ALPHA.ERB"] };
childPack = { version: 1, files: [{ path: "ERB/ALPHA.ERB", data: Uint8Array.of(2) }] };

listManifests = false;
const noIndex = new HttpFileProvider("https://example.test/game/");
const requestCount = requests.length;
assert.deepEqual(await noIndex.loadProjectFiles(), [{ path: "ERB/MAIN.ERB", data: Uint8Array.of(1) }]);
assert.deepEqual(await noIndex.listProjectFiles(), ["ERB/MAIN.ERB"]);
assert.equal(requests.length, requestCount + 2);

const revisionDiscovery = new HttpFileProvider("https://example.test/game/");
await revisionDiscovery.list("");
manifest = null;
pack = null;
const revisionWithoutArtifacts = await readRevision(revisionDiscovery, ["ERB/MAIN.ERB"]);
listManifests = true;
manifest = { version: 1, files: ["ERB/MAIN.ERB", "CSV/GAMEBASE.CSV"] };
pack = { version: 1, files: [{ path: "ERB/MAIN.ERB", data: Uint8Array.of(1) }] };
const revisionWithArtifacts = await readRevision(revisionDiscovery, ["ERB/MAIN.ERB"]);
assert.notEqual(revisionWithoutArtifacts, revisionWithArtifacts);
manifest = { version: 1, files: ["ERB/MAIN.ERB"] };
pack = { version: 1, files: [{ path: "ERB/MAIN.ERB", data: Uint8Array.of(1) }] };

{
  const savedFetch = globalThis.fetch;
  let status = 200;
  let unsupportedHead = false;
  const calls = [];
  globalThis.fetch = async (url, init = {}) => {
    const path = new URL(url).pathname;
    calls.push([path, init.method ?? "GET", init.headers?.Range]);
    if (init.method === "HEAD" && unsupportedHead) return new Response(null, { status: 405 });
    return new Response(null, { status, ...(status === 416 ? { headers: { "content-range": "bytes */0" } } : {}) });
  };
  try {
    const direct = new HttpFileProvider("https://example.test/root/");
    const scoped = new ScopedFileProvider(direct, "game");
    assert.equal(await scoped.fileExists("large.bin"), true);
    assert.deepEqual(calls.pop(), ["/root/game/large.bin", "HEAD", undefined]);
    status = 404;
    assert.equal(await scoped.fileExists("large.bin"), false);
    status = 403;
    await assert.rejects(scoped.fileExists("large.bin"), /HTTP 403 while checking/);
    unsupportedHead = true;
    status = 206;
    assert.equal(await scoped.fileExists("large.bin"), true);
    assert.deepEqual(calls.slice(-2).map((call) => call.slice(1)), [["HEAD", undefined], ["GET", "bytes=0-0"]]);
    status = 416;
    assert.equal(await scoped.fileExists("empty.bin"), true);
  } finally { globalThis.fetch = savedFetch; }
}

{
  let present = true;
  const requests = [];
  const base = {
    kind: "http", identity: "exists-base", writable: false,
    capabilities: { list: true, read: true, write: false, delete: false },
    async list(path) { return path ? [] : [{ path: "large.bin", directory: false }]; },
    async readFile() { throw new Error("file content must not be read"); },
    async fileExists(path) { requests.push(path); return present; },
  };
  const extension = {
    ...base, identity: "exists-extension",
    async list() { return []; },
    async fileExists() { throw new Error("missing extension file was checked"); },
  };
  for (const baseFirst of [false, true]) {
    const overlay = new OverlayFileProvider(base, extension, `exists-${baseFirst}`, baseFirst);
    assert.equal(await overlay.fileExists("large.bin"), true);
    present = false;
    assert.equal(await overlay.fileExists("large.bin"), false);
    present = true;
  }
  assert.deepEqual(requests, ["large.bin", "large.bin", "large.bin", "large.bin"]);
}

{
  const savedFetch = globalThis.fetch;
  const packed = (value) => encode({ version: 1, files: [{ path: "MAIN.ERB", data: Uint8Array.of(value) }] });
  let body = packed(1);
  let etag = '"child-1"';
  const requests = [];
  globalThis.fetch = async (url, init = {}) => {
    const pathname = new URL(url).pathname;
    if (pathname !== "/collection/game/.brera-project.msgpack" || !body) return new Response(null, { status: 404 });
    const condition = init.headers?.["If-None-Match"];
    requests.push(condition ?? null);
    return condition === etag
      ? new Response(null, { status: 304, headers: { etag } })
      : new Response(body, { headers: { etag } });
  };
  try {
    const child = new ScopedFileProvider(new HttpFileProvider("https://example.test/collection/"), "game");
    assert.equal((await child.loadProjectFiles())[0].data[0], 1);
    const first = await child.captureSourceRevision([]);
    const stable = await child.captureSourceRevision([]);
    assert.equal(first.revision, stable.revision);
    assert.deepEqual(requests, [null, etag, etag]);
    body = packed(2);
    etag = '"child-2"';
    const changed = await child.captureSourceRevision([]);
    assert.notEqual(changed.revision, stable.revision);
    assert.equal((await child.captureSourceRevision([])).revision, changed.revision);
    body = Uint8Array.of(0xc1);
    etag = '"child-invalid"';
    await assert.rejects(child.captureSourceRevision([]), /invalid \.brera-project\.msgpack/);
    body = null;
    assert.equal((await child.captureSourceRevision([])).receipt.kind, "files");
  } finally { globalThis.fetch = savedFetch; }
}

{
  const savedFetch = globalThis.fetch;
  const requested = [];
  const packed = encode({ version: 1, files: [{ path: "MAIN.ERB", data: Uint8Array.of(7) }] });
  globalThis.fetch = async (url) => {
    requested.push(new URL(url).pathname);
    return new URL(url).pathname === "/collection/literal%2520x/.brera-project.msgpack"
      ? new Response(packed, { headers: { etag: '"v1"' } })
      : new Response(null, { status: 404 });
  };
  try {
    const child = new ScopedFileProvider(new HttpFileProvider("https://example.test/collection/"), "literal%20x");
    assert.equal((await child.loadProjectFiles())[0].data[0], 7);
    await child.captureSourceRevision([]);
    assert.ok(requested.every((path) => path === "/collection/literal%2520x/.brera-project.msgpack"));
  } finally { globalThis.fetch = savedFetch; }
}

{
  const savedFetch = globalThis.fetch;
  const source = new TextEncoder().encode("@MAIN\nRETURN\n");
  const indexBytes = (paths) => new TextEncoder().encode(JSON.stringify({ version: 1, files: paths }));
  const packBytes = (path) => encode({ version: 1, files: [{ path, data: source }] });
  const artifacts = new Map();
  const oversized = Symbol("oversized");
  let artifactEtag = null;
  const artifactConditions = [];
  globalThis.fetch = async (url, init = {}) => {
    init.signal?.throwIfAborted();
    const path = new URL(url).pathname.slice(1);
    if (artifacts.get(path) === oversized) {
      return new Response(null, { headers: { "content-length": String(64 * 1024 * 1024 + 1) } });
    }
    if (artifactEtag && path === "root/.brera-project.msgpack" && artifacts.has(path)) {
      artifactConditions.push(init.headers?.["If-None-Match"]);
      if (init.headers?.["If-None-Match"] === artifactEtag) {
        return new Response(null, { status: 304, headers: { etag: artifactEtag } });
      }
      return new Response(artifacts.get(path), { headers: { etag: artifactEtag } });
    }
    if (artifacts.has(path)) return new Response(artifacts.get(path));
    if (path === "root/" || path === "root/mod-b/") return new Response('<a href="ERB/">ERB</a>');
    if (path === "root/ERB/" || path === "root/mod-b/ERB/") return new Response('<a href="MAIN.ERB">MAIN</a>');
    if (path === "root/ERB/MAIN.ERB" || path === "root/mod-b/ERB/MAIN.ERB") return new Response(source);
    return new Response(null, { status: 404 });
  };
  try {
    const root = new HttpFileProvider("https://example.test/root/");
    const scopedRoot = new HttpFileProvider("https://example.test/root/");
    const scoped = new ScopedFileProvider(scopedRoot, "mod-b");
    const scenarios = [
      [root, [["root/.brera-project.msgpack", packBytes("ERB/MAIN.ERB")]], ".brera-project.msgpack", root.identity],
      [root, [["root/.brera-project.msgpack", packBytes("ERB/MAIN.ERB")], ["root/.brera-project.json", indexBytes(["ERB/MAIN.ERB"])]], ".brera-project.msgpack", root.identity],
      [root, [["root/.brera-project.json", indexBytes(["ERB/MAIN.ERB"])]], ".brera-project.json", root.identity],
      [root, [["root/.brera-project.msgpack", oversized], ["root/.brera-project.json", indexBytes(["ERB/MAIN.ERB"])]], ".brera-project.json", root.identity],
      [root, [], null, null],
      [scoped, [["root/.brera-project.msgpack", packBytes("mod-a/ERB/MAIN.ERB")]], null, null],
      [scoped, [["root/.brera-project.msgpack", packBytes("mod-a/ERB/MAIN.ERB")], ["root/mod-b/.brera-project.json", indexBytes(["ERB/MAIN.ERB"])]], ".brera-project.json", scoped.identity],
      [scoped, [["root/.brera-project.msgpack", packBytes("mod-a/ERB/MAIN.ERB")], ["root/.brera-project.json", indexBytes(["mod-b/ERB/MAIN.ERB"])]], ".brera-project.json", scopedRoot.identity],
      [scoped, [["root/.brera-project.msgpack", packBytes("mod-a/ERB/MAIN.ERB")], ["root/.brera-project.json", indexBytes(["mod-a/ERB/MAIN.ERB"])]], null, null],
      [scoped, [["root/.brera-project.msgpack", packBytes("mod-b/ERB/MAIN.ERB")], ["root/mod-b/.brera-project.json", indexBytes(["ERB/MAIN.ERB"])]], ".brera-project.msgpack", scopedRoot.identity],
      [scoped, [["root/.brera-project.msgpack", packBytes("mod-b/ERB/MAIN.ERB")], ["root/mod-b/.brera-project.msgpack", packBytes("ERB/MAIN.ERB")]], ".brera-project.msgpack", scoped.identity],
      [scoped, [["root/mod-b/.brera-project.msgpack", oversized], ["root/.brera-project.msgpack", packBytes("mod-b/ERB/MAIN.ERB")], ["root/mod-b/.brera-project.json", indexBytes(["ERB/MAIN.ERB"])]], ".brera-project.json", scoped.identity],
    ];
    for (const [provider, entries, expectedPath, expectedOrigin] of scenarios) {
      artifacts.clear();
      for (const [path, bytes] of entries) artifacts.set(path, bytes);
      provider.invalidate();
      const scanned = await scanProviderBundleSnapshot(provider, { captureInventory: false });
      const paths = [...scanned.bundle.sources, ...scanned.bundle.dataFiles].map(({ path }) => path);
      assert.deepEqual(paths, ["ERB/MAIN.ERB"]);
      const captured = await provider.captureSourceRevision(paths);
      assert.equal(scanned.receipt.kind, expectedPath ? "artifact" : "files");
      if (expectedPath) {
        assert.equal(scanned.receipt.path, expectedPath);
        assert.equal(scanned.receipt.origin, expectedOrigin);
      }
      assert.ok(providerSourceReceiptMatches(scanned.receipt, captured.receipt));
      assert.equal(await provider.verifyScanReceipt(scanned.receipt), true);
      if (expectedPath) {
        artifacts.delete(expectedOrigin === scoped.identity ? `root/mod-b/${expectedPath}` : `root/${expectedPath}`);
        assert.equal(await provider.verifyScanReceipt(scanned.receipt), false);
      }
    }
    artifacts.clear();
    artifacts.set("root/.brera-project.msgpack", packBytes("mod-a/ERB/MAIN.ERB"));
    const loose = await scoped.captureSourceRevision(["ERB/MAIN.ERB"]);
    artifacts.set("root/.brera-project.msgpack", packBytes("mod-c/ERB/MAIN.ERB"));
    assert.equal((await scoped.captureSourceRevision(["ERB/MAIN.ERB"])).revision, loose.revision);
    artifacts.set("root/.brera-project.msgpack", packBytes("mod-b/ERB/MAIN.ERB"));
    assert.notEqual((await scoped.captureSourceRevision(["ERB/MAIN.ERB"])).revision, loose.revision);
    artifacts.delete("root/.brera-project.msgpack");
    artifacts.set("root/mod-b/ERB/MAIN.ERB", new TextEncoder().encode("@CHANGED\nRETURN\n"));
    assert.equal(await scoped.verifyScanReceipt(loose.receipt), false);
    artifacts.clear();
    artifacts.set("root/.brera-project.msgpack", packBytes("mod-a/ERB/MAIN.ERB"));
    artifactEtag = '"a"';
    assert.equal(await scoped.loadProjectFiles(), null);
    assert.equal((await scoped.captureSourceRevision(["ERB/MAIN.ERB"])).receipt.kind, "files");
    assert.equal(artifactConditions.at(-1), '"a"');
    artifactEtag = '"b"';
    artifacts.set("root/.brera-project.msgpack", packBytes("mod-b/ERB/MAIN.ERB"));
    assert.equal((await scoped.captureSourceRevision(["ERB/MAIN.ERB"])).receipt.kind, "artifact");
    assert.equal(artifactConditions.at(-1), '"a"');
    await scoped.captureSourceRevision(["ERB/MAIN.ERB"]);
    assert.equal(artifactConditions.at(-1), '"b"');
    artifactEtag = '"c"';
    artifacts.set("root/.brera-project.msgpack", packBytes("mod-c/ERB/MAIN.ERB"));
    assert.equal((await scoped.captureSourceRevision(["ERB/MAIN.ERB"])).receipt.kind, "files");
    artifactEtag = null;
    artifacts.clear();
    const scopedPack = (other) => encode({ version: 1, files: [
      { path: "mod-b/ERB/MAIN.ERB", data: source },
      { path: "mod-c/ERB/OTHER.ERB", data: Uint8Array.of(other) },
    ] });
    artifacts.set("root/.brera-project.msgpack", scopedPack(1));
    await scoped.loadProjectFiles();
    const scopedBefore = await scoped.captureSourceRevision(["ERB/MAIN.ERB"]);
    artifacts.set("root/.brera-project.msgpack", scopedPack(2));
    const scopedAfter = await scoped.captureSourceRevision(["ERB/MAIN.ERB"]);
    assert.equal(scopedBefore.revision, scopedAfter.revision);
    assert.notEqual(scopedBefore.receipt.digest, scopedAfter.receipt.digest);
    assert.ok(providerSourceReceiptMatches(scopedBefore.receipt, scopedAfter.receipt));
    assert.equal(await scoped.verifyScanReceipt(scopedBefore.receipt), false);
    assert.equal(await scoped.verifyScanReceipt(scopedAfter.receipt), true);
    artifacts.clear();
    artifacts.set("root/mod-b/.brera-project.msgpack", encode({ version: 1, files: [] }));
    assert.deepEqual(await scoped.loadProjectFiles(), []);
    assert.ok(providerSourceReceiptMatches(scoped.scanReceipt(), (await scoped.captureSourceRevision([])).receipt));
    artifacts.clear();
    artifacts.set("root/.brera-project.msgpack", encode({ version: 1, files: [
      { path: "Mod-B/ERB/MAIN.ERB", data: source },
      { path: "MOD-B/ERB/MAIN.ERB", data: source },
    ] }));
    await assert.rejects(scoped.loadProjectFiles(), /ambiguous case-insensitive project scope/);
    await assert.rejects(scoped.captureSourceRevision(["ERB/MAIN.ERB"]), /ambiguous case-insensitive project scope/);
    assert.equal(scoped.scanReceipt(), null);
  } finally {
    globalThis.fetch = savedFetch;
  }
}

status = 200;
const directoryRequestCount = requests.length;
await noIndex.list("resources");
await noIndex.list("resources");
assert.equal(requests.length, directoryRequestCount + 1);
noIndex.invalidate();
await noIndex.list("resources");
assert.equal(requests.length, directoryRequestCount + 2);
assert.equal(requests.at(-1).cache, "no-store");

const retryingDirectory = new HttpFileProvider("https://example.test/retry/");
await assert.rejects(retryingDirectory.list("ERB"), /HTTP 503/);
assert.deepEqual(await retryingDirectory.list("ERB"), [
  { path: "ERB/MAIN.ERB", directory: false },
]);
assert.equal(transientDirectoryFailures, 2);

const cancelledDirectory = new HttpFileProvider("https://example.test/cancel-cache/");
const firstDirectoryAbort = new AbortController();
const secondDirectoryAbort = new AbortController();
const firstDirectory = cancelledDirectory.list("ERB", firstDirectoryAbort.signal);
const secondDirectory = cancelledDirectory.list("ERB", secondDirectoryAbort.signal);
assert.equal(cancelledDirectoryRequests.length, 2);
firstDirectoryAbort.abort(new DOMException("aborted", "AbortError"));
await assert.rejects(firstDirectory, (error) => error?.name === "AbortError");
cancelledDirectoryRequests[1].resolve();
assert.deepEqual(await secondDirectory, [{ path: "ERB/MAIN.ERB", directory: false }]);
assert.deepEqual(await cancelledDirectory.list("ERB", secondDirectoryAbort.signal), [
  { path: "ERB/MAIN.ERB", directory: false },
]);
assert.equal(cancelledDirectoryRequests.length, 2);
cancelledDirectory.invalidate();
const sharedDirectoryOne = cancelledDirectory.list("ERB");
const sharedDirectoryTwo = cancelledDirectory.list("ERB");
assert.equal(cancelledDirectoryRequests.length, 3);
cancelledDirectoryRequests[2].resolve();
assert.deepEqual(await Promise.all([sharedDirectoryOne, sharedDirectoryTwo]), [
  [{ path: "ERB/MAIN.ERB", directory: false }],
  [{ path: "ERB/MAIN.ERB", directory: false }],
]);

const revisionOne = await noIndex.captureFileRevision(["ERB/MAIN.ERB"]);
assert.deepEqual(revisionOne, await noIndex.captureFileRevision(["ERB/MAIN.ERB"]));
revisionTag = '"two"';
assert.deepEqual(revisionOne, await noIndex.captureFileRevision(["ERB/MAIN.ERB"]), "validator metadata is not part of the content revision");
webdavData = Uint8Array.of(9);
assert.notDeepEqual(revisionOne, await noIndex.captureFileRevision(["ERB/MAIN.ERB"]));
webdavData = null;

listManifests = true;
status = 200;
manifest = { version: 1, files: ["ERB/MAIN.ERB"] };
pack = { version: 1, files: [{ path: "ERB/MAIN.ERB", data: Uint8Array.of(1) }] };
missingSource = true;
const projectRevision = await readRevision(http, ["ERB/MISSING.ERB"]);
manifest = { version: 1, files: ["ERB/OTHER.ERB"] };
assert.equal(projectRevision, await readRevision(http, ["ERB/MISSING.ERB"]), "the effective pack takes precedence over the index");
pack = null;
const indexRevision = await readRevision(http, ["ERB/MISSING.ERB"]);
assert.notEqual(indexRevision, projectRevision);
manifest = { version: 1, files: ["ERB/MAIN.ERB"] };
assert.notEqual(indexRevision, await readRevision(http, ["ERB/MISSING.ERB"]));
pack = { version: 1, files: [{ path: "ERB/MAIN.ERB", data: Uint8Array.of(2) }] };
assert.notEqual(projectRevision, await readRevision(http, ["ERB/MISSING.ERB"]));
http.invalidate();
await http.listProjectFiles();
assert.equal(requests.at(-1).cache, "no-store");

const revisionFiles = new Map([
  ["ERB/ONE.ERB", Uint8Array.of(1, 2)],
  ["ERB/TWO.ERB", Uint8Array.of(3, 4)],
]);
let activeRevisionReads = 0;
let maxRevisionReads = 0;
const revisionProgress = [];
const revisionProvider = {
  async readFile(path, signal) {
    signal?.throwIfAborted();
    activeRevisionReads += 1;
    maxRevisionReads = Math.max(maxRevisionReads, activeRevisionReads);
    await new Promise((resolve) => setTimeout(resolve, 5));
    activeRevisionReads -= 1;
    return revisionFiles.get(path) ?? null;
  },
};
const revisionDigest = await readRevision(
  revisionProvider,
  [...revisionFiles.keys()],
  { onProgress: (bytes) => revisionProgress.push(bytes) },
);
assert.ok(revisionDigest);
assert.ok(maxRevisionReads <= 8);
assert.equal(revisionProgress.filter(bytes => bytes === 0).length, revisionFiles.size);
assert.equal(revisionProgress.reduce((total, bytes) => total + bytes, 0), 4);
revisionFiles.set("ERB/ONE.ERB", Uint8Array.of(9, 2));
assert.notEqual(
  revisionDigest,
  await readRevision(revisionProvider, [...revisionFiles.keys()]),
);
const revisionCancel = new AbortController();
const stalledRevision = readRevision({
  async readFile() {
    return new Promise(() => {});
  },
}, ["ERB/ONE.ERB"], { signal: revisionCancel.signal });
revisionCancel.abort(new DOMException("cancelled", "AbortError"));
await assert.rejects(
  Promise.race([
    stalledRevision,
    new Promise((_resolve, reject) => setTimeout(() => reject(new Error("revision cancellation hung")), 250)),
  ]),
  (error) => error?.name === "AbortError",
);
let rejectedTaskReads = 0;
let rejectedTaskFailure;
let rejectedTask = false;
const rejectedTaskPaths = Array.from({ length: 16 }, (_value, index) => `ERB/${String(index).padStart(2, "0")}.ERB`);
try {
  await readRevision({
    async readFile(path) {
      rejectedTaskReads += 1;
      if (path === rejectedTaskPaths[0]) return Promise.reject(undefined);
      await new Promise((resolve) => setTimeout(resolve, 50));
      return Uint8Array.of(1);
    },
  }, rejectedTaskPaths);
} catch (error) {
  rejectedTask = true;
  rejectedTaskFailure = error;
}
assert.equal(rejectedTask, true);
assert.equal(rejectedTaskFailure, undefined);
assert.ok(rejectedTaskReads <= 8);

const nativeRevisionAbort = new AbortController();
const nativeRevision = readRevision({
  captureSourceRevision() {
    return new Promise(() => {});
  },
}, ["ERB/MAIN.ERB"], { signal: nativeRevisionAbort.signal });
setTimeout(() => nativeRevisionAbort.abort(new DOMException("cancelled", "AbortError")), 1);
await assert.rejects(
  Promise.race([
    nativeRevision,
    new Promise((_resolve, reject) => setTimeout(() => reject(new Error("native revision cancellation hung")), 250)),
  ]),
  (error) => error?.name === "AbortError",
);

const stalledList = async () => new Promise(() => {});
const inventoryAbort = new AbortController();
const inventoryCancellation = providerInventoryRevision(
  { list: stalledList },
  ["ERB/MAIN.ERB"],
  { signal: inventoryAbort.signal },
);
setTimeout(() => inventoryAbort.abort(new DOMException("cancelled", "AbortError")), 1);
await assert.rejects(
  Promise.race([
    inventoryCancellation,
    new Promise((_resolve, reject) => setTimeout(() => reject(new Error("inventory cancellation hung")), 250)),
  ]),
  (error) => error?.name === "AbortError",
);

const resourceAbort = new AbortController();
const resourceCancellation = providerResourceRevision(
  { list: stalledList },
  { signal: resourceAbort.signal },
);
setTimeout(() => resourceAbort.abort(new DOMException("cancelled", "AbortError")), 1);
await assert.rejects(
  Promise.race([
    resourceCancellation,
    new Promise((_resolve, reject) => setTimeout(() => reject(new Error("resource cancellation hung")), 250)),
  ]),
  (error) => error?.name === "AbortError",
);

const inventoryEntries = new Map([
  ["", [{ path: "ERB", directory: true }]],
  ["ERB", [{ path: "ERB/NESTED", directory: true }]],
  ["ERB/NESTED", []],
]);
const inventoryProvider = {
  async list(path) {
    return inventoryEntries.get(path) ?? [];
  },
};
const emptyInventory = await providerInventoryRevision(inventoryProvider, ["ERB/MAIN.ERB"]);
inventoryEntries.set("ERB/NESTED", [{ path: "ERB/NESTED/NEW.ERD", directory: false }]);
assert.notEqual(
  emptyInventory,
  await providerInventoryRevision(inventoryProvider, ["ERB/MAIN.ERB"]),
);
const cyclicInventory = {
  async list(path) {
    return path ? [{ path: "LOOP", directory: true }] : [{ path: "LOOP", directory: true }];
  },
};
await providerInventoryRevision(cyclicInventory, ["LOOP/MAIN.ERB"]);

let activeInventoryLists = 0;
let maxInventoryLists = 0;
const concurrentInventory = {
  async list(path) {
    activeInventoryLists += 1;
    maxInventoryLists = Math.max(maxInventoryLists, activeInventoryLists);
    await new Promise((resolve) => setTimeout(resolve, path ? (Number(path.slice(3)) % 3) + 1 : 1));
    activeInventoryLists -= 1;
    if (!path) return [
      { path: "emuera.config", directory: false },
      ...Array.from({ length: 16 }, (_value, index) => ({ path: `dir${index}`, directory: true })),
    ];
    return [{ path: `${path}/MAIN.ERB`, directory: false }];
  },
  async readFile() {
    return new TextEncoder().encode("SearchSubdirectory:YES\n");
  },
};
const concurrentInventoryRevision = await providerInventoryRevision(concurrentInventory, []);
assert.ok(maxInventoryLists > 1);
assert.ok(maxInventoryLists <= 8);
assert.equal(concurrentInventoryRevision, await providerInventoryRevision(concurrentInventory, []));

const webdav = new WebDavFileProvider("https://example.test/game/");
assert.deepEqual(webdav.capabilities, { list: true, read: true, write: true, delete: true });
status = 204;
await webdav.deleteFile("sav/save01.sav");
assert.deepEqual(requests.at(-1), {
  url: "https://example.test/game/sav/save01.sav",
  method: "DELETE",
});

status = 404;
await webdav.deleteFile("sav/missing.sav");
const headFallbackFetch = globalThis.fetch;
const headFallbackCalls = [];
globalThis.fetch = async (url, init = {}) => {
  const method = init.method ?? "GET";
  headFallbackCalls.push(method);
  if (init.method === "HEAD") return new Response(null, { status: 405 });
  if (method === "GET") return new Response(Uint8Array.of(1), {
    status: 200,
    headers: { etag: '"fallback"' },
  });
  if (init.method === "DELETE") return new Response(null, { status: 204 });
  throw new Error(`unexpected ${method}`);
};
try {
  await new WebDavFileProvider("https://example.test/fallback/").deleteFile("sav/save01.sav");
  assert.deepEqual(headFallbackCalls, ["HEAD", "GET", "DELETE"]);
} finally {
  globalThis.fetch = headFallbackFetch;
}
status = 403;
await assert.rejects(webdav.deleteFile("sav/locked.sav"), /WebDAV DELETE 403/);

status = 201;
await webdav.writeFileAtomic("ERB/MAIN.ERB", new Uint8Array([1, 2]));
assert.deepEqual(requests.slice(-2).map(({ method }) => method), [undefined, "DELETE"]);
losePutResponse = true;
status = 204;
await assert.rejects(
  webdav.writeFileAtomic("ERB/INITIAL-PUT-FAIL.ERB", new Uint8Array([8])),
  /cleanup incomplete/,
);
losePutResponse = false;
assert.deepEqual(requests.slice(-2).map(({ method }) => method), ["PUT", undefined]);
webdavData = new Uint8Array([3]);
writeTag = '"conditional"';
status = 204;
assert.equal(
  await webdav.writeFileIfUnchanged("ERB/MAIN.ERB", new Uint8Array([4]), new Uint8Array([3])),
  true,
);
assert.deepEqual(conditionalPutHeaders, { "If-Match": '"current"' });
assert.equal(
  await webdav.writeFileIfMissing("sav/brera_quick.brq", Uint8Array.of(5)),
  true,
);
assert.deepEqual(conditionalCreateHeaders, { "If-None-Match": "*" });
webdavData = new Uint8Array([9]);
conditionalPutHeaders = null;
assert.equal(
  await webdav.writeFileIfUnchanged("ERB/MAIN.ERB", new Uint8Array([4]), new Uint8Array([3])),
  false,
);
assert.equal(conditionalPutHeaders, null);
webdavData = null;
writeTag = null;
moveTag = '"owned"';
await webdav.writeFileAtomic("ERB/MAIN.ERB", new Uint8Array([3]));
status = 412;
assert.equal(
  await webdav.restoreFileIfOwned("ERB/MAIN.ERB", new Uint8Array([1]), new Uint8Array([3])),
  false,
);
assert.equal(requests.at(-1).method, "PUT");

const ownedFetch = globalThis.fetch;
let ownedFetches = 0;
globalThis.fetch = async (_url, init = {}) => {
  ownedFetches += 1;
  if (init.method === "PUT") {
    return new Response(null, { status: 204, headers: { etag: '"written"' } });
  }
  return new Response(Uint8Array.of(0), {
    status: 200,
    headers: { etag: '"original"' },
  });
};
try {
  const boundedOwned = new WebDavFileProvider("https://owned.example.test/");
  const oversized = new Uint8Array(16 * 1024 * 1024 + 1);
  const beforeOversized = ownedFetches;
  for (const operation of [
    () => boundedOwned.writeFile("TOO-LARGE.ERB", oversized),
    () => boundedOwned.writeFileAtomic("TOO-LARGE.ERB", oversized),
    () => boundedOwned.writeFileIfMissing("TOO-LARGE.ERB", oversized),
    () => boundedOwned.writeFileIfUnchanged("TOO-LARGE.ERB", oversized, Uint8Array.of(0)),
    () => boundedOwned.restoreFileIfOwned("TOO-LARGE.ERB", oversized, Uint8Array.of(0)),
  ]) {
    await assert.rejects(Promise.resolve().then(operation), /exceeds byte limit/);
  }
  assert.equal(ownedFetches, beforeOversized);

  for (let index = 0; index < 17; index += 1) {
    assert.equal(
      await boundedOwned.writeFileIfUnchanged(
        `OWNED-${index}.ERB`,
        Uint8Array.of(index + 1),
        Uint8Array.of(0),
      ),
      true,
    );
  }
  const beforeEvictedRestore = ownedFetches;
  assert.equal(
    await boundedOwned.restoreFileIfOwned(
      "OWNED-0.ERB",
      Uint8Array.of(0),
      Uint8Array.of(1),
    ),
    false,
  );
  assert.equal(ownedFetches, beforeEvictedRestore);
  assert.equal(
    await boundedOwned.restoreFileIfOwned(
      "OWNED-16.ERB",
      Uint8Array.of(0),
      Uint8Array.of(17),
    ),
    true,
  );
  const firstSameData = Uint8Array.of(9);
  const latestSameData = Uint8Array.of(9);
  await boundedOwned.writeFileIfUnchanged("SAME.ERB", firstSameData, Uint8Array.of(0));
  await boundedOwned.writeFileIfUnchanged("SAME.ERB", latestSameData, Uint8Array.of(0));
  boundedOwned.releaseFileWriteOwnership("SAME.ERB", firstSameData);
  assert.equal(
    await boundedOwned.restoreFileIfOwned("SAME.ERB", Uint8Array.of(0), latestSameData),
    true,
  );
  const releasedData = Uint8Array.of(2);
  await boundedOwned.writeFileIfUnchanged(
    "RELEASED.ERB",
    releasedData,
    Uint8Array.of(0),
  );
  boundedOwned.releaseFileWriteOwnership("RELEASED.ERB", releasedData);
  const beforeReleasedRestore = ownedFetches;
  assert.equal(
    await boundedOwned.restoreFileIfOwned(
      "RELEASED.ERB",
      Uint8Array.of(0),
      Uint8Array.of(2),
    ),
    false,
  );
  assert.equal(ownedFetches, beforeReleasedRestore);
} finally {
  globalThis.fetch = ownedFetch;
}

const originalFetch = globalThis.fetch;
const atomicFiles = new Map([
  ["sav/save01.sav", { data: Uint8Array.of(1), etag: '"one"' }],
]);
let atomicRevision = 1;
let race = null;
let omitTemporaryPutEtag = false;
let hangingCleanupBodies = 0;
let hangingCleanupGate;
let hangingCleanupEntered;
let hangingCleanupsFinished;
let committedVerificationSignal = null;
let backupVerificationSignal = null;
let releaseTemporaryPut = null;
let releaseBackupMove = null;
let abortAfterBackupController = null;
let abortAfterBackupWithoutEtag = false;
const nextAtomicTag = () => `"r${atomicRevision += 1}"`;
const atomicPath = (url) => new URL(url).pathname.replace(/^\/game\//, "");
const header = (headers, name) => headers?.[name] ?? headers?.[name.toLowerCase()];
const digest = async (data) => [...new Uint8Array(
  await crypto.subtle.digest("SHA-256", data),
)].map((value) => value.toString(16).padStart(2, "0")).join("");
globalThis.fetch = async (url, init = {}) => {
  const path = atomicPath(url);
  const method = init.method ?? "GET";
  if (abortAfterBackupWithoutEtag && init.signal?.aborted) {
    throw new DOMException("aborted", "AbortError");
  }
  if (method === "MKCOL") return new Response(null, { status: 405 });
  if (method === "HEAD") {
    const file = atomicFiles.get(path);
    if (!file) return new Response(null, { status: 404 });
    const response = new Response(null, { status: 200, headers: { etag: file.etag } });
    if (race === `delete:${path}`) {
      atomicFiles.set(path, { data: Uint8Array.of(9), etag: nextAtomicTag() });
      race = null;
    }
    return response;
  }
  if (method === "GET") {
    if (race === "hang-committed-body" && path === "sav/save01.sav") {
      race = null;
      committedVerificationSignal = init.signal;
      return new Response(new ReadableStream({
        start(controller) {
          init.signal.addEventListener("abort", () => {
            controller.error(new DOMException("aborted", "AbortError"));
          }, { once: true });
        },
      }), { status: 200, headers: { etag: atomicFiles.get(path).etag } });
    }
    if (
      race === "backup-verify-signal" &&
      path.startsWith("sav/save01.sav.brera-") &&
      path.endsWith(".previous")
    ) {
      backupVerificationSignal = init.signal;
      race = null;
    }
    if (hangingCleanupBodies > 0 && path.includes("hang-") && path.endsWith(".previous")) {
      return {
        status: 200,
        ok: true,
        headers: new Headers({ etag: atomicFiles.get(path)?.etag ?? '"missing"' }),
        arrayBuffer: () => {
          hangingCleanupEntered();
          return hangingCleanupGate.then(() => {
            hangingCleanupBodies -= 1;
            if (!hangingCleanupBodies) hangingCleanupsFinished();
            throw new DOMException("aborted", "AbortError");
          });
        },
      };
    }
    if (race === "hang-cleanup-body" && path.endsWith(".previous")) {
      return {
        status: 200,
        ok: true,
        headers: new Headers({ etag: atomicFiles.get(path)?.etag ?? '"missing"' }),
        arrayBuffer: () => new Promise((_resolve, reject) => {
          init.signal?.addEventListener("abort", () => {
            race = null;
            reject(new DOMException("aborted", "AbortError"));
          });
        }),
      };
    }
    if (race === "hang-cleanup" && path.endsWith(".previous")) {
      return new Promise((_resolve, reject) => {
        init.signal?.addEventListener("abort", () => {
          race = null;
          reject(new DOMException("aborted", "AbortError"));
        });
      });
    }
    const file = atomicFiles.get(path);
    return file
      ? new Response(file.data, { status: 200, headers: { etag: file.etag } })
      : new Response(null, { status: 404 });
  }
  if (method === "PUT") {
    const data = new Uint8Array(await new Response(init.body).arrayBuffer());
    const current = atomicFiles.get(path);
    const ifMatch = header(init.headers, "If-Match");
    if (ifMatch && (!current || current.etag !== ifMatch)) return new Response(null, { status: 412 });
    const etag = nextAtomicTag();
    atomicFiles.set(path, { data, etag });
    if (race === "lose-temporary-put" && path.includes(".brera-")) {
      race = null;
      throw new Error("lost temporary PUT response");
    }
    if (race === "temp-verify-mutation" && path.includes(".brera-")) {
      atomicFiles.set(path, { data: Uint8Array.of(5), etag: nextAtomicTag() });
      race = null;
    }
    if (race === "crash-after-temporary-put" && path.includes(".brera-")) {
      race = null;
      return new Promise((resolve) => {
        releaseTemporaryPut = () => resolve(new Response(null, {
          status: current ? 204 : 201,
          headers: { etag },
        }));
      });
    }
    return new Response(null, {
      status: current ? 204 : 201,
      headers: omitTemporaryPutEtag && path.includes(".brera-") ? undefined : { etag },
    });
  }
  if (method === "DELETE") {
    const current = atomicFiles.get(path);
    if (!current) return new Response(null, { status: 404 });
    if (race === "backup-delete-403" && path.endsWith(".previous")) {
      race = null;
      return new Response(null, { status: 403 });
    }
    if (header(init.headers, "If-Match") !== current.etag) return new Response(null, { status: 412 });
    atomicFiles.delete(path);
    return new Response(null, { status: 204 });
  }
  if (method === "MOVE") {
    const destination = atomicPath(header(init.headers, "Destination"));
    if (
      race === "final-move-500" &&
      path.includes(".brera-") &&
      !path.endsWith(".previous") &&
      destination === "sav/save01.sav"
    ) {
      race = null;
      return new Response(null, { status: 500 });
    }
    if (race === `move-source:${path}`) {
      atomicFiles.set(path, { data: Uint8Array.of(8), etag: nextAtomicTag() });
      race = null;
    }
    if (race === "move-temporary" && path.includes(".brera-") && destination === "sav/save01.sav") {
      atomicFiles.set(path, { data: Uint8Array.of(6), etag: nextAtomicTag() });
      race = null;
    }
    const source = atomicFiles.get(path);
    if (!source || (header(init.headers, "If-Match") && source.etag !== header(init.headers, "If-Match"))) {
      return new Response(null, { status: 412 });
    }
    if (race === "move-destination" && destination === "sav/save01.sav") {
      atomicFiles.set(destination, { data: Uint8Array.of(7), etag: nextAtomicTag() });
      race = null;
    }
    if (header(init.headers, "Overwrite") === "F" && atomicFiles.has(destination)) {
      return new Response(null, { status: 412 });
    }
    atomicFiles.delete(path);
    const etag = nextAtomicTag();
    atomicFiles.set(destination, { data: source.data, etag });
    const abortAfterBackup =
      (race === "abort-after-backup" || race === "abort-after-backup-no-etag") &&
      path === "sav/save01.sav" &&
      destination.endsWith(".previous");
    const omitBackupMoveEtag = race === "abort-after-backup-no-etag";
    if (abortAfterBackup) {
      race = null;
      abortAfterBackupWithoutEtag = omitBackupMoveEtag;
      abortAfterBackupController?.abort();
    }
    if (
      race === "crash-after-backup" &&
      path === "sav/save01.sav" &&
      destination.endsWith(".previous")
    ) {
      race = null;
      return new Promise((resolve) => {
        releaseBackupMove = () => resolve(new Response(null, { status: 201, headers: { etag } }));
      });
    }
    if (race === "lose-final-move" && destination === "sav/save01.sav") {
      race = null;
      throw new Error("lost final MOVE response");
    }
    if (race === "lose-final-move-stalled-body" && destination === "sav/save01.sav") {
      race = "hang-committed-body";
      throw new Error("lost final MOVE response");
    }
    return new Response(null, {
      status: 201,
      headers: omitBackupMoveEtag || race === "backup-verify-signal" &&
          path === "sav/save01.sav" &&
          destination.startsWith("sav/save01.sav.brera-") &&
          destination.endsWith(".previous")
        ? undefined
        : { etag },
    });
  }
  return new Response(null, { status: 405 });
};
try {
  const durableIndexedDb = globalThis.indexedDB;
  globalThis.indexedDB = undefined;
  const noJournal = new WebDavFileProvider("https://example.test/game/");
  await assert.rejects(
    noJournal.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)),
    /durable WebDAV cleanup journal is unavailable/,
  );
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(1));
  assert.equal([...atomicFiles.keys()].some((path) => path.includes(".brera-")), false);
  globalThis.indexedDB = durableIndexedDb;

  const atomic = new WebDavFileProvider("https://example.test/game/");
  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  releaseTemporaryPut = null;
  race = "crash-after-temporary-put";
  const queuedAtomic = atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2));
  for (let attempt = 0; attempt < 100 && releaseTemporaryPut === null; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  assert.equal(typeof releaseTemporaryPut, "function");
  const queuedDelete = atomic.deleteFile("sav/save01.sav");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(1));
  releaseTemporaryPut();
  releaseTemporaryPut = null;
  await queuedAtomic;
  await queuedDelete;
  assert.equal(atomicFiles.has("sav/save01.sav"), false);

  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "delete:sav/save01.sav";
  await assert.rejects(atomic.deleteFile("sav/save01.sav"), /precondition failed/);
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(9));

  race = "move-source:sav/save01.sav";
  await assert.rejects(
    atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)),
    /WebDAV MOVE 412/,
  );
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(8));

  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "move-destination";
  await assert.rejects(
    atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)),
    /WebDAV MOVE 412/,
  );
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(7));
  assert.equal([...atomicFiles.keys()].some((path) => path.includes(".brera-")), true);

  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  omitTemporaryPutEtag = true;
  race = "temp-verify-mutation";
  await assert.rejects(
    atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)),
    /cleanup incomplete/,
  );
  omitTemporaryPutEtag = false;
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(1));
  assert.deepEqual(
    [...atomicFiles.values()].find(({ data }) => data[0] === 5)?.data,
    Uint8Array.of(5),
  );

  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "move-temporary";
  await assert.rejects(
    atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)),
    /cleanup incomplete/,
  );
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(1));
  assert.equal([...atomicFiles.keys()].some((path) => path.endsWith(".previous")), false);
  assert.deepEqual(
    [...atomicFiles.values()].find(({ data }) => data[0] === 6)?.data,
    Uint8Array.of(6),
  );

  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "lose-temporary-put";
  await assert.rejects(
    atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)),
    /lost temporary PUT response/,
  );
  assert.equal([...atomicFiles.keys()].some((path) => path.includes(".brera-")), false);

  race = "backup-delete-403";
  await atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2));
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(2));
  const ownedOrphan = [...atomicFiles.keys()].find((path) => path.endsWith(".previous"));
  assert.ok(ownedOrphan);
  for (let attempt = 0; atomicFiles.has(ownedOrphan) && attempt < 30; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.equal(atomicFiles.has(ownedOrphan), false);
  race = null;
  atomicFiles.set("sav/foreign.brera-user.tmp.previous", {
    data: Uint8Array.of(4),
    etag: nextAtomicTag(),
  });
  race = "hang-cleanup-body";
  const reloaded = new WebDavFileProvider("https://example.test/game/");
  await reloaded.writeFile("sav/next.sav", Uint8Array.of(3));
  assert.deepEqual(atomicFiles.get("sav/next.sav")?.data, Uint8Array.of(3));
  for (let attempt = 0; atomicFiles.has(ownedOrphan) && attempt < 20; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  await reloaded.writeFile("sav/next-2.sav", Uint8Array.of(3));
  for (let attempt = 0; atomicFiles.has(ownedOrphan) && attempt < 20; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.equal(atomicFiles.has(ownedOrphan), false);
  assert.deepEqual(atomicFiles.get("sav/foreign.brera-user.tmp.previous")?.data, Uint8Array.of(4));

  const cleanupStore = idbStores.get("brera-webdav-cleanups").get("entries");
  const cleanupProvider = "https://example.test/game/";
  cleanupStore.clear();
  const stalePath = "sav/stale-journal.brera-owned.tmp.previous";
  const staleKey = `${cleanupProvider}\0${stalePath}`;
  const staleEntry = {
    key: staleKey,
    provider: cleanupProvider,
    path: stalePath,
    target: "sav/stale-target.sav",
    etag: "old",
    digest: "old-digest",
    desiredDigest: "desired-digest",
    phase: "committed",
  };
  idbFailNextPut = true;
  const failedStaleSave = await saveWebDavCleanup(staleEntry);
  assert.equal(failedStaleSave.durable, false);
  cleanupStore.set(staleKey, {
    ...staleEntry,
    etag: "cross-tab-new",
    updatedAt: Date.now() * 1_000 + 1_000_000,
  });
  const staleRetry = await saveWebDavCleanup(staleEntry);
  assert.equal(staleRetry.durable, true);
  assert.equal(staleRetry.accepted, false);
  assert.equal(staleRetry.entry.etag, "cross-tab-new");
  assert.equal((await removeWebDavCleanup(staleEntry))?.etag, "cross-tab-new");
  assert.equal(cleanupStore.get(staleKey)?.etag, "cross-tab-new");
  const crossTabJournal = await loadWebDavCleanups(cleanupProvider);
  assert.equal(
    crossTabJournal.entries.find((entry) => entry.key === staleKey)?.etag,
    "cross-tab-new",
    "an older tab-local journal must not override a newer durable record",
  );
  const savedNew = await saveWebDavCleanup({ ...staleRetry.entry, etag: "new" });
  assert.equal(savedNew.durable, true);
  assert.equal(savedNew.accepted, true);
  const savedNewest = await saveWebDavCleanup({ ...savedNew.entry, etag: "newest", phase: "ambiguous" });
  assert.equal(savedNewest.durable, true);
  assert.equal(savedNewest.accepted, true);
  const reloadedJournal = await loadWebDavCleanups(cleanupProvider);
  assert.equal(reloadedJournal.durable, true);
  assert.equal(
    reloadedJournal.entries.find((entry) => entry.key === staleKey)?.etag,
    "newest",
    "a stale volatile journal must not override a newer durable record",
  );
  const retryTarget = "sav/journal-retry-target.sav";
  const retryPath = "sav/journal-retry.brera-owned.tmp.previous";
  const retryData = Uint8Array.of(21);
  const retryDesired = Uint8Array.of(22);
  const retryKey = `${cleanupProvider}\0${retryPath}`;
  atomicFiles.set(retryTarget, { data: retryDesired, etag: nextAtomicTag() });
  atomicFiles.set(retryPath, { data: retryData, etag: nextAtomicTag() });
  cleanupStore.set(retryKey, {
    key: retryKey,
    provider: cleanupProvider,
    path: retryPath,
    target: retryTarget,
    etag: atomicFiles.get(retryPath).etag,
    digest: await digest(retryData),
    desiredDigest: await digest(retryDesired),
    phase: "committed",
  });
  idbFailNextNames.add("brera-webdav-cleanups");
  new WebDavFileProvider(cleanupProvider);
  for (let attempt = 0; atomicFiles.has(retryPath) && attempt < 120; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.equal(atomicFiles.has(retryPath), false, "recovered WebDAV journal was not retried");
  assert.equal(cleanupStore.has(retryKey), false, "retried WebDAV journal was not removed");
  for (let index = 0; index < 3; index += 1) {
    const target = `sav/hang-target-${index}.sav`;
    const path = `sav/hang-${index}.brera-owned.tmp.previous`;
    const original = Uint8Array.of(index);
    const desired = Uint8Array.of(index + 10);
    atomicFiles.set(target, { data: desired, etag: nextAtomicTag() });
    atomicFiles.set(path, { data: original, etag: nextAtomicTag() });
    cleanupStore.set(`${cleanupProvider}\0${path}`, {
      key: `${cleanupProvider}\0${path}`,
      provider: cleanupProvider,
      path,
      target,
      etag: atomicFiles.get(path).etag,
      digest: await digest(original),
      desiredDigest: await digest(desired),
      phase: "committed",
    });
  }
  hangingCleanupBodies = 3;
  let releaseHangingCleanup;
  hangingCleanupGate = new Promise((resolve) => { releaseHangingCleanup = resolve; });
  const cleanupStarted = new Promise((resolve) => { hangingCleanupEntered = resolve; });
  const cleanupsFinished = new Promise((resolve) => { hangingCleanupsFinished = resolve; });
  const delayedCleanup = new WebDavFileProvider("https://example.test/game/");
  try {
    await withDeadline(cleanupStarted, "cleanup body to block");
    await withDeadline(delayedCleanup.writeFile("sav/prompt.sav", Uint8Array.of(9)), "foreground write during blocked cleanup");
    assert.equal(hangingCleanupBodies, 3, "cleanup completed before its gate was released");
    assert.deepEqual(atomicFiles.get("sav/prompt.sav")?.data, Uint8Array.of(9));
  } finally {
    releaseHangingCleanup();
  }
  await withDeadline(cleanupsFinished, "cleanup failures to reach retry");
  for (
    let attempt = 0;
    [...cleanupStore.values()].some((entry) => entry.path.includes("hang-")) && attempt < 160;
    attempt += 1
  ) {
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.equal(
    [...cleanupStore.values()].some((entry) => entry.path.includes("hang-")),
    false,
  );

  cleanupStore.clear();
  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  const preparedTarget = "sav/prepared-target.sav";
  const preparedBackup = "sav/prepared-target.brera-owned.tmp.previous";
  const preparedKey = `${cleanupProvider}\0${preparedBackup}`;
  cleanupStore.set(preparedKey, {
    key: preparedKey,
    provider: cleanupProvider,
    path: preparedBackup,
    target: preparedTarget,
    etag: '"prepared"',
    digest: await digest(Uint8Array.of(4)),
    desiredDigest: await digest(Uint8Array.of(5)),
    phase: "prepared",
  });
  atomicFiles.set(preparedTarget, { data: Uint8Array.of(4), etag: '"target"' });
  new WebDavFileProvider("https://example.test/game/");
  await new Promise((resolve) => setTimeout(resolve, 25));
  assert.ok(cleanupStore.has(preparedKey), "cleanup removed a prepared journal before its backup existed");
  cleanupStore.clear();

  cleanupStore.set(preparedKey, {
    key: preparedKey,
    provider: cleanupProvider,
    path: preparedBackup,
    target: preparedTarget,
    etag: '"prepared"',
    digest: await digest(Uint8Array.of(4)),
    desiredDigest: await digest(Uint8Array.of(5)),
    phase: "prepared",
    owner: "crashed",
    leaseUntil: Date.now() - 1,
  });
  new WebDavFileProvider("https://example.test/game/");
  for (let attempt = 0; cleanupStore.has(preparedKey) && attempt < 20; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  assert.equal(cleanupStore.has(preparedKey), false);

  const recoverTarget = "sav/recover-target.sav";
  const recoverBackup = "sav/recover-target.brera-owned.tmp.previous";
  const recoverKey = `${cleanupProvider}\0${recoverBackup}`;
  const recoverData = Uint8Array.of(6);
  atomicFiles.delete(recoverTarget);
  atomicFiles.set(recoverBackup, { data: recoverData, etag: '"recover"' });
  cleanupStore.set(recoverKey, {
    key: recoverKey,
    provider: cleanupProvider,
    path: recoverBackup,
    target: recoverTarget,
    etag: '"recover"',
    digest: await digest(recoverData),
    desiredDigest: await digest(Uint8Array.of(7)),
    phase: "prepared",
    owner: "crashed",
    leaseUntil: Date.now() - 1,
  });
  new WebDavFileProvider("https://example.test/game/");
  for (let attempt = 0; (!atomicFiles.has(recoverTarget) || cleanupStore.has(recoverKey)) && attempt < 20; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  assert.deepEqual(atomicFiles.get(recoverTarget)?.data, recoverData);
  assert.equal(atomicFiles.has(recoverBackup), false);
  assert.equal(cleanupStore.has(recoverKey), false);

  cleanupStore.set(preparedKey, {
    key: preparedKey,
    provider: cleanupProvider,
    path: preparedBackup,
    target: preparedTarget,
    etag: '"prepared"',
    digest: await digest(Uint8Array.of(4)),
    desiredDigest: await digest(Uint8Array.of(5)),
    phase: "restored",
  });
  atomicFiles.set(preparedTarget, { data: Uint8Array.of(9), etag: '"new-target"' });
  new WebDavFileProvider("https://example.test/game/");
  for (let attempt = 0; cleanupStore.has(preparedKey) && attempt < 20; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  assert.equal(cleanupStore.has(preparedKey), false);

  for (let index = 0; index < 17; index += 1) {
    const path = `sav/ambiguous-${index}.brera-owned.tmp.previous`;
    cleanupStore.set(`${cleanupProvider}\0${path}`, {
      key: `${cleanupProvider}\0${path}`,
      provider: cleanupProvider,
      path,
      target: `sav/ambiguous-target-${index}.sav`,
      etag: '"retained"',
      digest: await digest(Uint8Array.of(index)),
      desiredDigest: await digest(Uint8Array.of(index + 20)),
      phase: "ambiguous",
    });
  }
  idbOpenDelay = 25;
  const capped = new WebDavFileProvider("https://example.test/game/");
  await assert.rejects(capped.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)), (error) =>
    /requires manual recovery/.test(error.message) && /ambiguous-16/.test(error.message)
  );
  idbOpenDelay = 0;
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(1));
  assert.equal([...atomicFiles.keys()].some((path) => path.includes(".brera-")), false);

  cleanupStore.clear();
  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "lose-final-move-stalled-body";
  const stalledWrite = assert.rejects(
    atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)),
    /lost final MOVE response/,
  );
  const queuedWrite = atomic.writeFileAtomic("sav/next.sav", Uint8Array.of(3));
  let deadline;
  try {
    await Promise.race([
      Promise.all([stalledWrite, queuedWrite]),
      new Promise((_resolve, reject) => {
        deadline = setTimeout(() => reject(new Error("atomic write queue stalled")), 5_000);
      }),
    ]);
  } finally {
    clearTimeout(deadline);
  }
  assert.equal(committedVerificationSignal?.aborted, true);
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(2));
  assert.deepEqual(atomicFiles.get("sav/next.sav")?.data, Uint8Array.of(3));

  cleanupStore.clear();
  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "crash-after-temporary-put";
  const crashedTemporary = new WebDavFileProvider("https://example.test/game/");
  const temporaryWrite = crashedTemporary.writeFileAtomic("sav/save01.sav", Uint8Array.of(2));
  let temporaryOrphan = "";
  for (let attempt = 0; !temporaryOrphan && attempt < 20; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    temporaryOrphan = [...atomicFiles.keys()].find((path) => path.endsWith(".tmp")) ?? "";
  }
  assert.ok(temporaryOrphan);
  new WebDavFileProvider("https://example.test/game/");
  await new Promise((resolve) => setTimeout(resolve, 25));
  assert.equal(atomicFiles.has(temporaryOrphan), true);
  const temporaryRecord = [...cleanupStore.values()].find((entry) => entry.path === temporaryOrphan);
  assert.ok(temporaryRecord);
  releaseTemporaryPut?.();
  await temporaryWrite;

  cleanupStore.clear();
  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "crash-after-backup";
  const crashed = new WebDavFileProvider("https://example.test/game/");
  const backupWrite = crashed.writeFileAtomic("sav/save01.sav", Uint8Array.of(2));
  for (let attempt = 0; atomicFiles.has("sav/save01.sav") && attempt < 10; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  assert.equal(atomicFiles.has("sav/save01.sav"), false);
  assert.equal([...atomicFiles.keys()].some((path) => path.endsWith(".previous")), true);
  new WebDavFileProvider("https://example.test/game/");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(atomicFiles.has("sav/save01.sav"), false);
  assert.equal([...atomicFiles.keys()].some((path) => path.endsWith(".previous")), true);
  releaseBackupMove?.();
  await backupWrite;

  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  const backupSignalController = new AbortController();
  race = "backup-verify-signal";
  await atomic.writeFileAtomic(
    "sav/save01.sav",
    Uint8Array.of(2),
    backupSignalController.signal,
  );
  assert.ok(backupVerificationSignal);

  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  abortAfterBackupController = new AbortController();
  race = "abort-after-backup";
  await assert.rejects(
    atomic.writeFileAtomic(
      "sav/save01.sav",
      Uint8Array.of(2),
      abortAfterBackupController.signal,
    ),
    { name: "AbortError" },
  );
  abortAfterBackupController = null;
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(1));
  assert.equal([...atomicFiles.keys()].some((path) => path.includes(".brera-")), false);

  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "final-move-500";
  await assert.rejects(
    atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2)),
    /WebDAV MOVE 500/,
  );
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(1));
  assert.equal([...atomicFiles.keys()].some((path) => path.endsWith(".previous")), false);

  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  abortAfterBackupController = new AbortController();
  race = "abort-after-backup-no-etag";
  await assert.rejects(
    atomic.writeFileAtomic(
      "sav/save01.sav",
      Uint8Array.of(2),
      abortAfterBackupController.signal,
    ),
    { name: "AbortError" },
  );
  abortAfterBackupController = null;
  abortAfterBackupWithoutEtag = false;
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(1));
  assert.equal([...atomicFiles.keys()].some((path) => path.includes(".brera-")), false);

  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  race = "lose-final-move";
  await atomic.writeFileAtomic("sav/save01.sav", Uint8Array.of(2));
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(2));
  assert.equal([...atomicFiles.keys()].some((path) => path.includes(".brera-")), false);

  cleanupStore.clear();
  atomicFiles.clear();
  atomicFiles.set("sav/save01.sav", { data: Uint8Array.of(1), etag: nextAtomicTag() });
  releaseTemporaryPut = null;
  race = "crash-after-temporary-put";
  const crossContextFirst = new WebDavFileProvider("https://example.test/game/");
  const { WebDavFileProvider: CrossContextWebDavFileProvider } = await import(
    `${pathToFileURL(outfile).href}?webdav-cross-context-${Date.now()}`
  );
  const crossContextSecond = new CrossContextWebDavFileProvider("https://example.test/game/");
  const crossContextFirstWrite = crossContextFirst.writeFileAtomic(
    "sav/save01.sav",
    Uint8Array.of(2),
  );
  for (let attempt = 0; !releaseTemporaryPut && attempt < 20; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  assert.ok(releaseTemporaryPut);
  const crossContextSecondWrite = crossContextSecond.writeFileAtomic(
    "sav/save01.sav",
    Uint8Array.of(3),
  );
  await new Promise((resolve) => setTimeout(resolve, 25));
  assert.equal([...atomicFiles.keys()].filter((path) => path.endsWith(".tmp")).length, 1);
  releaseTemporaryPut();
  await Promise.all([crossContextFirstWrite, crossContextSecondWrite]);
  assert.deepEqual(atomicFiles.get("sav/save01.sav")?.data, Uint8Array.of(3));
  assert.equal([...atomicFiles.keys()].some((path) => path.includes(".brera-")), false);
} finally {
  globalThis.fetch = originalFetch;
}

const inventoryRequests = [];
const relevantInventory = new Map([
  ["", [
    { path: "ERB", directory: true },
    { path: "CSV", directory: true },
    { path: "ERH", directory: true },
    { path: "sav", directory: true },
    { path: ".git", directory: true },
    { path: "node_modules", directory: true },
    { path: "resources", directory: true },
    { path: "Scripts", directory: true },
  ]],
  ["ERB", [{ path: "ERB/cover.png", directory: false }]],
  ["CSV", []],
  ["ERH", []],
  ["resources", [{ path: "resources/cover.png", directory: false }]],
  ["Scripts", []],
]);
const relevantProvider = {
  async list(path) {
    inventoryRequests.push(path);
    return relevantInventory.get(path) ?? [];
  },
};
const relevantEmpty = await providerInventoryRevision(relevantProvider, []);
assert.deepEqual(inventoryRequests.sort(), ["", "CSV", "ERB"]);
for (const path of ["ERB/erb", "ERB/emuera.config"]) {
  relevantInventory.set("ERB", [{ path, directory: false }]);
  assert.equal(relevantEmpty, await providerInventoryRevision(relevantProvider, []));
}
relevantInventory.set("ERB", [{ path: "ERB/NEW.ERB", directory: false }]);
assert.notEqual(relevantEmpty, await providerInventoryRevision(relevantProvider, []));
relevantInventory.set("ERB", [{ path: "ERB/cover.png", directory: false }]);
{
  const config = new TextEncoder().encode("SearchSubdirectory:NO\n");
  let reads = 0;
  const provider = {
    async list(path) { return path ? [] : [{ path: "emuera.config", directory: false }]; },
    async readFile() { reads++; return config; },
  };
  await providerInventoryRevision(provider, []);
  const receipt = { kind: "files", files: [{ path: "emuera.config", digest: await digestBytes(config) }] };
  await providerInventoryRevision(provider, [], {}, receipt);
  assert.equal(reads, 1);
  await providerInventoryRevision(provider, [], {}, { kind: "files", files: [{ path: "emuera.config", digest: "changed" }] });
  assert.equal(reads, 2);
}
relevantInventory.set("CSV", [{ path: "CSV/NEW.CSV", directory: false }]);
assert.notEqual(relevantEmpty, await providerInventoryRevision(relevantProvider, []));
relevantInventory.set("CSV", []);
relevantInventory.set("resources", [{ path: "resources/replaced.png", directory: false }]);
assert.equal(relevantEmpty, await providerInventoryRevision(relevantProvider, []));
relevantInventory.set("Scripts", [{ path: "Scripts/NEW.ERB", directory: false }]);
assert.equal(relevantEmpty, await providerInventoryRevision(relevantProvider, []));
relevantInventory.set("", [...relevantInventory.get(""), { path: "debug", directory: true }]);
relevantInventory.set("debug", [{ path: "debug/ADDED.ERB", directory: false }]);
assert.equal(relevantEmpty, await providerInventoryRevision(relevantProvider, []));
for (const name of ["default.config", "fixed.config"]) {
  relevantInventory.set("CSV", [{ path: `CSV/${name}`, directory: false }]);
  assert.notEqual(relevantEmpty, await providerInventoryRevision(relevantProvider, []));
}
relevantInventory.set("", [{ path: "Scripts", directory: true }]);
const withoutStandardRoots = await providerInventoryRevision(relevantProvider, []);
relevantInventory.set("Scripts", []);
assert.equal(withoutStandardRoots, await providerInventoryRevision(relevantProvider, []));
relevantProvider.readFile = async () => new TextEncoder().encode("SearchSubdirectory:YES\n");
relevantInventory.set("", [{ path: "Scripts", directory: true }, { path: "emuera.config", directory: false }]);
const recursiveEmpty = await providerInventoryRevision(relevantProvider, []);
relevantInventory.set("Scripts", [{ path: "Scripts/NEW.ERB", directory: false }]);
assert.notEqual(recursiveEmpty, await providerInventoryRevision(relevantProvider, []));

{
  const encoder = new TextEncoder();
  let extra = [];
  let rootExtra = [];
  const base = {
    kind: "http",
    identity: "physical-name-base",
    writable: false,
    capabilities: { list: true, read: true, write: false, delete: false },
    async list(path) {
      if (!path) return [{ path: "ERB", directory: true }, { path: "emuera.config", directory: false }, ...rootExtra];
      if (path === "ERB") return [{ path: "ERB/MAIN.ERB", directory: false }, ...extra];
      return [];
    },
    async readFile(path) {
      if (path === "emuera.config") return encoder.encode("SearchSubdirectory:NO\n");
      if (path === "ERB/MAIN.ERB") return encoder.encode("@MAIN\nRETURN\n");
      return null;
    },
  };
  const extension = { ...base, identity: "physical-name-extension", async list() { return []; }, async readFile() { return null; } };
  const initial = await providerInventoryRevision(base, ["ERB/MAIN.ERB"]);
  rootExtra = [{ path: "OTHER\\DATA", directory: true, literalBackslash: true }];
  assert.equal(await providerInventoryRevision(base, ["ERB/MAIN.ERB"]), initial);
  rootExtra = [];
  extra = [{ path: "ERB/notes\\ignored.txt", directory: false, literalBackslash: true }];
  assert.equal(await providerInventoryRevision(base, ["ERB/MAIN.ERB"]), initial);
  for (const name of ["EXTRA\\HIDDEN.ERB", "..\\HIDDEN.ERB"]) {
    extra = [{ path: `ERB/${name}`, directory: false, literalBackslash: true }];
    assert.notEqual(await providerInventoryRevision(base, ["ERB/MAIN.ERB"]), initial);
    for (const baseFirst of [false, true]) {
      const overlay = new OverlayFileProvider(base, extension, `physical-${baseFirst}`, baseFirst);
      assert.ok((await overlay.list("ERB")).some((entry) => entry.path === `ERB/${name}` && entry.literalBackslash));
      await assert.rejects(scanProviderBundleSnapshot(overlay, { captureInventory: false }), /filename contains a backslash.*Rename/);
    }
  }
  extra = [{ path: "ERB/EXTRA\\STUFF", directory: true, literalBackslash: true }];
  assert.notEqual(await providerInventoryRevision(base, ["ERB/MAIN.ERB"]), initial);
  extra = [{ path: "ERB/regular\\path.ERB", directory: false }];
  assert.ok((await new OverlayFileProvider(base, extension, "virtual-physical", true).list("ERB")).some((entry) => entry.path === "ERB/regular/path.ERB" && !entry.literalBackslash));

  let recursive = false;
  let invalidDirectory = false;
  const loose = {
    ...base,
    async list(path) {
      if (path) return [];
      return [{ path: "emuera.config", directory: false }, { path: "MAIN.ERB", directory: false }, ...(invalidDirectory ? [{ path: "bad%FF", directory: true, invalidUtf8: true }] : [])];
    },
    async readFile(path) {
      return path === "emuera.config" ? encoder.encode(`SearchSubdirectory:${recursive ? "YES" : "NO"}\n`) : encoder.encode("@MAIN\nRETURN\n");
    },
  };
  const nonrecursive = await providerInventoryRevision(loose, ["MAIN.ERB"]);
  invalidDirectory = true;
  assert.equal(await providerInventoryRevision(loose, ["MAIN.ERB"]), nonrecursive);
  recursive = true;
  const recursiveWithDirectory = await providerInventoryRevision(loose, ["MAIN.ERB"]);
  invalidDirectory = false;
  assert.notEqual(await providerInventoryRevision(loose, ["MAIN.ERB"]), recursiveWithDirectory);
}

const resourceEntries = new Map([
  ["", [
    { path: "resources", directory: true },
    { path: "sound", directory: true },
    { path: "font", directory: true },
    { path: "sav", directory: true },
  ]],
  ["resources", [
    { path: "resources/sprites.csv", directory: false },
    { path: "resources/face.png", directory: false },
    { path: "resources/private", directory: true },
  ]],
  ["resources/private", [{ path: "resources/private/ignored.png", directory: false }]],
  ["sound", [{ path: "sound/theme.ogg", directory: false }]],
  ["font", [{ path: "font/project.ttf", directory: false }]],
  ["sav", [{ path: "sav/ignored.png", directory: false }]],
]);
const resourceBytes = new Map([
  ["resources/sprites.csv", Uint8Array.of(1)],
  ["resources/face.png", Uint8Array.of(2)],
  ["sound/theme.ogg", Uint8Array.of(3)],
  ["font/project.ttf", Uint8Array.of(4)],
  ["sav/ignored.png", Uint8Array.of(5)],
]);
const resourceRequests = [];
const resourceProvider = {
  async list(path) {
    resourceRequests.push(path);
    return resourceEntries.get(path) ?? [];
  },
  async readFile(path) {
    return resourceBytes.get(path) ?? null;
  },
};
const resourceRevision = await providerResourceRevision(resourceProvider);
assert.deepEqual(resourceRequests.sort(), ["", "font", "resources", "sound"]);
const replayBundle = { profile: "emuEe", sources: [{ path: "MAIN.ERB", text: "@SYSTEM_TITLE\nRETURN\n", layer: 0 }] };
const replayResourceFingerprint = await runtimeProjectFingerprint(replayBundle, resourceProvider, null);
const verifiedInventory = await providerResourceInventory(resourceProvider);
{
  let modified = 1;
  let data = Uint8Array.of(5);
  let reads = 0;
  const local = {
    kind: "local",
    async list(path) {
      return path === "" ? [{ path: "resources", directory: true }] : [{ path: "resources/a.png", directory: false }];
    },
    async openFile() {
      const file = new File([data], "a.png", { lastModified: modified });
      const read = file.arrayBuffer.bind(file);
      file.arrayBuffer = () => { reads++; return read(); };
      return file;
    },
    async readFile() { return data.slice(); },
  };
  const localResources = { files: new WeakMap() };
  const first = await providerResourceRevision(local, { localResources });
  assert.equal(first, await providerResourceRevision(local, { localResources }));
  assert.equal(reads, 1);
  data = Uint8Array.of(6);
  assert.notEqual(first, await providerResourceRevision(local));
  modified++;
  assert.notEqual(first, await providerResourceRevision(local, { localResources }));
  assert.equal(reads, 2);
}
resourceRequests.length = 0;
const verifiedFingerprint = await runtimeProjectFingerprintWithInventory(replayBundle, resourceProvider, null, {}, verifiedInventory);
assert.equal(verifiedFingerprint.fingerprint, replayResourceFingerprint);
assert.equal(verifiedFingerprint.inventory, verifiedInventory);
assert.deepEqual(resourceRequests, []);
resourceBytes.set("sav/ignored.png", Uint8Array.of(6));
assert.equal(resourceRevision, await providerResourceRevision(resourceProvider));
assert.equal(replayResourceFingerprint, await runtimeProjectFingerprint(replayBundle, resourceProvider, null));
resourceBytes.set("resources/face.png", Uint8Array.of(7));
assert.notEqual(resourceRevision, await providerResourceRevision(resourceProvider));
assert.notEqual(replayResourceFingerprint, await runtimeProjectFingerprint(replayBundle, resourceProvider, null));
resourceEntries.set("sound", [
  { path: "sound/theme.ogg", directory: false },
  { path: "sound/updated.wav", directory: false },
]);
resourceBytes.set("sound/updated.wav", Uint8Array.of(8));
assert.notEqual(resourceRevision, await providerResourceRevision(resourceProvider));

const resourceLimitEntries = (count) => Array.from(
  { length: count },
  (_value, index) => ({ path: `resources/item-${index}.png`, directory: false }),
);
const resourceLimitProvider = {
  async list(path) {
    return path === "" ? [{ path: "resources", directory: true }] : resourceLimitEntries(2_049);
  },
  async readFile() {
    return Uint8Array.of(0);
  },
};
await providerResourceRevision(resourceLimitProvider);
resourceLimitProvider.list = async (path) =>
  path === "" ? [{ path: "resources", directory: true }] : resourceLimitEntries(4_097);
await assert.rejects(
  providerResourceRevision(resourceLimitProvider),
  /resource inventory exceeds file limit/,
);
await assert.rejects(
  providerResourceRevision({
    async list(path) {
      return path === "" ? [{ path: "resources", directory: true }] : [
        { path: "resources/large.png", directory: false },
      ];
    },
    async readFile() {
      return { byteLength: MAX_RESOURCE_BYTES + 1 };
    },
  }),
  /resource revision exceeds byte limit/,
);

{
  const started = [];
  const lateProgress = [];
  let updates = 0;
  let rejected = false;
  await providerInventoryRevision({
    async list(path, _signal, progress) {
      if (!path) return [
        { path: "emuera.config", directory: false },
        ...Array.from({ length: 20 }, (_, index) => ({ path: `dir-${index.toString().padStart(2, "0")}`, directory: true })),
      ];
      started.push(path);
      lateProgress.push(progress);
      if (path === "dir-00") throw undefined;
      return new Promise(() => {});
    },
    async readFile() {
      return new TextEncoder().encode("SearchSubdirectory:YES\n");
    },
  }, [], { onProgress: () => { updates += 1; } }).catch((error) => {
    rejected = true;
    assert.equal(error, undefined);
  });
  assert.equal(rejected, true);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(started.length > 1 && started.length <= 8);
  const beforeLate = updates;
  for (const progress of lateProgress) progress?.(1);
  assert.equal(updates, beforeLate);
}

{
  const files = new Map([
    ["resources/a.png", Uint8Array.of(1)],
    ["resources/b.png", Uint8Array.of(2)],
  ]);
  const base = mapProvider("revision-lock-base", files, true);
  let release;
  let entered;
  let enteredThird;
  let started = 0;
  let hold = true;
  const gate = new Promise((resolve) => { release = resolve; });
  const bothStarted = new Promise((resolve) => { entered = resolve; });
  const thirdStarted = new Promise((resolve) => { enteredThird = resolve; });
  base.captureFileRevision = async (paths, options) => {
    const data = await base.readFile(paths[0]);
    if (hold && ++started === 2) entered();
    if (hold && started === 3) enteredThird();
    if (hold) await gate;
    options.onProgress?.(data?.byteLength ?? 0);
    return [{ path: paths[0], digest: data ? await digestBytes(data) : "missing" }];
  };
  const extension = mapProvider("revision-lock-extension", new Map(), false);
  const overlay = new OverlayFileProvider(base, extension, "revision-lock");
  const peer = new OverlayFileProvider(base, extension, "revision-lock");
  const reading = overlay.captureFileRevision(["resources/a.png", "resources/b.png"]);
  await withDeadline(bothStarted, "concurrent overlay resource reads");
  const controller = new AbortController();
  let lateProgress = 0;
  const cancelled = overlay.captureFileRevision(["resources/b.png"], {
    signal: controller.signal,
    onProgress: () => { lateProgress += 1; },
  });
  await withDeadline(thirdStarted, "cancellable overlay resource read");
  controller.abort();
  await assert.rejects(cancelled, { name: "AbortError" });
  let written = false;
  const writing = peer.writeFile("resources/a.png", Uint8Array.of(9)).then(() => { written = true; });
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.equal(written, false);
  hold = false;
  release();
  const before = await withDeadline(reading, "overlay resource reads");
  await withDeadline(writing, "overlay resource write");
  assert.equal(lateProgress, 0);
  const after = await overlay.captureFileRevision(["resources/a.png", "resources/b.png"]);
  assert.notEqual(before[0].digest, after[0].digest);
  assert.equal(before[1].digest, after[1].digest);
}

{
  const files = new Map([["resources/a.png", Uint8Array.of(1)], ["resources/b.png", Uint8Array.of(2)]]);
  const base = mapProvider("written-revision-base", files, true);
  const read = base.readFile;
  let release;
  let started;
  let count = 0;
  let hold = false;
  const gate = new Promise((resolve) => { release = resolve; });
  const bothStarted = new Promise((resolve) => { started = resolve; });
  base.readFile = async (path, signal, progress) => {
    if (hold) {
      if (++count === 2) started();
      await gate;
    }
    const data = await read(path, signal);
    if (data) progress?.(data.byteLength);
    return data;
  };
  const extension = mapProvider("written-revision-extension", new Map(), false);
  const overlay = new OverlayFileProvider(base, extension, "written-revision");
  const peer = new OverlayFileProvider(base, extension, "written-revision");
  await overlay.writeFile("resources/a.png", Uint8Array.of(1));
  await overlay.writeFile("resources/b.png", Uint8Array.of(2));
  hold = true;
  let progress = 0;
  const reading = overlay.captureFileRevision(["resources/a.png", "resources/b.png"], { onProgress: (bytes) => { progress += bytes; } });
  await withDeadline(bothStarted, "concurrent written resource reads");
  let written = false;
  const writing = peer.writeFile("resources/a.png", Uint8Array.of(9)).then(() => { written = true; });
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.equal(written, false);
  hold = false;
  release();
  const before = await withDeadline(reading, "written resource reads");
  await withDeadline(writing, "written resource update");
  assert.equal(progress, 2);
  const after = await overlay.captureFileRevision(["resources/a.png", "resources/b.png"]);
  assert.notEqual(before[0].digest, after[0].digest);
  assert.equal(before[1].digest, after[1].digest);
}

{
  const originalFetch = globalThis.fetch;
  let requests = [];
  let override = false;
  globalThis.fetch = async (input, options = {}) => {
    const { pathname } = new URL(String(input));
    if (pathname === "/receipts-base/" || pathname === "/receipts-extension/") {
      return new Response('<a href="resources/">resources</a>');
    }
    if (pathname === "/receipts-base/resources/") {
      return new Response('<a href="a.png">a</a><a href="b.png">b</a>');
    }
    if (pathname === "/receipts-extension/resources/") return new Response(override ? '<a href="a.png">a</a>' : "");
    assert.match(pathname, /^\/receipts-(?:base|extension)\/resources\/[ab]\.png$/);
    const etag = `"${pathname}"`;
    const conditional = options.headers?.["If-None-Match"] === etag;
    requests.push({ pathname, conditional });
    return conditional
      ? new Response(null, { status: 304, headers: { etag } })
      : new Response(pathname.startsWith("/receipts-extension/") ? Uint8Array.of(9) : Uint8Array.of(1, 2, 3), { headers: { etag } });
  };
  try {
    const base = new HttpFileProvider("https://review.invalid/receipts-base/");
    const extension = new HttpFileProvider("https://review.invalid/receipts-extension/");
    const overlay = new OverlayFileProvider(base, extension, "receipt-size");
    const direct = await providerResourceInventory(base);
    assert.equal(requests.length, 2);
    requests = [];
    const layered = await providerResourceInventory(overlay);
    assert.equal(layered.revision, direct.revision);
    assert.deepEqual(layered.files.map((file) => file.bytes), [3, 3]);
    assert.equal(requests.length, 2);
    assert.ok(requests.every((request) => request.conditional));
    override = true;
    requests = [];
    overlay.invalidate();
    const changed = await providerResourceInventory(overlay);
    assert.notEqual(changed.revision, layered.revision);
    assert.deepEqual(changed.files.map((file) => file.bytes), [1, 3]);
    assert.deepEqual(requests.find((request) => request.pathname.endsWith("/a.png")), {
      pathname: "/receipts-extension/resources/a.png",
      conditional: false,
    });
  } finally {
    globalThis.fetch = originalFetch;
  }
}

{
  const reader = new OverlayStateReader();
  const opens = idbOpenCount;
  const read = () => loadOverlayStatePaths("reader-test", ["resources/a"], reader);
  await Promise.all([read(), read(), read()]);
  assert.equal(idbOpenCount - opens, 1);
  idbLastDatabase.get("brera-overlay-states").onversionchange({});
  await read();
  assert.equal(idbOpenCount - opens, 2);
  const unexpectedClose = idbLastDatabase.get("brera-overlay-states");
  unexpectedClose.close();
  unexpectedClose.onclose();
  await read();
  assert.equal(idbOpenCount - opens, 3);
  const stale = idbLastDatabase.get("brera-overlay-states");
  stale.close();
  await read();
  assert.equal(idbOpenCount - opens, 4);
  reader.close();
  await assert.rejects(read(), { name: "AbortError" });
}

{
  const reader = new OverlayStateReader();
  idbOpenDelay = 20;
  try {
    const closes = idbCloseCount;
    const reading = loadOverlayStatePaths("reader-test", ["resources/a"], reader);
    reader.close();
    await assert.rejects(reading, { name: "AbortError" });
    assert.ok(idbCloseCount > closes);
  } finally {
    idbOpenDelay = 0;
  }
}

{
  const data = Uint8Array.of(1, 2, 3, 4, 5, 6, 7, 8);
  const digest = await digestBytes(data);
  let receiptReads = 0;
  let rawReads = 0;
  const base = {
    ...mapProvider("receipt-only-base", new Map([["resources/a", data]]), true),
    async list(path) {
      return path ? [{ path: "resources/a", directory: false }] : [{ path: "resources", directory: true }];
    },
    async readFile() { rawReads += 1; return data.slice(); },
    async readFileWithReceipt(_path, options) {
      receiptReads += 1;
      options.onProgress?.(1);
      return { data: options.expectedDigest === digest ? null : data.slice(), digest };
    },
  };
  const extension = mapProvider("receipt-only-extension", new Map(), false);
  const overlay = new OverlayFileProvider(base, extension, "receipt-only");
  const first = await providerResourceInventory(overlay);
  const second = await providerResourceInventory(overlay);
  assert.deepEqual(first.files.map((file) => file.bytes), [8]);
  assert.equal(second.revision, first.revision);
  assert.deepEqual(second.files.map((file) => file.bytes), [8]);
  assert.equal(receiptReads, 2);
  assert.equal(rawReads, 0);

  const partial = {
    ...base,
    identity: "partial-revision-base",
    async captureFileRevision(paths, options) {
      options.onProgress?.(1);
      return paths.map((path) => ({ path, digest }));
    },
  };
  const partialOverlay = new OverlayFileProvider(partial, extension, "partial-revision");
  const inventory = await providerResourceInventory(partialOverlay);
  assert.deepEqual(inventory.files.map((file) => file.bytes), [8]);
  assert.equal(rawReads, 1);
}

{
  const calls = new Map();
  const fixture = (identity, files) => ({
    ...mapProvider(identity, files, false),
    async list(path) {
      const key = `${identity}/${path}`;
      calls.set(key, (calls.get(key) ?? 0) + 1);
      if (!path) return [{ path: "resources", directory: true }];
      return [...files.keys()].map((name) => ({ path: name, directory: false }));
    },
  });
  const baseFiles = new Map(Array.from({ length: 120 }, (_, i) => [`resources/base${i}.png`, Uint8Array.of(i)]));
  const extFiles = new Map(Array.from({ length: 120 }, (_, i) => [`resources/ext${i}.png`, Uint8Array.of(i)]));
  const base = fixture("inventory-cache-base", baseFiles);
  const ext = fixture("inventory-cache-ext", extFiles);
  const overlay = new OverlayFileProvider(base, ext, "inventory-cache");
  const first = await providerResourceInventory(overlay);
  assert.equal(first.files.length, 240);
  assert.ok((calls.get("inventory-cache-ext/resources") ?? 0) <= 4);
  extFiles.set("resources/base1.png", Uint8Array.of(222));
  const nestedFiles = new Map([["resources/base2.png", Uint8Array.of(223)]]);
  const nested = new OverlayFileProvider(overlay, fixture("inventory-cache-top", nestedFiles), "inventory-cache-top");
  const selected = await nested.captureFileRevision(["resources/base1.png", "resources/base2.png"]);
  assert.deepEqual(selected.map(({ digest }) => digest), [
    await digestBytes(Uint8Array.of(222)),
    await digestBytes(Uint8Array.of(223)),
  ]);
  const baseFirst = new OverlayFileProvider(base, ext, "inventory-cache-base-first", true);
  const [preferred] = await baseFirst.captureFileRevision(["resources/base1.png"]);
  assert.equal(preferred.digest, await digestBytes(Uint8Array.of(1)));
  const names = new Map([["resources/case.png", Uint8Array.of(4)], ["resources/CASE.png", Uint8Array.of(5)]]);
  const cases = fixture("inventory-cache-cases", names);
  cases.readFile = async (path) => names.get(path) ?? null;
  const caseOverlay = new OverlayFileProvider(base, cases, "inventory-cache-cases");
  const exact = await caseOverlay.captureFileRevision(["resources/case.png", "resources/CASE.png"]);
  assert.deepEqual(exact.map(({ digest }) => digest), [await digestBytes(Uint8Array.of(4)), await digestBytes(Uint8Array.of(5))]);
  await assert.rejects(caseOverlay.captureFileRevision(["resources/Case.png"]), /ambiguous case-insensitive matches/);
  extFiles.set("resources/new.png", Uint8Array.of(3));
  extFiles.delete("resources/ext0.png");
  const second = await providerResourceInventory(overlay);
  assert.notEqual(first.revision, second.revision);
  assert.ok(second.files.some(({ path }) => path === "resources/new.png"));
  assert.ok(!second.files.some(({ path }) => path === "resources/ext0.png"));
}

console.log("provider ok");
} finally {
  await rm(directory, { recursive: true, force: true });
}
