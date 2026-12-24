import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { gzipSync } from "node:zlib";
import { build } from "esbuild";
import * as vm from "node:vm";
import { decode, encode } from "@msgpack/msgpack";

const { version: protocol } = JSON.parse(await readFile("spec/protocol.json", "utf8"));
const result = await build({
  entryPoints: ["web/runtime/worker.ts"],
  bundle: true,
  format: "iife",
  platform: "browser",
  target: "es2023",
  write: false,
  define: { __BRERA_CORE_HASH__: '"worker-bootstrap-test"' },
  plugins: [{
    name: "wasm-stub",
    setup(api) {
      api.onResolve({ filter: /^@brera\/wasm$/ }, () => ({ path: "wasm-stub", namespace: "wasm-stub" }));
      api.onLoad({ filter: /.*/, namespace: "wasm-stub" }, () => ({
        contents: `export default async function init(options) {
          globalThis.__receivedWasmBytes = Array.from(options.module_or_path);
          await new Promise((resolve) => { globalThis.__resolveWasmInit = resolve; });
        }
        export class Runtime {
          #dispatches = 0;
          dispatch(bytes) {
            if (globalThis.__taskHostHook) return globalThis.__taskHostHook(bytes);
            this.#dispatches += 1;
            return this.#dispatches === 1
              ? Uint8Array.of(0x82, 0xa4, 0x74, 0x79, 0x70, 0x65, 0xad, 0x63, 0x6f, 0x6d, 0x70, 0x69, 0x6c, 0x65, 0x53, 0x6f, 0x75, 0x72, 0x63, 0x65, 0xa5, 0x69, 0x6e, 0x64, 0x65, 0x78, 0x00)
              : Uint8Array.of(0x81, 0xa4, 0x74, 0x79, 0x70, 0x65, 0xa7, 0x73, 0x74, 0x6f, 0x70, 0x70, 0x65, 0x64);
          }
          ready() { return Uint8Array.of(0x82, 0xa4, 0x74, 0x79, 0x70, 0x65, 0xa5, 0x72, 0x65, 0x61, 0x64, 0x79, 0xa8, 0x70, 0x72, 0x6f, 0x74, 0x6f, 0x63, 0x6f, 0x6c, 0xcc, ${protocol}); }
        }`,
        loader: "js",
      }));
    },
  }],
});

function createHarness(overrides = {}) {
  const messages = [];
  const listeners = new Set();
  const scope = {
    location: { hash: "" },
    postMessage(value) { messages.push(value); },
    addEventListener(type, listener) {
      if (type === "message") listeners.add(listener);
    },
    removeEventListener(type, listener) {
      if (type === "message") listeners.delete(listener);
    },
    dispatch(value) {
      for (const listener of [...listeners]) listener({ data: value });
      this.onmessage?.({ data: value });
    },
    onmessage: null,
  };
  const context = vm.createContext({
    self: scope,
    console: { error() {} },
    setTimeout,
    clearTimeout,
    Promise,
    TextEncoder,
    TextDecoder,
    ArrayBuffer,
    Uint8Array,
    Blob,
    DecompressionStream: overrides.DecompressionStream ?? DecompressionStream,
    TransformStream,
  });
  vm.runInContext(result.outputFiles[0].text, context);
  return { context, messages, scope };
}

const { context, messages, scope } = createHarness();
const rawWasm = [0, 97, 115, 109, 1];

for (let attempt = 0; attempt < 100 && !messages.some((value) => value.type === "workerBootstrapRequest"); attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
const bootstrapRequests = messages.filter((value) => value.type === "workerBootstrapRequest");
assert.equal(bootstrapRequests.length, 1);
assert.equal(bootstrapRequests[0].protocol, protocol);
scope.dispatch({
  type: "workerBootstrap",
  protocol,
  wasm: vm.runInContext(`Uint8Array.from(${JSON.stringify(rawWasm)}).buffer`, context),
});
for (let attempt = 0; attempt < 100 && typeof context.__resolveWasmInit !== "function"; attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
scope.dispatch({ type: "workerBootstrap", protocol, wasm: vm.runInContext("new ArrayBuffer(1)", context) });
assert.equal(messages.filter((value) => value.type === "workerFailure").length, 1);
assert.deepEqual(Array.from(context.__receivedWasmBytes), rawWasm);
context.__resolveWasmInit();
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(messages.some((value) => value.type === "workerReady"), false);

const control = createHarness();
const arrayBuffer = (context, bytes) => vm.runInContext(
  `Uint8Array.from(${JSON.stringify([...bytes])}).buffer`,
  context,
);
const waitForMessage = async (harness, type) => {
  for (let attempt = 0; attempt < 100 && !harness.messages.some((value) => value.type === type); attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  return harness.messages.filter((value) => value.type === type);
};
for (let attempt = 0; attempt < 100 && !control.messages.some((value) => value.type === "workerBootstrapRequest"); attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
control.scope.dispatch({
  type: "workerBootstrap",
  protocol,
  wasm: arrayBuffer(control.context, rawWasm),
});
for (let attempt = 0; attempt < 100 && typeof control.context.__resolveWasmInit !== "function"; attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
assert.equal(typeof control.context.__resolveWasmInit, "function", JSON.stringify(control.messages));
control.context.__resolveWasmInit();
for (let attempt = 0; attempt < 100 && !control.messages.some((value) => value.type === "workerReady"); attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
assert.equal(control.messages.filter((value) => value.type === "workerReady").length, 1);
assert.deepEqual(Array.from(control.context.__receivedWasmBytes), rawWasm);

let pendingHost = 1;
const handledHosts = [];
control.context.__taskHostHook = (bytes) => {
  const { request } = decode(bytes);
  let response;
  if (request.type === "taskCancel") {
    response = { type: "taskEvent", state: "cancelled", value: null, fault: null };
  } else {
    if (request.type === "taskHostResponse") {
      assert.equal(Number(request.id), pendingHost);
      handledHosts.push(pendingHost++);
    } else {
      assert.equal(request.type, "taskRun");
    }
    response = pendingHost <= 130
      ? { type: "taskHostRequest", id: pendingHost, request: { kind: "sharedMemoryAvailable" } }
      : { type: "taskEvent", state: "complete", value: { type: "int", value: 130 }, fault: null };
  }
  return new Uint8Array(arrayBuffer(control.context, encode(response)));
};
const taskRequest = async (id, request) => {
  control.scope.dispatch({ id, packet: arrayBuffer(control.context, encode({ protocol, request })) });
  for (let attempt = 0; attempt < 100 && !control.messages.some((message) => message.id === id && "packet" in message); attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  const message = control.messages.find((value) => value.id === id && "packet" in value);
  assert.ok(message, `missing task response ${id}`);
  return decode(new Uint8Array(message.packet));
};
assert.equal((await taskRequest(10, { type: "taskRun", budget: 1 })).state, "running");
assert.equal(handledHosts.length, 64);
assert.equal((await taskRequest(11, { type: "taskRun", budget: 1 })).state, "running");
assert.equal(handledHosts.length, 128);
assert.equal((await taskRequest(12, { type: "taskRun", budget: 1 })).state, "complete");
assert.deepEqual(handledHosts, Array.from({ length: 130 }, (_, index) => index + 1));
pendingHost = 1;
handledHosts.length = 0;
assert.equal((await taskRequest(13, { type: "taskRun", budget: 1 })).state, "running");
assert.equal((await taskRequest(14, { type: "taskCancel" })).state, "cancelled");
assert.equal(handledHosts.length, 64);

const cancelledCompile = createHarness();
await waitForMessage(cancelledCompile, "workerBootstrapRequest");
cancelledCompile.scope.dispatch({
  type: "workerBootstrap",
  protocol,
  wasm: arrayBuffer(cancelledCompile.context, rawWasm),
});
for (let attempt = 0; attempt < 100 && typeof cancelledCompile.context.__resolveWasmInit !== "function"; attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
cancelledCompile.context.__resolveWasmInit();
await waitForMessage(cancelledCompile, "workerReady");
const streamedPacket = encode({
  protocol,
  request: {
    type: "loadStreamed",
    bundle: { profile: "emuEe", sources: [] },
    sources: [{ path: "ERB/CANCEL.ERB", layer: 0, bytes: 1 }],
    dataFiles: [],
  },
});
cancelledCompile.scope.dispatch({
  id: 1,
  packet: arrayBuffer(cancelledCompile.context, streamedPacket),
  compileSourceCount: 1,
});
await waitForMessage(cancelledCompile, "compileSourceRequest");
cancelledCompile.scope.dispatch({ type: "compileCancel", protocol, id: 1 });
for (let attempt = 0; attempt < 100 && !cancelledCompile.messages.some((value) => value.id === 1 && "packet" in value); attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
assert.equal(cancelledCompile.messages.some((value) => value.id === 1 && "packet" in value), true);
const stopPacket = encode({ protocol, request: { type: "stop" } });
cancelledCompile.scope.dispatch({
  id: 2,
  packet: arrayBuffer(cancelledCompile.context, stopPacket),
});
for (let attempt = 0; attempt < 100 && !cancelledCompile.messages.some((value) => value.id === 2 && "packet" in value); attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
assert.equal(cancelledCompile.messages.some((value) => value.id === 2 && "packet" in value), true);

const compressed = createHarness();
await waitForMessage(compressed, "workerBootstrapRequest");
const fullWasm = [0, 97, 115, 109, 1, 0, 0, 0];
const packedWasm = gzipSync(Buffer.from(fullWasm));
compressed.scope.dispatch({
  type: "workerBootstrap",
  protocol,
  wasm: arrayBuffer(compressed.context, packedWasm),
});
for (let attempt = 0; attempt < 100 && typeof compressed.context.__resolveWasmInit !== "function"; attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
assert.equal(typeof compressed.context.__resolveWasmInit, "function", JSON.stringify(compressed.messages));
assert.deepEqual(Array.from(compressed.context.__receivedWasmBytes), fullWasm);
compressed.context.__resolveWasmInit();
assert.equal((await waitForMessage(compressed, "workerReady")).length, 1);

let releaseDecompression;
let decoding;
class DeferredDecompressionStream {
  constructor(format) {
    assert.equal(format, "gzip");
    return new TransformStream({
      transform(_chunk, controller) {
        return new Promise((resolve) => {
          releaseDecompression = () => {
            controller.enqueue(vm.runInContext("new Uint8Array([0, 97, 115, 109, 1])", decoding.context));
            resolve();
          };
        });
      },
    });
  }
}
decoding = createHarness({ DecompressionStream: DeferredDecompressionStream });
await waitForMessage(decoding, "workerBootstrapRequest");
decoding.scope.dispatch({
  type: "workerBootstrap",
  protocol,
  wasm: arrayBuffer(decoding.context, gzipSync(Buffer.from(rawWasm))),
});
for (let attempt = 0; attempt < 100 && typeof releaseDecompression !== "function"; attempt += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
assert.equal(typeof releaseDecompression, "function");
decoding.scope.dispatch({
  type: "workerBootstrap",
  protocol,
  wasm: arrayBuffer(decoding.context, rawWasm),
});
releaseDecompression();
assert.equal((await waitForMessage(decoding, "workerFailure")).length, 1);
assert.equal(decoding.context.__receivedWasmBytes, undefined);
assert.equal(decoding.messages.some((value) => value.type === "workerReady"), false);

const corruptBytes = gzipSync(Buffer.from(fullWasm));
corruptBytes[corruptBytes.length - 1] ^= 0xff;
const corrupt = createHarness();
await waitForMessage(corrupt, "workerBootstrapRequest");
corrupt.scope.dispatch({
  type: "workerBootstrap",
  protocol,
  wasm: arrayBuffer(corrupt.context, corruptBytes),
});
assert.equal((await waitForMessage(corrupt, "workerFailure")).length, 1);
assert.equal(corrupt.messages.some((value) => value.type === "workerReady"), false);

class OversizeDecompressionStream {
  constructor(format) {
    assert.equal(format, "gzip");
    return new TransformStream({
      transform(_chunk, controller) {
        const chunk = vm.runInContext("new Uint8Array(1)", oversized.context);
        Object.defineProperty(chunk, "byteLength", { value: 64 * 1024 * 1024 + 1 });
        controller.enqueue(chunk);
      },
    });
  }
}
const oversized = createHarness({ DecompressionStream: OversizeDecompressionStream });
await waitForMessage(oversized, "workerBootstrapRequest");
oversized.scope.dispatch({
  type: "workerBootstrap",
  protocol,
  wasm: arrayBuffer(oversized.context, [0x1f, 0x8b, 0, 0]),
});
assert.equal((await waitForMessage(oversized, "workerFailure")).length, 1);
assert.equal(oversized.messages.some((value) => value.type === "workerReady"), false);
console.log("worker bootstrap ok");
