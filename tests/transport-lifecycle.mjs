import assert from "node:assert/strict";
import { readFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { encode } from "@msgpack/msgpack";
import { build } from "esbuild";

import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-transport-test-");
const { version: protocol } = JSON.parse(await readFile("spec/protocol.json", "utf8"));
try {
  const output = join(directory, "transport.mjs");
  const publicOutput = join(directory, "public.mjs");
  await build({
    entryPoints: ["web/runtime/transport.ts", "web/runtime/public.ts"],
    outdir: directory,
    entryNames: "[name]",
    bundle: true,
    format: "esm",
    platform: "node",
    target: "node22",
    outExtension: { ".js": ".mjs" },
  });
  let latestWorker;
  const workers = [];
  let postMessageHook = null;
  let autoReady = true;
  let terminatedWorkers = 0;
  globalThis.Worker = class {
    constructor() {
      latestWorker = this;
      workers.push(this);
      if (autoReady) {
        queueMicrotask(() => this.onmessage?.({ data: { type: "workerReady", protocol } }));
      }
    }
    messages = [];
    postMessage(message) {
      this.messages.push(message);
      postMessageHook?.(this, message);
    }
    terminate() { terminatedWorkers += 1; }
  };
  globalThis.__BRERA_WORKER_SOURCE__ = "void 0";
  const { WorkerTransport } = await import(pathToFileURL(output));
  const { api } = await import(pathToFileURL(publicOutput));
  const workerConstructor = globalThis.Worker;
  const createObjectURL = URL.createObjectURL;
  const revokeObjectURL = URL.revokeObjectURL;
  const revoked = [];
  try {
    URL.createObjectURL = () => "blob:failed-worker";
    URL.revokeObjectURL = (url) => revoked.push(url);
    globalThis.Worker = class {
      constructor() { throw new Error("worker construction failed"); }
    };
    assert.throws(() => new WorkerTransport({ workerSource: "void 0" }), /worker construction failed/);
    assert.deepEqual(revoked, ["blob:failed-worker"]);
  } finally {
    globalThis.Worker = workerConstructor;
    URL.createObjectURL = createObjectURL;
    URL.revokeObjectURL = revokeObjectURL;
  }
  const transport = new WorkerTransport({ workerSource: "void 0" });
  const request = transport.request({ type: "stop" });
  const sync = transport.syncSharedMemory(0, []);
  transport.dispose();
  await assert.rejects(request, /worker transport disposed/);
  await assert.rejects(sync, /worker transport disposed/);
  const unused = new WorkerTransport({ workerSource: "void 0" });
  unused.dispose();
  await Promise.resolve();

  const previousDocument = globalThis.document;
  const setBootstrapDocument = (text) => {
    const asset = { type: "application/octet-stream", textContent: text };
    Object.defineProperty(globalThis, "document", {
      configurable: true,
      value: { getElementById: () => asset },
    });
    return asset;
  };
  const asset = setBootstrapDocument("AGFzbQE=");
  let assetReads = 0;
  const fromBase64Descriptor = Object.getOwnPropertyDescriptor(Uint8Array, "fromBase64");
  const previousAtob = globalThis.atob;
  let nativeDecodes = 0;
  Object.defineProperty(Uint8Array, "fromBase64", {
    configurable: true,
    value(value) {
      nativeDecodes += 1;
      return Uint8Array.from(previousAtob(value), (character) => character.charCodeAt(0));
    },
  });
  Object.defineProperty(asset, "textContent", {
    configurable: true,
    get() { assetReads += 1; return "AGFzbQE="; },
  });
  const bootstrapped = new WorkerTransport({ workerSource: "void 0" });
  const bootstrappedRequest = bootstrapped.request({ type: "stop" });
  await Promise.resolve();
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
  const bootstrapMessage = latestWorker.messages.find((entry) => entry.type === "workerBootstrap");
  assert.ok(bootstrapMessage);
  assert.deepEqual([...new Uint8Array(bootstrapMessage.wasm)], [0, 0x61, 0x73, 0x6d, 1]);
  latestWorker.onmessage?.({ data: { type: "workerReady", protocol } });
  await Promise.resolve();
  const bootstrappedId = latestWorker.messages.find((entry) => entry.packet)?.id;
  const bootstrappedResponse = encode({ type: "stopped" });
  latestWorker.onmessage?.({ data: {
    id: bootstrappedId,
    packet: bootstrappedResponse.slice(
      bootstrappedResponse.byteOffset,
      bootstrappedResponse.byteOffset + bootstrappedResponse.byteLength,
    ).buffer,
  } });
  assert.deepEqual(await bootstrappedRequest, { type: "stopped" });
  bootstrapped.dispose();

  const transferred = structuredClone(bootstrapMessage.wasm, { transfer: [bootstrapMessage.wasm] });
  assert.equal(bootstrapMessage.wasm.byteLength, 0);
  assert.deepEqual([...new Uint8Array(transferred)], [0, 0x61, 0x73, 0x6d, 1]);
  const reusedBootstrap = new WorkerTransport({ workerSource: "void 0" });
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
  const reusedMessage = latestWorker.messages.find((entry) => entry.type === "workerBootstrap");
  assert.deepEqual([...new Uint8Array(reusedMessage.wasm)], [0, 0x61, 0x73, 0x6d, 1]);
  assert.equal(assetReads, 1, "the same embedded asset is read and decoded once");
  assert.equal(nativeDecodes, 1, "the byte decoder runs once for the asset");
  new Uint8Array(reusedMessage.wasm)[0] = 255;
  reusedBootstrap.dispose();
  const thirdBootstrap = new WorkerTransport({ workerSource: "void 0" });
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
  const thirdMessage = latestWorker.messages.find((entry) => entry.type === "workerBootstrap");
  assert.deepEqual([...new Uint8Array(thirdMessage.wasm)], [0, 0x61, 0x73, 0x6d, 1]);
  assert.equal(assetReads, 1, "each worker receives a separate copy");
  thirdBootstrap.dispose();

  let fallbackDecodes = 0;
  try {
    Object.defineProperty(Uint8Array, "fromBase64", { configurable: true, value: undefined });
    globalThis.atob = (value) => { fallbackDecodes += 1; return previousAtob(value); };
    setBootstrapDocument(" AGFz\nbQE= ");
    for (let count = 0; count < 2; count += 1) {
      const fallback = new WorkerTransport({ workerSource: "void 0" });
      latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
      const message = latestWorker.messages.find((entry) => entry.type === "workerBootstrap");
      assert.deepEqual([...new Uint8Array(message.wasm)], [0, 0x61, 0x73, 0x6d, 1]);
      fallback.dispose();
    }
    assert.equal(fallbackDecodes, 1, "the fallback decoder is also cached");
  } finally {
    globalThis.atob = previousAtob;
    if (fromBase64Descriptor) Object.defineProperty(Uint8Array, "fromBase64", fromBase64Descriptor);
    else delete Uint8Array.fromBase64;
  }

  setBootstrapDocument("");
  const missingBootstrap = new WorkerTransport({ workerSource: "void 0" });
  const missingRequest = missingBootstrap.request({ type: "stop" });
  await Promise.resolve();
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
  await assert.rejects(missingRequest, /WASM bootstrap asset/);
  assert.equal(missingBootstrap.failed, true);

  setBootstrapDocument("not-base64!");
  const malformedBootstrap = new WorkerTransport({ workerSource: "void 0" });
  const malformedRequest = malformedBootstrap.request({ type: "stop" });
  await Promise.resolve();
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
  await assert.rejects(malformedRequest, /bootstrap asset is malformed/);
  assert.equal(malformedBootstrap.failed, true);

  setBootstrapDocument("AGFzbQE=");
  const duplicateBootstrap = new WorkerTransport({ workerSource: "void 0" });
  const duplicateRequest = duplicateBootstrap.request({ type: "stop" });
  await Promise.resolve();
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
  await assert.rejects(duplicateRequest, /bootstrap more than once/);
  assert.equal(duplicateBootstrap.failed, true);

  const protocolBootstrap = new WorkerTransport({ workerSource: "void 0" });
  const protocolRequest = protocolBootstrap.request({ type: "stop" });
  await Promise.resolve();
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol: protocol + 1 } });
  await assert.rejects(protocolRequest, /bootstrap protocol mismatch/);
  assert.equal(protocolBootstrap.failed, true);

  const disposedBootstrap = new WorkerTransport({ workerSource: "void 0" });
  const disposedBootstrapRequest = disposedBootstrap.request({ type: "stop" });
  await Promise.resolve();
  latestWorker.onmessage?.({ data: { type: "workerBootstrapRequest", protocol } });
  disposedBootstrap.dispose();
  await assert.rejects(disposedBootstrapRequest, /worker transport disposed/);
  Object.defineProperty(globalThis, "document", {
    configurable: true,
    value: previousDocument,
  });

  const bootFailure = new WorkerTransport({ workerSource: "void 0" });
  const bootPending = bootFailure.request({ type: "stop" });
  latestWorker.onmessage?.({
    data: { type: "workerFailure", message: "WASM initialization rejected" },
  });
  await assert.rejects(bootPending, /initialization failed: WASM initialization rejected/);
  await assert.rejects(
    bootFailure.syncSharedMemory(0, []),
    /initialization failed: WASM initialization rejected/,
  );
  assert.equal(bootFailure.failed, true);

  const failed = new WorkerTransport({ workerSource: "void 0" });
  await Promise.resolve();
  latestWorker.onerror?.({ message: "worker terminated" });
  await assert.rejects(failed.request({ type: "stop" }), /worker terminated/);
  await assert.rejects(failed.syncSharedMemory(0, []), /worker terminated/);
  assert.equal(failed.failed, true);

  const messageFailure = new WorkerTransport({ workerSource: "void 0" });
  await Promise.resolve();
  const pending = messageFailure.request({ type: "stop" });
  latestWorker.onmessageerror?.({});
  await assert.rejects(pending, /message decoding failed/);
  await assert.rejects(
    messageFailure.request({ type: "stop" }),
    /message decoding failed/,
  );
  assert.equal(messageFailure.failed, true);

  const exchangeFailure = new WorkerTransport({ workerSource: "void 0", workerRequestTimeoutMs: 100 });
  await Promise.resolve();
  const exchangePending = exchangeFailure.request({ type: "run", budget: 10 }, {
    enabled: true,
    onExchanges() { throw new Error("exchange observer failed"); },
  });
  const exchangeSibling = exchangeFailure.request({ type: "stop" });
  await Promise.resolve();
  await Promise.resolve();
  const exchangeId = latestWorker.messages[0].id;
  const exchangePacket = encode({ type: "event", event: { type: "yield" } });
  latestWorker.onmessage?.({ data: {
    id: exchangeId,
    packet: exchangePacket.slice().buffer,
    graphicsExchanges: [[{ kind: "graphics", command: "created", arguments: [{ type: "int", value: 1 }] }, { type: "integer", value: 1 }]],
  } });
  let exchangeDeadline;
  try {
    await assert.rejects(Promise.race([
      exchangePending,
      new Promise((_, reject) => { exchangeDeadline = setTimeout(() => reject(new Error("exchange request hung")), 1_000); }),
    ]), /exchange observer failed/);
  } finally {
    clearTimeout(exchangeDeadline);
  }
  await assert.rejects(exchangeSibling, /exchange observer failed/);
  assert.equal(exchangeFailure.failed, true);

  const malformedResponse = new WorkerTransport({ workerSource: "void 0" });
  await Promise.resolve();
  const malformedPending = malformedResponse.request({ type: "stop" });
  const malformedSibling = malformedResponse.request({ type: "stop" });
  await Promise.resolve();
  await Promise.resolve();
  const malformedId = latestWorker.messages[0].id;
  latestWorker.onmessage?.({
    data: { id: malformedId, packet: Uint8Array.of(0xc1).buffer },
  });
  await assert.rejects(malformedPending);
  await assert.rejects(malformedSibling);
  assert.equal(malformedResponse.failed, true);

  const invalidResponse = new WorkerTransport({ workerSource: "void 0" });
  await Promise.resolve();
  const invalidPending = invalidResponse.request({ type: "stop" });
  await Promise.resolve();
  await Promise.resolve();
  const invalidId = latestWorker.messages[0].id;
  const invalidPacket = encode({ type: "unknown" });
  latestWorker.onmessage?.({
    data: {
      id: invalidId,
      packet: invalidPacket.buffer.slice(
        invalidPacket.byteOffset,
        invalidPacket.byteOffset + invalidPacket.byteLength,
      ),
    },
  });
  await assert.rejects(invalidPending, /invalid Brera unknown response/);
  assert.equal(invalidResponse.failed, true);

  autoReady = false;
  const neverReady = new WorkerTransport({ workerSource: "void 0", workerReadyTimeoutMs: 10 });
  const neverReadyRequest = neverReady.request({ type: "stop" });
  await assert.rejects(neverReadyRequest, /worker ready timed out after 10 ms/);
  assert.equal(neverReady.failed, true);
  assert.ok(terminatedWorkers > 0);

  autoReady = true;
  const timedOut = new WorkerTransport({ workerSource: "void 0", workerRequestTimeoutMs: 10 });
  const timedOutRequest = timedOut.request({ type: "stop" });
  const timedOutSibling = timedOut.request({ type: "stop" });
  await assert.rejects(timedOutRequest, /worker request timed out after 10 ms/);
  await assert.rejects(timedOutSibling, /worker request timed out after 10 ms/);
  assert.equal(timedOut.failed, true);

  const compileTimedOut = new WorkerTransport({
    workerSource: "void 0",
    workerRequestTimeoutMs: 1_000,
    workerCompileTimeoutMs: 10,
  });
  const compileRequest = compileTimedOut.requestStreamed(
    {
      type: "loadStreamed",
      bundle: { profile: "emuEe", sources: [] },
      sources: [{ path: "ERB/TITLE.ERB", layer: 0, bytes: 1 }],
      dataFiles: [],
    },
    ["x"],
  );
  await assert.rejects(compileRequest, /worker request timed out after 10 ms/);
  assert.equal(compileTimedOut.failed, true);

  autoReady = false;
  const preReadyCancelled = new WorkerTransport({ workerSource: "void 0" });
  const preReadyWorker = latestWorker;
  const preReadyFirst = preReadyCancelled.requestStreamed({
    type: "loadStreamed",
    bundle: { profile: "emuEe", sources: [] },
    sources: [{ path: "ERB/PRE_READY.ERB", layer: 0, bytes: 1 }],
    dataFiles: [],
  }, ["old"]);
  preReadyCancelled.cancelCompile();
  await assert.rejects(preReadyFirst, (error) => error?.name === "AbortError");
  preReadyWorker.onmessage?.({ data: { type: "workerReady", protocol } });
  await Promise.resolve();
  assert.equal(preReadyWorker.messages.some((entry) => entry.packet), false);
  const preReadySecond = preReadyCancelled.request({ type: "stop" });
  let preReadySecondMessage;
  for (let attempt = 0; attempt < 1000; attempt += 1) {
    preReadySecondMessage = preReadyWorker.messages.find((entry) => entry.packet);
    if (preReadySecondMessage) break;
    await new Promise((resolve) => setTimeout(resolve, 1));
  }
  assert.ok(preReadySecondMessage);
  preReadyWorker.onmessage?.({ data: { id: preReadySecondMessage.id, packet: encode({ type: "stopped" }).slice().buffer } });
  assert.deepEqual(await preReadySecond, { type: "stopped" });
  preReadyCancelled.dispose();

  autoReady = false;
  const disposedBeforeReady = new WorkerTransport({ workerSource: "void 0", workerReadyTimeoutMs: 10 });
  const disposedRequest = disposedBeforeReady.request({ type: "stop" });
  disposedBeforeReady.dispose();
  await assert.rejects(disposedRequest, /worker transport disposed/);
  await new Promise((resolve) => setTimeout(resolve, 25));
  assert.equal(disposedBeforeReady.failed, false);

  autoReady = true;
  const chunked = new WorkerTransport({ workerSource: "void 0" });
  const chunkWorker = latestWorker;
  const waitFor = async (find) => {
    for (let attempt = 0; attempt < 1000; attempt += 1) {
      const result = find();
      if (result) return result;
      await new Promise((resolve) => setTimeout(resolve, 1));
    }
    assert.fail("source transport did not respond");
  };
  const firstRequest = chunked.request({ type: "stop" });
  const firstMessage = await waitFor(() => chunkWorker.messages.find((entry) => entry.packet));
  chunkWorker.onmessage({ data: { id: firstMessage.id, packet: encode({ type: "stopped" }).slice().buffer } });
  await firstRequest;
  const texts = ["source\ud800\0한글", "prefetched", "third source"];
  const compiled = chunked.requestStreamed({ type: "loadStreamed",
    bundle: { profile: "emuEe", sources: [] },
    sources: texts.map((_, index) => ({ path: `ERB/${index}.ERB`, layer: 0, bytes: 1 })), dataFiles: [] }, texts);
  const message = await waitFor(() => chunkWorker.messages.find((entry) => entry.compileSourceCount === texts.length));
  assert.equal(message.compileSources, undefined);
  assert.ok(message.id > 1, "source-store placeholder IDs must not leak into transport IDs");
  chunkWorker.onmessage({ data: { type: "compileSourceRequest", id: message.id, index: 0, offset: 0 } });
  const chunk = await waitFor(() => chunkWorker.messages.find((entry) =>
    entry.type === "compileSourceChunk" || entry.type === "compileSourceBatch"));
  const first = chunk.type === "compileSourceBatch" ? chunk.chunks[0] : chunk;
  assert.equal(chunk.id, message.id);
  assert.equal(first.id, message.id);
  assert.equal(first.codeUnits, texts[0].length);
  assert.equal(Buffer.from(first.data).toString("utf16le"), texts[0]);
  assert.match(first.checksum, /^[a-f0-9]{64}$/);
  if (chunk.type === "compileSourceBatch") {
    assert.deepEqual(chunk.chunks.map(({ index }) => index), [0, 1, 2]);
    assert.deepEqual(chunk.chunks.map(({ data }) => Buffer.from(data).toString("utf16le")), texts);
  }
  chunkWorker.onmessage({ data: { id: message.id, packet: encode({ type: "stopped" }).slice().buffer } });
  assert.deepEqual(await compiled, { type: "stopped" });
  chunked.dispose();

  const cancelled = new WorkerTransport({ workerSource: "void 0" });
  const cancelledWorker = latestWorker;
  const cancelledCompile = cancelled.requestStreamed({ type: "loadStreamed",
    bundle: { profile: "emuEe", sources: [] },
    sources: [{ path: "ERB/CANCEL.ERB", layer: 0, bytes: 5 }], dataFiles: [] }, ["held"]);
  const cancelledMessage = await waitFor(() => cancelledWorker.messages.find((entry) => entry.compileSourceCount === 1));
  cancelled.cancelCompile();
  await assert.rejects(cancelledCompile, (error) => error?.name === "AbortError");
  assert.equal(cancelled.failed, false);
  assert.deepEqual(
    cancelledWorker.messages.find((entry) => entry.type === "compileCancel" && entry.id === cancelledMessage.id),
    { type: "compileCancel", protocol, id: cancelledMessage.id },
  );
  const afterCancel = cancelled.request({ type: "stop" });
  const afterCancelMessage = await waitFor(() => cancelledWorker.messages.find((entry) => entry.packet && entry.id !== cancelledMessage.id));
  cancelledWorker.onmessage({ data: { id: afterCancelMessage.id, packet: encode({ type: "stopped" }).slice().buffer } });
  assert.deepEqual(await afterCancel, { type: "stopped" });
  cancelled.dispose();

  const codecDocument = {
    fileType: 2,
    code: 0,
    version: 0,
    description: "",
    characters: [],
    variables: [],
  };
  const responsePacket = (response) => {
    const packet = encode(response);
    return packet.buffer.slice(packet.byteOffset, packet.byteOffset + packet.byteLength);
  };
  let codecMode = "fatal";
  let semanticRequests = 0;
  const codecWorkerStart = workers.length;
  postMessageHook = (worker, message) => {
    if (!(message.packet instanceof ArrayBuffer)) return;
    if (codecMode === "fatal") {
      codecMode = "success";
      queueMicrotask(() => worker.onerror?.({ message: "codec worker terminated" }));
      return;
    }
    if (codecMode === "semantic" && semanticRequests++ === 0) {
      queueMicrotask(() => worker.onmessage?.({ data: {
        id: message.id,
        packet: responsePacket({ type: "error", message: "codec rejected" }),
      } }));
      return;
    }
    queueMicrotask(() => worker.onmessage?.({ data: {
      id: message.id,
      packet: responsePacket({ type: "bytes", data: Uint8Array.of(1, 2, 3) }),
    } }));
  };
  await assert.rejects(
    api.codecs.dat.encode(codecDocument),
    /codec worker terminated/,
  );
  assert.equal(workers.length, codecWorkerStart + 1);
  const recovered = await Promise.all([
    api.codecs.dat.encode(codecDocument),
    api.codecs.dat.encode(codecDocument),
  ]);
  assert.deepEqual([...recovered[0]], [1, 2, 3]);
  assert.deepEqual([...recovered[1]], [1, 2, 3]);
  assert.equal(workers.length, codecWorkerStart + 2, "failed public codec transport was not replaced");

  codecMode = "semantic";
  semanticRequests = 0;
  await assert.rejects(
    api.codecs.dat.encode(codecDocument),
    /codec rejected/,
  );
  assert.deepEqual(
    [...await api.codecs.dat.encode(codecDocument)],
    [1, 2, 3],
  );
  assert.equal(workers.length, codecWorkerStart + 2, "semantic codec error reset a live transport");
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("transport lifecycle ok");
