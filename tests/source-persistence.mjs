import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/source-persistence-test.mjs";
await build({
  stdin: {
    contents: 'export { encodeEditedSource, sourceTarget } from "./web/runtime/source-persistence.ts"; export { ConditionalWriteUnsupportedError } from "./web/runtime/provider-types.ts"; export { LocalFileProvider } from "./web/runtime/provider-local.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "esm",
  platform: "browser",
  outfile,
});
const { encodeEditedSource, sourceTarget, ConditionalWriteUnsupportedError, LocalFileProvider } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`
);

const { outputFiles: [{ text: cycleBundle }] } = await build({
  stdin: {
    contents: 'export { sourceTarget } from "./web/runtime/source-persistence.ts"; export { WebDavFileProvider } from "./web/runtime/provider-webdav.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "iife",
  platform: "browser",
  globalName: "BreraProviderCycleTest",
  write: false,
});
const cycleExports = Function(`${cycleBundle}\nreturn BreraProviderCycleTest;`)();
assert.equal(typeof cycleExports.sourceTarget, "function");
assert.equal(typeof cycleExports.WebDavFileProvider, "function");

const encoder = new TextEncoder();
const plain = encodeEditedSource(encoder.encode("old\n"), "new\n");
assert.equal(new TextDecoder().decode(plain), "new\n");

const bomCrlf = new Uint8Array([0xef, 0xbb, 0xbf, ...encoder.encode("old\r\n")]);
const preserved = encodeEditedSource(bomCrlf, "new\nline\n");
assert.deepEqual([...preserved.slice(0, 3)], [0xef, 0xbb, 0xbf]);
assert.equal(new TextDecoder().decode(preserved.slice(3)), "new\r\nline\r\n");

const shiftJis = new Uint8Array([0x82, 0xa0, 0x0d, 0x0a]);
const converted = encodeEditedSource(shiftJis, "edited\n");
assert.deepEqual([...converted.slice(0, 3)], [0xef, 0xbb, 0xbf]);
assert.equal(new TextDecoder().decode(converted.slice(3)), "edited\r\n");

const utf16le = new Uint8Array([0xff, 0xfe, 0x6f, 0x00, 0x6c, 0x00, 0x64, 0x00, 0x0d, 0x00, 0x0a, 0x00]);
const editedUtf16 = encodeEditedSource(utf16le, "new\n");
assert.deepEqual([...editedUtf16.slice(0, 2)], [0xff, 0xfe]);
assert.equal(new TextDecoder("utf-16le").decode(editedUtf16.slice(2)), "new\r\n");

const crOnly = encodeEditedSource(encoder.encode("old\rold\r"), "new\nline\n");
assert.equal(new TextDecoder().decode(crOnly), "new\rline\r");

let stored = encoder.encode("old\n");
const writes = [];
const provider = {
  kind: "local",
  identity: "fixture",
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list() {
    return [];
  },
  async readFile() {
    return stored.slice();
  },
  async writeFile(_path, data) {
    stored = data.slice();
    writes.push(stored);
  },
  async deleteFile() {},
};
const target = sourceTarget(
  provider,
  { path: "ERB/MAIN.ERB", text: "old\n", layer: 0 },
  "Project · local",
);
assert.equal(target.writable, true);
await target.write("new\n");
assert.equal(new TextDecoder().decode(stored), "new\n");
assert.equal(writes.length, 1);
assert.equal(target.lastWrite.provider, provider);
assert.equal(target.lastWrite.path, "ERB/MAIN.ERB");
assert.equal(target.lastWrite.digest,
  [...new Uint8Array(await crypto.subtle.digest("SHA-256", stored))].map(byte => byte.toString(16).padStart(2, "0")).join(""));
stored = encoder.encode("external\n");
await assert.rejects(() => target.validate(), /changed outside Brera/);
await assert.rejects(() => target.write("overwrite\n"), /changed outside Brera/);

let renamedPath = "ERB/MAIN.ERB";
let renamedStored = encoder.encode("old\n");
const renamedProvider = {
  ...provider,
  async list(path) {
    if (!path) return [{ path: "ERB", directory: true }];
    if (path === "ERB") return [{ path: renamedPath, directory: false }];
    return [];
  },
  async readFile(path) {
    return path === renamedPath ? renamedStored.slice() : null;
  },
  async writeFile(path, data) {
    assert.equal(path, renamedPath);
    renamedStored = data.slice();
  },
};
const renamedTarget = sourceTarget(
  renamedProvider,
  { path: "ERB/main.erb", text: "old\n", layer: 0 },
  "Project · renamed",
);
await renamedTarget.validate();
await renamedTarget.write("new\n");
assert.equal(new TextDecoder().decode(renamedStored), "new\n");

renamedStored = encoder.encode("external\n");
await assert.rejects(() => renamedTarget.validate(), /changed outside Brera/);

const ambiguousRenameProvider = {
  ...renamedProvider,
  async list(path) {
    if (path === "ERB") {
      return [
        { path: "ERB/MAIN.ERB", directory: false },
        { path: "ERB/Main.erb", directory: false },
      ];
    }
    return renamedProvider.list(path);
  },
};
await assert.rejects(
  () => sourceTarget(
    ambiguousRenameProvider,
    { path: "ERB/main.erb", text: "old\n", layer: 0 },
    "Project · ambiguous rename",
  ).validate(),
  /ambiguous case-insensitive matches/,
);

stored = encoder.encode("conditional\n");
let conditionalWrites = 0;
const conditionalReleases = [];
const conditionalProvider = {
  ...provider,
  async writeFileIfUnchanged(_path, data, expected) {
    assert.deepEqual(expected, encoder.encode("conditional\n"));
    conditionalWrites += 1;
    stored = data.slice();
    return true;
  },
  async writeFile() {
    assert.fail("conditional save used an unconditional write");
  },
  releaseFileWriteOwnership(path, written) {
    conditionalReleases.push([path, new TextDecoder().decode(written)]);
  },
};
await sourceTarget(
  conditionalProvider,
  { path: "ERB/MAIN.ERB", text: "conditional\n", layer: 0 },
  "Project · conditional",
).write("saved\n");
assert.equal(conditionalWrites, 1);
assert.equal(new TextDecoder().decode(stored), "saved\n");
assert.deepEqual(conditionalReleases, [["ERB/MAIN.ERB", "saved\n"]]);

stored = encoder.encode("conditional\n");
const committedAbort = new AbortController();
const committedAbortProvider = {
  ...provider,
  async writeFileIfUnchanged(_path, data) {
    stored = data.slice();
    committedAbort.abort();
    return true;
  },
};
const committedAbortResult = await sourceTarget(
  committedAbortProvider,
  { path: "ERB/MAIN.ERB", text: "conditional\n", layer: 0 },
  "Project · committed abort",
).write("saved\n", committedAbort.signal);
assert.deepEqual(committedAbortResult, { committed: true });
assert.equal(new TextDecoder().decode(stored), "saved\n");

stored = encoder.encode("conditional\n");
const interruptedAbort = new AbortController();
const interruptedAbortProvider = {
  ...provider,
  async writeFileIfUnchanged(_path, data, _expected, signal) {
    stored = data.slice();
    interruptedAbort.abort();
    throw signal.reason;
  },
};
const interruptedAbortResult = await sourceTarget(
  interruptedAbortProvider,
  { path: "ERB/MAIN.ERB", text: "conditional\n", layer: 0 },
  "Project · interrupted abort",
).write("saved\n", interruptedAbort.signal);
assert.deepEqual(interruptedAbortResult, { committed: true });
assert.equal(new TextDecoder().decode(stored), "saved\n");

stored = encoder.encode("conditional\n");
const rejectedConditionalProvider = {
  ...provider,
  async writeFileIfUnchanged() {
    stored = encoder.encode("external\n");
    return false;
  },
  async writeFile() {
    assert.fail("rejected conditional save wrote unconditionally");
  },
  async restoreFileIfOwned() {
    assert.fail("rejected conditional save attempted recovery");
  },
};
await assert.rejects(
  sourceTarget(
    rejectedConditionalProvider,
    { path: "ERB/MAIN.ERB", text: "conditional\n", layer: 0 },
    "Project · conditional",
  ).write("saved\n"),
  /changed outside Brera/,
);
assert.equal(new TextDecoder().decode(stored), "external\n");

stored = encoder.encode("original\n");
let unsupportedReads = 0;
const unsupportedProvider = {
  ...provider,
  async readFile() { unsupportedReads += 1; return stored.slice(); },
  async writeFileIfUnchanged() { throw new ConditionalWriteUnsupportedError("strong ETag required"); },
};
const unsupportedTarget = sourceTarget(
  unsupportedProvider,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Project · unsupported validator",
);
await assert.rejects(unsupportedTarget.write("new\n"), /strong ETag required/);
assert.equal(unsupportedReads, 1);
assert.equal(new TextDecoder().decode(stored), "original\n");

const original = encoder.encode("original\n");
stored = original.slice();
let corrupt = true;
const corruptProvider = {
  ...provider,
  async writeFile(_path, data) {
    stored = corrupt ? new Uint8Array([0]) : data.slice();
    corrupt = false;
  },
  async restoreFileIfOwned(_path, data) {
    stored = data.slice();
    return true;
  },
};
await assert.rejects(
  sourceTarget(
    corruptProvider,
    { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
    "Extension · webdav",
  ).write("broken\n"),
  /verification failed/,
);
assert.deepEqual(stored, original);

stored = original.slice();
const external = encoder.encode("external\n");
const externalEdit = {
  ...provider,
  async writeFile() {
    stored = external.slice();
  },
  async restoreFileIfOwned() {
    return false;
  },
};
await assert.rejects(
  sourceTarget(
    externalEdit,
    { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
    "Extension · webdav",
  ).write("broken\n"),
  (error) => error.name === "SourceWriteUncertainError" && /verification failed/.test(error.message),
);
assert.deepEqual(stored, external);

stored = original.slice();
const rollbackFailure = {
  ...provider,
  async writeFile() {
    stored = Uint8Array.of(0);
  },
  async restoreFileIfOwned() {
    return true;
  },
};
await assert.rejects(
  sourceTarget(
    rollbackFailure,
    { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
    "Extension · webdav",
  ).write("broken\n"),
  (error) => error instanceof AggregateError &&
    error.name === "SourceWriteUncertainError" &&
    error.errors.some((entry) => /rollback verification failed/.test(entry.message)),
);

stored = original.slice();
let transientRollbackAttempts = 0;
const transientRollback = {
  ...provider,
  async writeFileIfUnchanged(_path, _data, expected) {
    assert.deepEqual(stored, expected);
    stored = Uint8Array.of(0);
    return true;
  },
  async restoreFileIfOwned(_path, data) {
    transientRollbackAttempts += 1;
    if (transientRollbackAttempts === 1) throw new Error("temporary rollback outage");
    stored = data.slice();
    return true;
  },
};
const transientRollbackTarget = sourceTarget(
  transientRollback,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Extension · webdav",
);
await assert.rejects(
  transientRollbackTarget.write("broken\n"),
  /failed to save and restore/,
);
await transientRollbackTarget.validate();
assert.equal(transientRollbackAttempts, 2);
assert.deepEqual(stored, original);

stored = encoder.encode("original\n");
let verificationRead = 0;
const transientReleases = [];
const transientVerification = {
  ...provider,
  async readFile() {
    verificationRead += 1;
    if (verificationRead === 2) throw new Error("transient read failure");
    return stored.slice();
  },
  async writeFileIfUnchanged(_path, data, expected) {
    if (stored.length !== expected.length || stored.some((value, index) => value !== expected[index])) {
      return false;
    }
    stored = data.slice();
    return true;
  },
  releaseFileWriteOwnership(_path, written) {
    transientReleases.push(new TextDecoder().decode(written));
  },
};
const transientTarget = sourceTarget(
  transientVerification,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Project · transient",
);
await assert.rejects(transientTarget.write("saved\n"), (error) =>
  error.name === "SourceWriteUncertainError" && /may have committed.*transient read failure/.test(error.message));
await transientTarget.write("saved again\n");
assert.equal(new TextDecoder().decode(stored), "saved again\n");
assert.deepEqual(transientReleases, ["saved\n", "saved again\n"]);

stored = encoder.encode("original\n");
let verificationStarted;
const verificationWaiting = new Promise((resolve) => { verificationStarted = resolve; });
let releaseVerification;
const verificationGate = new Promise((resolve) => { releaseVerification = resolve; });
let verificationSignal;
let readAfterCommit = false;
let blockVerification = true;
const stalledVerification = {
  ...provider,
  async readFile(_path, signal) {
    if (readAfterCommit && blockVerification) {
      verificationSignal = signal;
      verificationStarted();
      await verificationGate;
    }
    return stored.slice();
  },
  async writeFileIfUnchanged(_path, data, expected) {
    assert.deepEqual(stored, expected);
    stored = data.slice();
    readAfterCommit = true;
    return true;
  },
};
const stalledTarget = sourceTarget(
  stalledVerification,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Project · stalled verification",
);
const verificationCancel = new AbortController();
const stalledWrite = stalledTarget.write("committed\n", verificationCancel.signal);
await verificationWaiting;
verificationCancel.abort();
await assert.rejects(stalledWrite, (error) => error.name === "SourceWriteUncertainError");
assert.equal(verificationSignal.aborted, true);
assert.equal(new TextDecoder().decode(stored), "committed\n");
blockVerification = false;
await stalledTarget.write("retry\n");
assert.equal(new TextDecoder().decode(stored), "retry\n");
releaseVerification();

stored = encoder.encode("original\n");
let ambiguousReadStarted;
const ambiguousReadWaiting = new Promise((resolve) => { ambiguousReadStarted = resolve; });
let unavailable = false;
const uncertainProvider = {
  ...provider,
  async readFile(_path, signal) {
    if (unavailable) {
      ambiguousReadStarted();
      return new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason), { once: true }));
    }
    return stored.slice();
  },
  async writeFileIfUnchanged(_path, data) {
    stored = data.slice();
    unavailable = true;
    throw new Error("write response lost");
  },
  async restoreFileIfOwned() { assert.fail("uncertain commit was blindly restored"); },
};
const uncertainTarget = sourceTarget(
  uncertainProvider,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Project · uncertain write",
);
const uncertainCancel = new AbortController();
const uncertainWrite = uncertainTarget.write("possibly saved\n", uncertainCancel.signal);
await ambiguousReadWaiting;
uncertainCancel.abort();
await assert.rejects(uncertainWrite, (error) => error.name === "SourceWriteUncertainError");
assert.equal(new TextDecoder().decode(stored), "possibly saved\n");
unavailable = false;
await uncertainTarget.validate();

stored = encoder.encode("original\n");
let timedOutSignal;
const timeoutProvider = {
  ...provider,
  async readFile(_path, signal) {
    if (timedOutSignal !== undefined) return new Promise(() => {});
    if (stored[0] !== "o".charCodeAt(0)) {
      timedOutSignal = signal;
      return new Promise(() => {});
    }
    return stored.slice();
  },
  async writeFile(_path, data) { stored = data.slice(); },
};
const timeoutTarget = sourceTarget(
  timeoutProvider,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Project · verification timeout",
);
const originalSetTimeout = globalThis.setTimeout;
try {
  globalThis.setTimeout = (callback, delay, ...args) => originalSetTimeout(callback, delay === 30_000 ? 5 : delay, ...args);
  await assert.rejects(timeoutTarget.write("saved\n"), (error) =>
    error.name === "SourceWriteUncertainError" && /timed out/.test(error.message));
  assert.equal(timedOutSignal.aborted, true);
  assert.equal(new TextDecoder().decode(stored), "saved\n");
} finally {
  globalThis.setTimeout = originalSetTimeout;
}

stored = encoder.encode("original\n");
let serialWriteStarted;
const serialWriteWaiting = new Promise((resolve) => { serialWriteStarted = resolve; });
let releaseSerialWrite;
const serialWriteReleased = new Promise((resolve) => { releaseSerialWrite = resolve; });
let serialWrites = 0;
const serialProvider = {
  ...provider,
  async readFile() {
    return stored.slice();
  },
  async writeFileIfUnchanged(_path, data, expected) {
    assert.deepEqual(stored, expected);
    serialWrites += 1;
    stored = data.slice();
    if (serialWrites === 1) {
      serialWriteStarted();
      await serialWriteReleased;
    }
    return true;
  },
};
const serialTarget = sourceTarget(
  serialProvider,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Project · serial",
);
const firstSerialWrite = serialTarget.write("first\n");
await serialWriteWaiting;
const secondSerialWrite = serialTarget.write("second\n");
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(serialWrites, 1);
releaseSerialWrite();
await Promise.all([firstSerialWrite, secondSerialWrite]);
assert.equal(new TextDecoder().decode(stored), "second\n");

stored = encoder.encode("original\n");
let cancellationWriteStarted;
const cancellationWriteWaiting = new Promise((resolve) => { cancellationWriteStarted = resolve; });
let releaseCancellationWrite;
const cancellationWriteReleased = new Promise((resolve) => { releaseCancellationWrite = resolve; });
let cancellationWrites = 0;
const cancellationProvider = {
  ...provider,
  async writeFileIfUnchanged(_path, data, expected) {
    assert.deepEqual(stored, expected);
    cancellationWrites += 1;
    stored = data.slice();
    if (cancellationWrites === 1) {
      cancellationWriteStarted();
      await cancellationWriteReleased;
    }
    return true;
  },
};
const cancellationTarget = sourceTarget(
  cancellationProvider,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Project · queued cancellation",
);
const firstCancellationWrite = cancellationTarget.write("first\n");
await cancellationWriteWaiting;
const queuedCancellation = new AbortController();
const secondCancellationWrite = cancellationTarget.write("second\n", queuedCancellation.signal);
queuedCancellation.abort();
await assert.rejects(secondCancellationWrite, (error) => error?.name === "AbortError");
assert.equal(cancellationWrites, 1);
releaseCancellationWrite();
await firstCancellationWrite;
await cancellationTarget.write("third\n");
assert.equal(new TextDecoder().decode(stored), "third\n");

stored = encoder.encode("original\n");
let ambiguousWrite = true;
const ambiguousReleases = [];
const ambiguousProvider = {
  ...provider,
  async writeFileIfUnchanged(_path, data, expected) {
    if (stored.length !== expected.length || stored.some((value, index) => value !== expected[index])) {
      return false;
    }
    stored = data.slice();
    if (ambiguousWrite) {
      ambiguousWrite = false;
      throw new Error("lost write response");
    }
    return true;
  },
  releaseFileWriteOwnership(_path, data) {
    ambiguousReleases.push(new TextDecoder().decode(data));
  },
};
const ambiguousTarget = sourceTarget(
  ambiguousProvider,
  { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 },
  "Project · ambiguous",
);
assert.deepEqual(await ambiguousTarget.write("saved\n"), { committed: true });
assert.equal(new TextDecoder().decode(stored), "saved\n");
assert.deepEqual(ambiguousReleases, ["saved\n"]);
await ambiguousTarget.write("saved again\n");
assert.equal(new TextDecoder().decode(stored), "saved again\n");

{
  let localBytes = encoder.encode("original\n");
  let committed = false;
  let missVerification = true;
  const localFile = {
    kind: "file",
    name: "MAIN.ERB",
    async getFile() {
      if (committed && missVerification) {
        missVerification = false;
        throw new DOMException("temporarily unavailable", "NotFoundError");
      }
      return new File([localBytes], "MAIN.ERB");
    },
    async createWritable() {
      let staged;
      return {
        async write(data) { staged = new Uint8Array(data); },
        async close() { localBytes = staged; committed = true; },
        async abort() {},
      };
    },
  };
  const localProvider = new LocalFileProvider({
    kind: "directory",
    name: "fixture",
    async getFileHandle() { return localFile; },
  });
  const localTarget = sourceTarget(
    localProvider,
    { path: "MAIN.ERB", text: "original\n", layer: 0 },
    "Project · post-commit read",
  );
  await assert.rejects(localTarget.write("saved\n"), { name: "SourceWriteUncertainError" });
  assert.equal(new TextDecoder().decode(localBytes), "saved\n");
  await localTarget.write("saved\n");
  assert.equal(new TextDecoder().decode(localBytes), "saved\n");
}

{
  let localBytes = encoder.encode("original\n");
  const localFile = {
    kind: "file",
    name: "MAIN.ERB",
    async getFile() { return new File([localBytes], "MAIN.ERB"); },
    async createWritable() {
      return {
        async write() {},
        async close() { localBytes = encoder.encode("external\n"); },
        async abort() {},
      };
    },
  };
  const localProvider = new LocalFileProvider({
    kind: "directory",
    name: "fixture",
    async getFileHandle() { return localFile; },
  });
  const localTarget = sourceTarget(
    localProvider,
    { path: "MAIN.ERB", text: "original\n", layer: 0 },
    "Project · external after close",
  );
  await assert.rejects(localTarget.write("saved\n"), { name: "SourceWriteUncertainError" });
  await assert.rejects(localTarget.validate(), /changed outside Brera/);
  assert.equal(new TextDecoder().decode(localBytes), "external\n");
}

{
  stored = encoder.encode("original\n");
  let releaseRollback;
  let rollbackStarted;
  let rollbackSignal;
  let writes = 0;
  let reads = 0;
  const rollbackGate = new Promise((resolve) => { releaseRollback = resolve; });
  const rollbackWaiting = new Promise((resolve) => { rollbackStarted = resolve; });
  const rollbackProvider = {
    ...provider,
    async readFile() { reads += 1; return stored.slice(); },
    async writeFileIfUnchanged() { writes += 1; stored = encoder.encode("external\n"); return true; },
    async restoreFileIfOwned(_path, data, _written, signal) {
      rollbackSignal = signal;
      rollbackStarted();
      await rollbackGate;
      stored = data.slice();
      return true;
    },
  };
  const source = { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 };
  const rollbackTarget = sourceTarget(rollbackProvider, source, "Project · rollback");
  const cancelRollback = new AbortController();
  const attempt = rollbackTarget.write("saved\n", cancelRollback.signal);
  await rollbackWaiting;
  cancelRollback.abort();
  await assert.rejects(attempt, { name: "SourceWriteUncertainError" });
  assert.equal(rollbackSignal.aborted, true);
  const before = reads;
  const cancelQueued = new AbortController();
  const otherTarget = sourceTarget(rollbackProvider, source, "Project · second editor");
  const queued = otherTarget.write("other\n", cancelQueued.signal);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(reads, before);
  assert.equal(writes, 1);
  cancelQueued.abort();
  await assert.rejects(queued, { name: "AbortError" });
  releaseRollback();
  await rollbackTarget.validate();
  assert.equal(new TextDecoder().decode(stored), "original\n");
}

{
  stored = encoder.encode("original\n");
  let releaseRollback;
  let rollbackStarted;
  let writes = 0;
  const rollbackGate = new Promise((resolve) => { releaseRollback = resolve; });
  const rollbackWaiting = new Promise((resolve) => { rollbackStarted = resolve; });
  const rollbackProvider = {
    ...provider,
    async readFile() { return stored.slice(); },
    async writeFileIfUnchanged() { writes += 1; stored = encoder.encode("external\n"); return true; },
    async restoreFileIfOwned(_path, data) {
      rollbackStarted();
      await rollbackGate;
      stored = data.slice();
      return true;
    },
  };
  const source = { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 };
  const rollbackTarget = sourceTarget(rollbackProvider, source, "Project · rollback timeout");
  const nativeSetTimeout = globalThis.setTimeout;
  globalThis.setTimeout = (callback, delay, ...args) =>
    nativeSetTimeout(callback, delay === 30_000 ? 0 : delay, ...args);
  try {
    const attempt = rollbackTarget.write("saved\n");
    await rollbackWaiting;
    await assert.rejects(attempt, { name: "SourceWriteUncertainError" });
    const otherTarget = sourceTarget(rollbackProvider, source, "Project · bounded queue");
    await assert.rejects(otherTarget.write("other\n"), { name: "SourceWriteUncertainError" });
    assert.equal(writes, 1);
  } finally {
    globalThis.setTimeout = nativeSetTimeout;
    releaseRollback();
  }
  await rollbackTarget.validate();
  assert.equal(writes, 1);
  assert.equal(new TextDecoder().decode(stored), "original\n");
}

{
  stored = encoder.encode("original\n");
  let rollbackStarted;
  let attempts = 0;
  const rollbackWaiting = new Promise((resolve) => { rollbackStarted = resolve; });
  const rollbackProvider = {
    ...provider,
    async readFile() { return stored.slice(); },
    async writeFileIfUnchanged() { stored = encoder.encode("external\n"); return true; },
    async restoreFileIfOwned(_path, data, _written, signal) {
      attempts += 1;
      if (attempts > 1) return false;
      rollbackStarted();
      return new Promise((_, reject) => signal.addEventListener("abort", () => {
        stored = data.slice();
        reject(signal.reason);
      }, { once: true }));
    },
  };
  const target = sourceTarget(rollbackProvider, { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 }, "Project · rollback acknowledgement lost");
  const cancel = new AbortController();
  const attempt = target.write("saved\n", cancel.signal);
  await rollbackWaiting;
  cancel.abort();
  await assert.rejects(attempt, { name: "SourceWriteUncertainError" });
  await target.validate();
  assert.equal(attempts, 1);
  assert.equal(new TextDecoder().decode(stored), "original\n");
}

{
  stored = encoder.encode("original\n");
  let releaseWrite;
  let writeStarted;
  let writes = 0;
  let reads = 0;
  const writeGate = new Promise((resolve) => { releaseWrite = resolve; });
  const writeWaiting = new Promise((resolve) => { writeStarted = resolve; });
  const lateProvider = {
    ...provider,
    async readFile() { reads += 1; return stored.slice(); },
    async writeFileIfUnchanged(_path, data) {
      writes += 1;
      stored = data.slice();
      if (writes === 1) {
        writeStarted();
        await writeGate;
      }
      return true;
    },
  };
  const source = { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 };
  const target = sourceTarget(lateProvider, source, "Project · uncertain write");
  const cancel = new AbortController();
  const attempt = target.write("saved\n", cancel.signal);
  await writeWaiting;
  cancel.abort();
  await assert.rejects(attempt, { name: "SourceWriteUncertainError" });
  const before = reads;
  const cancelQueued = new AbortController();
  const otherTarget = sourceTarget(lateProvider, source, "Project · queued writer");
  const queued = otherTarget.write("other\n", cancelQueued.signal);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(reads, before);
  assert.equal(writes, 1);
  cancelQueued.abort();
  await assert.rejects(queued, { name: "AbortError" });
  releaseWrite();
  await target.validate();
  await target.write("newer\n");
  assert.equal(new TextDecoder().decode(stored), "newer\n");
}

{
  let readStarted;
  let blocked = true;
  const readWaiting = new Promise((resolve) => { readStarted = resolve; });
  const stalledProvider = {
    ...provider,
    async readFile() {
      if (!blocked) return encoder.encode("original\n");
      readStarted();
      return new Promise(() => {});
    },
  };
  const target = sourceTarget(stalledProvider, { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 }, "Project · cancelled validation");
  const cancel = new AbortController();
  const attempt = target.validate(cancel.signal);
  await readWaiting;
  cancel.abort();
  await assert.rejects(attempt, { name: "AbortError" });
  const nativeSetTimeout = globalThis.setTimeout;
  globalThis.setTimeout = (callback, delay, ...args) => nativeSetTimeout(callback, delay === 30_000 ? 5 : delay, ...args);
  try {
    await assert.rejects(target.validate(), error => error.name === "TimeoutError" && /validation timed out/.test(error.message));
  } finally {
    globalThis.setTimeout = nativeSetTimeout;
  }
  blocked = false;
  await target.validate();
}

{
  stored = encoder.encode("original\n");
  let releaseWrite;
  let writeStarted;
  const writeGate = new Promise((resolve) => { releaseWrite = resolve; });
  const writeWaiting = new Promise((resolve) => { writeStarted = resolve; });
  const lateProvider = {
    ...provider,
    async readFile() { return stored.slice(); },
    async writeFileIfUnchanged(_path, data) {
      stored = data.slice();
      writeStarted();
      await writeGate;
      return true;
    },
  };
  const target = sourceTarget(lateProvider, { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 }, "Project · write timeout");
  const nativeSetTimeout = globalThis.setTimeout;
  globalThis.setTimeout = (callback, delay, ...args) =>
    nativeSetTimeout(callback, delay === 30_000 ? 0 : delay, ...args);
  try {
    const attempt = target.write("saved\n");
    await writeWaiting;
    await assert.rejects(attempt, { name: "SourceWriteUncertainError" });
  } finally {
    globalThis.setTimeout = nativeSetTimeout;
    releaseWrite();
  }
  await target.validate();
  assert.equal(new TextDecoder().decode(stored), "saved\n");
}

{
  stored = encoder.encode("original\n");
  let writeStarted;
  let commitLate;
  let writes = 0;
  const writeWaiting = new Promise((resolve) => { writeStarted = resolve; });
  const lateProvider = {
    ...provider,
    kind: "webdav",
    async readFile() { return stored.slice(); },
    async writeFileIfUnchanged(_path, data, _expected, signal) {
      writes += 1;
      if (writes > 1) { stored = data.slice(); return true; }
      writeStarted();
      return new Promise((_, reject) => signal.addEventListener("abort", () => {
        commitLate = () => { stored = data.slice(); };
        reject(signal.reason);
      }, { once: true }));
    },
  };
  const target = sourceTarget(lateProvider, { path: "ERB/MAIN.ERB", text: "original\n", layer: 0 }, "Project · late server commit");
  const cancel = new AbortController();
  const attempt = target.write("saved\n", cancel.signal);
  await writeWaiting;
  cancel.abort();
  await assert.rejects(attempt, { name: "SourceWriteUncertainError" });
  assert.equal(new TextDecoder().decode(stored), "original\n");
  commitLate();
  await target.validate();
  await target.write("newer\n");
  assert.equal(new TextDecoder().decode(stored), "newer\n");
}

for (const failure of ["disconnect", "server-error"]) {
  const savedFetch = globalThis.fetch;
  let remote = encoder.encode("original\n");
  let version = 1;
  let puts = 0;
  let commitLate;
  globalThis.fetch = async (_url, options = {}) => {
    if (options.method === "PUT") {
      puts += 1;
      const data = new Uint8Array(options.body);
      if (puts === 1) {
        commitLate = () => { remote = data.slice(); version += 1; };
        if (failure === "disconnect") throw new TypeError("connection lost after dispatch");
        return new Response(null, { status: 503 });
      }
      remote = data.slice();
      version += 1;
      return new Response(null, { status: 204, headers: { etag: `"v${version}"` } });
    }
    return new Response(remote.slice(), { status: 200, headers: { etag: `"v${version}"` } });
  };
  try {
    const webdav = new cycleExports.WebDavFileProvider("https://example.test/project/");
    const target = cycleExports.sourceTarget(webdav, { path: "MAIN.ERB", text: "original\n", layer: 0 }, "Project · WebDAV response lost");
    await assert.rejects(target.write("saved\n"), { name: "SourceWriteUncertainError" });
    assert.equal(new TextDecoder().decode(remote), "original\n");
    commitLate();
    await target.validate();
    await target.write("newer\n");
    assert.equal(new TextDecoder().decode(remote), "newer\n");
  } finally {
    globalThis.fetch = savedFetch;
  }
}

{
  const savedFetch = globalThis.fetch;
  let reads = 0;
  globalThis.fetch = async (_url, options = {}) => {
    assert.notEqual(options.method, "PUT");
    reads += 1;
    if (reads === 2) throw new TypeError("preflight unavailable");
    return new Response(encoder.encode("original\n"), { status: 200, headers: { etag: '"v1"' } });
  };
  try {
    const webdav = new cycleExports.WebDavFileProvider("https://example.test/project/");
    const target = cycleExports.sourceTarget(webdav, { path: "MAIN.ERB", text: "original\n", layer: 0 }, "Project · WebDAV preflight");
    await assert.rejects(target.write("saved\n"), (error) => error.name === "TypeError" && /preflight unavailable/.test(error.message));
  } finally {
    globalThis.fetch = savedFetch;
  }
}

{
  let storedCase = encoder.encode("old\n");
  const exactParent = {
    ...provider,
    async list(path) {
      if (path === "") return [
        { path: "ERB", directory: true },
        { path: "erb", directory: true },
      ];
      if (path === "ERB") return [{ path: "ERB/MAIN.ERB", directory: false }];
      return [];
    },
    async readFile(path) { return path === "ERB/MAIN.ERB" ? storedCase.slice() : null; },
    async writeFile(path, data) { assert.equal(path, "ERB/MAIN.ERB"); storedCase = data.slice(); },
  };
  const exactTarget = sourceTarget(exactParent, { path: "ERB/main.erb", text: "old\n", layer: 0 }, "Project · exact parent");
  await exactTarget.validate();
  await exactTarget.write("new\n");
  assert.equal(new TextDecoder().decode(storedCase), "new\n");
}

const readOnly = sourceTarget(
  { ...provider, writable: false, capabilities: { ...provider.capabilities, write: false } },
  { path: "ERB/MAIN.ERB", text: "old\n", layer: 0 },
  "Project · http",
);
assert.equal(readOnly.writable, false);

console.log("source persistence ok");
