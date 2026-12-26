import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";

const outfile = "build/runtime/compile-cache-lifecycle-test.mjs";
await build({
  stdin: {
    contents: [
      'export { RuntimeSession, hotReloadRuntime, snapshotRuntime, restoreRuntime, startAsyncRuntimeTask, compileArtifactLimit } from "./web/runtime/controller.ts";',
      'export { AdaptiveTaskPool } from "./web/runtime/async-pool.ts";',
      'export { CompileArtifactCache } from "./web/runtime/compile-cache.ts";',
      'export { hashSourceChunk, sourceChunk } from "./web/runtime/compile-source-transfer.ts";',
      'export { PROTOCOL_VERSION, decodePacket, encodePacket } from "./web/runtime/protocol.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
  },
  outfile,
  bundle: true,
  format: "esm",
  platform: "node",
  define: { __BRERA_CORE_HASH__: '"cache-lifecycle-test"' },
});

let api;
const artifacts = [];
let reloadOutcome = "compileFailed";
const metadata = {
  artifact: null, cacheHit: false,
  consoleDisplay: {
    windowX: 760, windowY: 480, fontSize: 18, lineHeight: 19,
    sizableWindow: true, buttonWrap: false, legacyLinefeed: false,
    maxLog: 5000, useMouse: true, useKeyMacro: true, fontName: "",
    drawLineString: "-", foregroundColor: 0xffffff, backgroundColor: 0,
  },
  diagnostics: [], skippedFunctions: [], sourceOrder: [],
  stats: { sourceCount: 0, sourceBytes: 0n, functionCount: 0,
    callableFunctions: 0, skippedFunctions: 0, instructionCount: 0 },
};

class FakeWorker {
  constructor() {
    queueMicrotask(() => this.onmessage?.({ data: { type: "workerReady", protocol: api.PROTOCOL_VERSION } }));
  }

  postMessage(message) {
    if (!(message.packet instanceof ArrayBuffer)) return;
    const request = api.decodePacket(new Uint8Array(message.packet)).request;
    let response;
    switch (request.type) {
      case "loadStreamed":
        response = { ...metadata, type: "loaded" };
        break;
      case "reloadStreamed":
        if (reloadOutcome === "reloadRejected") {
          response = { ...metadata, type: reloadOutcome, reason: "incompatible", issues: [] };
          break;
        }
        if (reloadOutcome === "reloadPrepared") {
          response = { ...metadata, type: reloadOutcome, transactionId: 1 };
          break;
        }
        response = { type: "compileFailed", sourceOrder: [0], diagnostics: [{ severity: "error",
          code: "E_TEST_RELOAD", message: "rejected reload",
          span: { source: 0, line: 1, column: 1, length: 1 } }] };
        break;
      case "reloadCommit":
        response = { type: "reloadCommitted" };
        break;
      case "reloadFinalize":
        response = { type: "reloadFinalized" };
        break;
      case "run":
        response = { type: "event", event: { type: "halt", result: 0n } };
        break;
      case "initializeHostVariables":
        response = { type: "hostVariablesInitialized" };
        break;
      case "artifact":
        if (request.part === 0) artifacts.push(request.cacheIdentity);
        response = { type: "bytes", data: request.part === 0 ? Uint8Array.of(1, 2, 3) : new Uint8Array() };
        break;
      case "snapshot":
        response = { type: "bytes", data: Uint8Array.of(4, 5, 6) };
        break;
      case "restore":
        response = { type: "restored", event: { type: "halt", result: 0n } };
        break;
      case "stop":
        response = { type: "stopped" };
        break;
      default:
        throw new Error(`unexpected request ${request.type}`);
    }
    const packet = api.encodePacket(response).buffer;
    queueMicrotask(() => this.onmessage?.({ data: { id: message.id, packet } }));
  }

  terminate() {}
}

const previousWorker = globalThis.Worker;
const previousSource = globalThis.__BRERA_WORKER_SOURCE__;
globalThis.Worker = FakeWorker;
globalThis.__BRERA_WORKER_SOURCE__ = "cache-lifecycle-test";
api = await import(pathToFileURL(`${process.cwd()}/${outfile}`).href);
const waitForArtifacts = async (count) => {
  const deadline = performance.now() + 5_000;
  while (artifacts.length < count && performance.now() < deadline) {
    await new Promise(resolve => setTimeout(resolve, 25));
  }
  assert.equal(artifacts.length, count);
};
const runtime = new api.RuntimeSession();
try {
  await runtime.load({ profile: "emuEe", sources: [] });
  await runtime.start();
  await assert.rejects(api.hotReloadRuntime(runtime, {
    profile: "emuEe", sources: [{ path: "BROKEN.ERB", text: "invalid", layer: 0 }],
  }), /rejected reload/);
  await waitForArtifacts(1);
  reloadOutcome = "reloadRejected";
  await assert.rejects(api.hotReloadRuntime(runtime, {
    profile: "emuEe", sources: [{ path: "REJECTED.ERB", text: "incompatible", layer: 0 }],
  }), /incompatible/);
  assert.equal(artifacts.length, 1);
  reloadOutcome = "reloadPrepared";
  await api.hotReloadRuntime(runtime, {
    profile: "emuEe", sources: [{ path: "NEW.ERB", text: "changed", layer: 0 }],
  });
  await waitForArtifacts(2);
  assert.notEqual(artifacts[0], artifacts[1]);
  const restored = new api.RuntimeSession();
  try {
    await restored.load({ profile: "emuEe", sources: [{ path: "RESTORE.ERB", text: "@SYSTEM_TITLE\nRETURN\n", layer: 0 }] });
    await restored.start();
    await api.restoreRuntime(restored, await api.snapshotRuntime(restored));
    await waitForArtifacts(3);
  } finally {
    await restored.dispose();
  }
} finally {
  await runtime.dispose();
  globalThis.Worker = previousWorker;
  globalThis.__BRERA_WORKER_SOURCE__ = previousSource;
}

const raceOriginalWorker = globalThis.Worker;
const raceOriginalSource = globalThis.__BRERA_WORKER_SOURCE__;
const raceOriginalStreamedKey = api.CompileArtifactCache.prototype.streamedKey;
const raceOriginalGet = api.CompileArtifactCache.prototype.get;
const raceOriginalPut = api.CompileArtifactCache.prototype.put;
const raceRequestTypes = [];
const raceCompiledValues = [];
const raceArtifact = Uint8Array.of(91, 92, 93);
const raceStats = {
  sourceCount: 0,
  sourceBytes: 0n,
  functionCount: 0,
  callableFunctions: 0,
  skippedFunctions: 0,
  instructionCount: 0,
};
const raceConsoleDisplay = {
  windowX: 760, windowY: 480, fontSize: 18, lineHeight: 19,
  sizableWindow: true, buttonWrap: false, legacyLinefeed: false, maxLog: 5000,
  useMouse: true, useKeyMacro: true, fontName: "", drawLineString: "-",
  foregroundColor: 0xffffff, backgroundColor: 0,
};
let raceStoredArtifact;
let raceKeyedValue;
let releaseRaceKey;
let enterRaceKey;
const raceKeyEntered = new Promise((resolve) => { enterRaceKey = resolve; });
const raceKeyRelease = new Promise((resolve) => { releaseRaceKey = resolve; });

class CacheRaceWorker {
  constructor() {
    queueMicrotask(() => this.onmessage?.({ data: { type: "workerReady", protocol: api.PROTOCOL_VERSION } }));
  }

  postMessage(message) {
    if (!(message.packet instanceof ArrayBuffer)) return;
    const request = api.decodePacket(new Uint8Array(message.packet)).request;
    raceRequestTypes.push(request.type);
    let response;
    switch (request.type) {
      case "loadStreamed":
        raceCompiledValues.push([request.bundle.initialVariables[0].value.value, request.sources[0].path, request.dataFiles[0].text]);
        response = {
          type: "loaded", artifact: raceArtifact, cacheHit: false,
          consoleDisplay: raceConsoleDisplay, diagnostics: [], skippedFunctions: [], sourceOrder: [],
          stats: raceStats,
        };
        break;
      case "loadArtifact":
        response = {
          type: "loaded", artifact: null, cacheHit: true,
          consoleDisplay: raceConsoleDisplay, diagnostics: [], skippedFunctions: [], sourceOrder: [],
          stats: raceStats,
        };
        break;
      case "stop":
        response = { type: "stopped" };
        break;
      default:
        throw new Error(`unexpected race request ${request.type}`);
    }
    const packet = api.encodePacket(response).buffer;
    queueMicrotask(() => this.onmessage?.({ data: { id: message.id, packet } }));
  }

  terminate() {}
}

globalThis.Worker = CacheRaceWorker;
globalThis.__BRERA_WORKER_SOURCE__ = "cache-race-test";
api.CompileArtifactCache.prototype.streamedKey = async function (metadata) {
  const request = api.decodePacket(metadata).request;
  raceKeyedValue = request.bundle.initialVariables[0].value.value;
  enterRaceKey();
  await raceKeyRelease;
  return "cache-race";
};
api.CompileArtifactCache.prototype.get = async function (key) {
  return key === "cache-race" && raceStoredArtifact
    ? new Uint8Array(raceStoredArtifact)
    : undefined;
};
api.CompileArtifactCache.prototype.put = async function (key, artifact) {
  if (key === "cache-race") raceStoredArtifact = new Uint8Array(artifact);
};

try {
  const bundle = {
    profile: "emuEe",
    sources: [{ path: "MAIN.ERB", text: "@MAIN", layer: 0 }],
    dataFiles: [{ path: "CSV/ITEM.CSV", text: "0,item" }],
    initialVariables: [{ name: "VALUE", dimensions: [], value: { type: "int", value: 1 } }],
  };
  const first = new api.RuntimeSession();
  try {
    const loading = first.load(bundle);
    await raceKeyEntered;
    bundle.initialVariables[0].value.value = 2;
    bundle.sources[0].path = "changed.ERB";
    bundle.dataFiles[0].text = "changed";
    releaseRaceKey();
    await loading;
  } finally {
    await first.dispose();
  }
  assert.deepEqual([...raceStoredArtifact], [...raceArtifact]);
  bundle.initialVariables[0].value.value = 1;
  bundle.sources[0].path = "MAIN.ERB";
  bundle.dataFiles[0].text = "0,item";
  const second = new api.RuntimeSession();
  try {
    await second.load(bundle);
  } finally {
    await second.dispose();
  }
  assert.equal(raceKeyedValue, 1);
  assert.deepEqual(raceCompiledValues, [[1, "MAIN.ERB", "0,item"]]);
  assert.deepEqual(raceRequestTypes, ["loadStreamed", "loadArtifact"]);
} finally {
  api.CompileArtifactCache.prototype.streamedKey = raceOriginalStreamedKey;
  api.CompileArtifactCache.prototype.get = raceOriginalGet;
  api.CompileArtifactCache.prototype.put = raceOriginalPut;
  globalThis.Worker = raceOriginalWorker;
  globalThis.__BRERA_WORKER_SOURCE__ = raceOriginalSource;
}

const rejectedArtifact = Uint8Array.of(11, 22, 33);
const acceptedArtifact = Uint8Array.of(44, 55, 66);
const fallbackSource = "@SYSTEM_TITLE\nRETURN\n";
const fallbackStats = {
  sourceCount: 1,
  sourceBytes: BigInt(fallbackSource.length),
  functionCount: 1,
  callableFunctions: 1,
  skippedFunctions: 0,
  instructionCount: 3_000_000,
};
const fallbackConsoleDisplay = {
  windowX: 760, windowY: 480, fontSize: 18, lineHeight: 19,
  sizableWindow: true, buttonWrap: false, legacyLinefeed: false, maxLog: 5000,
  useMouse: true, useKeyMacro: true, fontName: "", drawLineString: "-",
  foregroundColor: 0xffffff, backgroundColor: 0,
};
const fallbackRequests = [];
const fallbackSourceRequests = [];
let fallbackWorkerId = 0;
let fallbackCacheMode = "rejected";
class CacheFallbackWorker {
  constructor() {
    this.id = ++fallbackWorkerId;
    queueMicrotask(() => this.onmessage?.({ data: { type: "workerReady", protocol: api.PROTOCOL_VERSION } }));
  }

  postMessage(message) {
    if (message.type === "sharedMemorySync") {
      queueMicrotask(() => this.onmessage?.({ data: { type: "sharedMemorySynced", revision: message.revision } }));
      return;
    }
    if (message.type === "compileSourceRequest") {
      fallbackSourceRequests.push({ worker: this.id, index: message.index, offset: message.offset });
      const chunk = api.sourceChunk(fallbackSource, message);
      void api.hashSourceChunk(chunk.data).then((checksum) => {
        this.onmessage?.({ data: { ...chunk, checksum } });
      });
      return;
    }
    if (!(message.packet instanceof ArrayBuffer)) return;
    const request = api.decodePacket(new Uint8Array(message.packet)).request;
    fallbackRequests.push({ worker: this.id, request });
    let response;
    switch (request.type) {
      case "loadArtifact":
        response = fallbackCacheMode === "rejected"
          ? { type: "error", message: "cached program rejected" }
          : { type: "loaded", artifact: null, cacheHit: true, consoleDisplay: fallbackConsoleDisplay,
              diagnostics: [], skippedFunctions: [], sourceOrder: [], stats: fallbackStats };
        break;
      case "loadStreamed":
        response = { type: "loaded", artifact: null, cacheHit: false,
          consoleDisplay: fallbackConsoleDisplay, diagnostics: [], skippedFunctions: [], sourceOrder: [], stats: fallbackStats };
        break;
      case "snapshot":
        response = { type: "bytes", data: Uint8Array.of(4, 5, 6) };
        break;
      case "restore":
        response = { type: "restored", event: { type: "halt", result: 0n } };
        break;
      case "taskStart":
      case "taskStartOwned":
        response = { type: "taskEvent", state: "complete", value: { type: "int", value: 7n }, fault: null };
        break;
      case "stop":
        response = { type: "stopped" };
        break;
      default:
        throw new Error(`unexpected fallback request ${request.type}`);
    }
    const packet = api.encodePacket(response).buffer;
    queueMicrotask(() => this.onmessage?.({ data: { id: message.id, packet } }));
  }

  terminate() {}
}

const fallbackCacheGet = api.CompileArtifactCache.prototype.get;
const fallbackCacheDelete = api.CompileArtifactCache.prototype.delete;
const fallbackConfigure = api.AdaptiveTaskPool.prototype.configure;
const fallbackConfigurations = [];
api.CompileArtifactCache.prototype.get = async () =>
  fallbackCacheMode === "rejected" ? rejectedArtifact : acceptedArtifact;
api.CompileArtifactCache.prototype.delete = async () => {};
api.AdaptiveTaskPool.prototype.configure = function (request, sourceTexts) {
  fallbackConfigurations.push({ request, sourceTexts: sourceTexts ? [...sourceTexts] : undefined });
  return fallbackConfigure.call(this, request, sourceTexts);
};
globalThis.Worker = CacheFallbackWorker;
globalThis.__BRERA_WORKER_SOURCE__ = "cache-fallback-test";
try {
  assert.equal(api.compileArtifactLimit(fallbackStats), 0);
  const mib = 1024 * 1024;
  assert.equal(api.compileArtifactLimit(fallbackStats, 172 * mib), 340 * mib);
  assert.equal(api.compileArtifactLimit(fallbackStats, 1024 * mib), 0);
  const rejectedMainWorkerId = fallbackWorkerId + 1;
  const rejectedRuntime = new api.RuntimeSession();
  try {
    await rejectedRuntime.load({ profile: "emuEe", sources: [{ path: "TEST.ERB", layer: 0, text: fallbackSource }] });
    const rejectedConfiguration = fallbackConfigurations.at(-1);
    assert.equal(rejectedConfiguration.request.type, "loadStreamed");
    assert.deepEqual(rejectedConfiguration.sourceTexts, [fallbackSource]);
    await new Promise((resolve) => setTimeout(resolve, 100));
    assert.equal(fallbackRequests.some(({ request }) => request.type === "artifact"), false);
    const rejectedTask = await api.startAsyncRuntimeTask(rejectedRuntime, "TASK");
    assert.deepEqual(await rejectedTask.result, { state: "complete", value: { type: "int", value: 7n } });
    const rejectedTaskLoads = fallbackRequests.filter(({ worker, request }) =>
      worker > rejectedMainWorkerId && (request.type === "loadArtifact" || request.type === "loadStreamed"));
    assert.deepEqual(rejectedTaskLoads.map(({ request }) => request.type), ["loadStreamed"]);
    assert.equal(rejectedTaskLoads.some(({ request }) => request.artifact), false);
  } finally {
    await rejectedRuntime.dispose();
  }

  fallbackCacheMode = "accepted";
  const acceptedMainWorkerId = fallbackWorkerId + 1;
  const acceptedRuntime = new api.RuntimeSession();
  try {
    await acceptedRuntime.load({ profile: "emuEe", sources: [{ path: "TEST.ERB", layer: 0, text: fallbackSource }] });
    const acceptedConfiguration = fallbackConfigurations.at(-1);
    assert.equal(acceptedConfiguration.request.type, "loadArtifact");
    assert.deepEqual([...acceptedConfiguration.request.artifact], [...acceptedArtifact]);
    const acceptedTask = await api.startAsyncRuntimeTask(acceptedRuntime, "TASK");
    assert.deepEqual(await acceptedTask.result, { state: "complete", value: { type: "int", value: 7n } });
    const acceptedTaskLoads = fallbackRequests.filter(({ worker, request }) =>
      worker > acceptedMainWorkerId && (request.type === "loadArtifact" || request.type === "loadStreamed"));
    assert.deepEqual(acceptedTaskLoads.map(({ request }) => request.type), ["loadArtifact"]);
    assert.deepEqual([...acceptedTaskLoads[0].request.artifact], [...acceptedArtifact]);
  } finally {
    await acceptedRuntime.dispose();
  }
} finally {
  api.CompileArtifactCache.prototype.get = fallbackCacheGet;
  api.CompileArtifactCache.prototype.delete = fallbackCacheDelete;
  api.AdaptiveTaskPool.prototype.configure = fallbackConfigure;
  globalThis.Worker = previousWorker;
  globalThis.__BRERA_WORKER_SOURCE__ = previousSource;
}
console.log("compile cache lifecycle ok");
