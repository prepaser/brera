import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";

const outfile = "build/runtime/host-bridge-test.mjs";
await build({ entryPoints: ["web/runtime/runtime-host-bridge.ts"], outfile, bundle: true, format: "esm", platform: "node" });
const { RuntimeHostBridge } = await import(pathToFileURL(`${process.cwd()}/${outfile}`).href);
const signal = new AbortController().signal;
const encoded = [];
const written = [];
const host = { writeFile: async (path, data) => written.push({ path, data }) };
const bridge = new RuntimeHostBridge({
  host,
  hooks: {},
  isDisposed: () => false,
  lifecycleEpoch: () => 0,
  request: async (request) => {
    assert.equal(request.type, "encodeSaveDocument");
    encoded.push(request);
    return { type: "bytes", data: Uint8Array.of(1, 2, 3) };
  },
});
for (const request of [
  { kind: "readFile", path: "data.txt" },
  { kind: "displayLine", index: 0n },
  { kind: "spriteState", name: "sprite", property: "width" },
  { kind: "asyncWait", handle: 1, timeoutMs: null },
]) {
  const revision = bridge.hostMutationRevision();
  bridge.setWait(0, 1, request);
  assert.equal(bridge.hostWaitAllowsSelectionReplacement(), true, request.kind);
  assert.equal(bridge.hostMutationRevision(), revision, request.kind);
}
for (const request of [
  { kind: "writeFile", path: "data.txt", data: Uint8Array.of(1) },
  { kind: "graphics", command: "createFromFile", arguments: [] },
  { kind: "graphics", command: "save", arguments: [] },
]) {
  const revision = bridge.hostMutationRevision();
  bridge.setWait(0, 1, request);
  assert.equal(bridge.hostWaitAllowsSelectionReplacement(), request.command === "createFromFile", request.kind);
  assert.equal(bridge.hostMutationRevision(), revision + 1, request.kind);
}
const futureTimePoint = bridge.timePoint() + 864_000_000_000n;
bridge.restoreTimePoint(futureTimePoint);
const generatedTimePoint = await bridge.dispatchHostRequest({ kind: "timePoint" }, signal);
assert.equal(generatedTimePoint.type, "integer");
assert.ok(generatedTimePoint.value > futureTimePoint);
const document = { code: 1n, version: 0n, description: "", characters: [], variables: [], userCharacterVariables: ["LOCALNAME"] };
for (const kind of ["writeSaveData", "writeDataFile"]) {
  for (const compressed of [false, true]) {
    assert.deepEqual(await bridge.dispatchHostRequest({ kind, path: "slot.sav", fileType: 1, document, binary: true, utf8: false, compressed }, signal), { type: "unit" });
    assert.equal(encoded.at(-1).compressed, compressed);
    assert.deepEqual(encoded.at(-1).document.userCharacterVariables, ["LOCALNAME"]);
    assert.equal(written.at(-1).path, "slot.sav");
  }
}
const codecRequests = [];
let releaseRead;
const codecBridge = new RuntimeHostBridge({
  host: {
    readFile: () => new Promise((resolve) => { releaseRead = () => resolve(Uint8Array.of(1)); }),
    writeFile: async () => {},
  },
  hooks: {},
  isDisposed: () => false,
  lifecycleEpoch: () => 0,
  request: async (request) => {
    codecRequests.push(request);
    return request.type === "encodeSaveDocument"
      ? { type: "bytes", data: Uint8Array.of(1) }
      : { type: "saveDocument", document };
  },
});
const pendingRead = codecBridge.dispatchHostRequest({ kind: "readSaveData", path: "slot.sav" }, signal);
releaseRead();
await pendingRead;
assert.equal(codecRequests.at(-1).type, "decodeSaveDocument");
await codecBridge.dispatchHostRequest({ kind: "writeSaveData", path: "slot.sav", document, binary: false, utf8: true, compressed: false }, signal);
assert.equal(codecRequests.at(-1).type, "encodeSaveDocument");
const headerSizes = [];
let scans = 0;
const menuBridge = new RuntimeHostBridge({
  host: {
    readFile: async () => null,
    createSaveHeaderReader() {
      scans++;
      return async () => new Blob([Uint8Array.of(0x89, 0x45, 0x52, 0x41), new Uint8Array(32000)]);
    },
  },
  hooks: {},
  request: async request => {
    assert.equal(request.type, "decodeSaveHeader");
    headerSizes.push(request.data.length);
    return headerSizes.length === 2 ? { type: "error", message: "truncated" } : { type: "saveDocument", document };
  },
});
for (const [path, scanRemaining] of [["save00.sav", 1], ["save99.sav", 0], ["save00.sav", 0]]) {
  await menuBridge.dispatchHostRequest({ kind: "readSaveHeader", path, scanRemaining }, signal);
}
assert.equal(scans, 2);
assert.equal(headerSizes.length, 4);
assert.ok(headerSizes[0] < 32004 && headerSizes[1] < 32004 && headerSizes[2] === 32004 && headerSizes[3] < 32004);

const rejectingBridge = new RuntimeHostBridge({
  host,
  hooks: {},
  isDisposed: () => false,
  lifecycleEpoch: () => 0,
  request: async () => ({ type: "error", message: "legacy framing collision" }),
});
const beforeFailure = written.length;
await assert.rejects(rejectingBridge.dispatchHostRequest({ kind: "writeSaveData", path: "slot.sav", document, binary: false, utf8: true, compressed: false }, signal), /legacy framing collision/);
assert.equal(written.length, beforeFailure);
host.listFiles = async (path, recursive) => {
  assert.equal(recursive, false);
  return { paths: [], found: path === "dat" };
};
assert.deepEqual(await bridge.dispatchHostRequest({ kind: "directoryExists", path: "dat" }, signal), { type: "integer", value: 1 });
assert.deepEqual(await bridge.dispatchHostRequest({ kind: "directoryExists", path: "missing" }, signal), { type: "integer", value: 0 });
host.directoryExists = async () => false;
host.listFiles = async () => { throw new Error("directory probe should not enumerate files"); };
assert.deepEqual(await bridge.dispatchHostRequest({ kind: "directoryExists", path: "dat" }, signal), { type: "integer", value: 0 });
await assert.rejects(bridge.dispatchHostRequest({ kind: "memoryUsage" }, signal), /unavailable/);
host.memoryUsage = async () => 123456789n;
assert.deepEqual(await bridge.dispatchHostRequest({ kind: "memoryUsage" }, signal), { type: "integer", value: 123456789n });
for (const value of [-1n, 1n << 63n, 123, "123"]) {
  host.memoryUsage = async () => value;
  await assert.rejects(bridge.dispatchHostRequest({ kind: "memoryUsage" }, signal), /invalid native memory/);
}
const pending = new AbortController();
host.memoryUsage = () => new Promise(() => {});
const read = bridge.dispatchHostRequest({ kind: "memoryUsage" }, pending.signal);
pending.abort(new Error("cancel memory read"));
await assert.rejects(read, /cancel memory read/);
for (const focusColor of [0xffff00, 0x123456]) {
  host.htmlLayout = async (html, operation, argument, requestSignal, color) => {
    assert.equal(html, "<shape type='foo' param='1'>");
    assert.equal(operation, "length");
    assert.equal(argument, 1n);
    assert.equal(requestSignal, signal);
    assert.equal(color, focusColor);
    return { integer: 42, strings: [] };
  };
  assert.deepEqual(await bridge.dispatchHostRequest({
    kind: "htmlLayout", html: "<shape type='foo' param='1'>", operation: "length",
    argument: 1n, focusColor,
  }, signal), { type: "htmlLayout", integer: 42, strings: [] });
}
for (const cancelled of [false, true]) {
  let releaseExchange;
  let exchangeStarted;
  const started = new Promise(resolve => { exchangeStarted = resolve; });
  const exchange = new Promise(resolve => { releaseExchange = resolve; });
  const requests = [];
  let state = "waitingHost";
  const ordered = new RuntimeHostBridge({
    host: { readFile: async () => Uint8Array.of(7) },
    hooks: { hostExchange: () => { exchangeStarted(); return exchange; } },
    isDisposed: () => false,
    lifecycleEpoch: () => 0,
    state: () => state,
    setState: value => { state = value; },
    request: async request => { requests.push(request); return { type: "event", event: { type: "yield" } }; },
    resumeFromResponse() {},
    failRuntime(error) { throw error; },
  });
  const request = { kind: "readFile", path: "data.txt" };
  ordered.setWait(0, 1, request);
  ordered.handleHostRequest(0, 1, request);
  await started;
  assert.equal(requests.length, 0, "host response must wait for digest completion");
  if (cancelled) ordered.invalidateLifecycle();
  else releaseExchange();
  await ordered.drainWaits();
  assert.equal(requests.length, cancelled ? 0 : 1);
  if (cancelled) releaseExchange();
}
{
  let state = "waitingHost";
  const recorded = futureTimePoint + 864_000_000_000n;
  const replayBridge = new RuntimeHostBridge({
    host: {},
    hooks: { resolveHost: () => ({ type: "integer", value: recorded }) },
    isDisposed: () => false,
    lifecycleEpoch: () => 0,
    state: () => state,
    setState: value => { state = value; },
    request: async () => ({ type: "event", event: { type: "yield" } }),
    resumeFromResponse() {},
    failRuntime(error) { throw error; },
  });
  const request = { kind: "timePoint" };
  const previous = replayBridge.timePoint();
  replayBridge.setWait(0, 1, request);
  replayBridge.handleHostRequest(0, 1, request);
  await replayBridge.drainWaits();
  assert.equal(replayBridge.timePoint(), recorded);
  assert.ok((await replayBridge.dispatchHostRequest(request, signal)).value > recorded);
  replayBridge.restoreTimePoint(previous);
  assert.equal(replayBridge.timePoint(), previous);
}
console.log("runtime host bridge ok");
