import assert from "node:assert/strict";
import { readFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { createHash } from "node:crypto";
import { encode as referenceEncode } from "@msgpack/msgpack";

import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-replay-test-");
const { version: protocolVersion } = JSON.parse(await readFile("spec/protocol.json", "utf8"));
try {
  const output = join(directory, "replay.mjs");
  await build({ entryPoints: ["web/runtime/replay.ts"], outfile: output, bundle: true, format: "esm", platform: "node", target: "es2023" });
  const {
    ReplayRecorder,
    ReplayTrace,
    ReplayGraphicsBackup,
    replayOutcome,
    replayOutcomesEqual,
    REPLAY_VERSION,
    MAX_REPLAY_HOST_LINE_LENGTH,
    ReplayIdentityStore,
    ReplayCancellationError,
    createReplayBoundary,
    createCancellableWaiter,
    decodeReplay,
    decodeReplayFile,
    digest,
    runtimeReplayDigest,
    encodeReplay,
    isNondeterministicHost,
    projectFingerprint,
    restoreReplayMemoryOverlay,
    runReplayTransaction,
    snapshotReplayMemoryOverlay,
  } = await import(pathToFileURL(output));
  {
    const events = [];
    const backup = new ReplayGraphicsBackup();
    const transaction = (name, fail = false) => ({
      rollback() { events.push(`${name}:rollback`); if (fail) throw new Error(name); },
      commit() { events.push(`${name}:commit`); },
    });
    const adapter = {
      clientBackground: { beginReplay: () => transaction("client") },
      host: { beginReplayGraphics: async () => transaction("graphics", true) },
      backgrounds: { beginReplay: async () => transaction("background") },
    };
    const signal = new AbortController().signal;
    await backup.capture(adapter, signal, () => {});
    assert.throws(() => backup.rollback(), /graphics/);
    assert.deepEqual(events, ["graphics:rollback", "background:rollback", "client:rollback"]);
    backup.commit();
    assert.deepEqual(events.slice(3), ["graphics:commit", "background:commit", "client:commit"]);
    backup.commit();
    assert.equal(events.length, 6);

    const setup = new Error("setup");
    await assert.rejects(backup.capture(adapter, signal, () => { throw setup; }), error => error === setup);
    assert.throws(() => backup.rollbackSetup(setup), (error) =>
      error instanceof AggregateError && error.errors[0] === setup && error.errors[1].message === "graphics");
    assert.deepEqual(events.slice(6), ["graphics:rollback", "graphics:commit", "client:rollback", "client:commit"]);
    backup.commit();
    assert.equal(events.length, 10);

    const stale = new ReplayGraphicsBackup();
    await assert.rejects(stale.capture(adapter, signal, () => { throw setup; }), error => error === setup);
    stale.commit();
    assert.deepEqual(events.slice(10), ["graphics:commit", "client:commit"]);
  }
  for (const outcome of [
    { type: "needInput", generation: "3", kind: "integer" },
    { type: "debugPause", reason: "pause", function: "MAIN", source: 1, line: 2 },
    { type: "halt", result: "42" },
    { type: "fault", code: "E_TEST" },
  ]) {
    const reversed = Object.fromEntries(Object.entries(outcome).reverse());
    assert.equal(replayOutcomesEqual(outcome, reversed), true);
    const changed = { ...reversed };
    const key = Object.keys(changed).find((entry) => entry !== "type");
    changed[key] = typeof changed[key] === "number" ? changed[key] + 1 : changed[key] + "-changed";
    assert.equal(replayOutcomesEqual(outcome, changed), false);
  }
  assert.deepEqual(replayOutcome({ type: "needInput", generation: 3n, kind: "integer" }),
    { type: "needInput", generation: "3", kind: "integer" });
  const fingerprintValue = { bundle: { sources: [{ path: "ERB/MAIN.ERB", text: "@MAIN\nRETURN\n", layer: 0 }] }, extensions: [] };
  assert.equal(await projectFingerprint(fingerprintValue),
    createHash("sha256").update(referenceEncode(fingerprintValue, { useBigInt64: true })).digest("hex"));
  const largeFingerprintValue = {
    sources: [{ text: "한😀".repeat(900_000) }, { text: "original" }],
    bytes: Uint8Array.of(1, 2, 3),
  };
  const largeFingerprintExpected = createHash("sha256")
    .update(referenceEncode(largeFingerprintValue, { useBigInt64: true })).digest("hex");
  const largeFingerprintPending = projectFingerprint(largeFingerprintValue);
  largeFingerprintValue.sources[1].text = "changed";
  largeFingerprintValue.sources.push({ text: "late" });
  largeFingerprintValue.bytes[0] = 9;
  assert.equal(await largeFingerprintPending, largeFingerprintExpected);
  const digestInput = Uint8Array.of(1, 2, 3);
  const digestBeforeMutation = digest(digestInput);
  digestInput[0] = 9;
  assert.equal(await digestBeforeMutation, createHash("sha256").update(Uint8Array.of(1, 2, 3)).digest("hex"));
  assert.equal(await digest(digestInput.subarray(1)), createHash("sha256").update(Uint8Array.of(2, 3)).digest("hex"));
  const operations = [{ op: "text", text: "first\ud800" }, { op: "redraw", mode: 2 }, { op: "text", text: "last" }];
  const together = new ReplayTrace();
  const split = new ReplayTrace();
  await together.output(operations);
  await split.output(operations.slice(0, 1));
  await split.output(operations.slice(1));
  assert.equal(split.outputDigest(), together.outputDigest());
  const reordered = new ReplayTrace();
  await reordered.output([operations[1], operations[0], operations[2]]);
  assert.notEqual(reordered.outputDigest(), together.outputDigest());
  const changedRedraw = new ReplayTrace();
  await changedRedraw.output([operations[0], { op: "redraw", mode: 0 }, operations[2]]);
  assert.notEqual(changedRedraw.outputDigest(), together.outputDigest());
  const nestedOutput = { op: "htmlIsland", ops: [{ op: "button", label: "Choice", value: { type: "int", value: 4 } }, { op: "text", text: "line" }] };
  const outputWithMetadata = { metadata: true, ops: [{ value: { value: 4, metadata: 1, type: "int" }, label: "Choice", op: "button" }, { text: "line", metadata: 1, op: "text" }], op: "htmlIsland" };
  const outputBaseline = new ReplayTrace();
  const outputMetadata = new ReplayTrace();
  await outputBaseline.output([nestedOutput]);
  await outputMetadata.output([outputWithMetadata]);
  assert.equal(outputMetadata.outputDigest(), outputBaseline.outputDigest());
  assert.equal(outputBaseline.outputDigest(), createHash("sha256").update(referenceEncode(nestedOutput, { useBigInt64: true })).digest("hex"));
  const changedNestedOutput = new ReplayTrace();
  await changedNestedOutput.output([{ ...nestedOutput, ops: [{ ...nestedOutput.ops[0], value: { type: "int", value: 5 } }, nestedOutput.ops[1]] }]);
  assert.notEqual(changedNestedOutput.outputDigest(), outputBaseline.outputDigest());
  const firstHost = [{ kind: "readFile", path: "a" }, { type: "file", data: Uint8Array.of(1, 2) }];
  const secondHost = [{ kind: "fileExists", path: "b" }, { type: "integer", value: 1 }];
  await together.host(...firstHost);
  await together.host(...secondHost);
  await split.host(...firstHost);
  await split.host(...secondHost);
  assert.equal(split.hostDigest(), together.hostDigest());
  assert.equal(split.hostDigest(), together.hostDigest(), "reading a digest must not consume it");
  await reordered.host(...secondHost);
  await reordered.host(...firstHost);
  assert.notEqual(reordered.hostDigest(), together.hostDigest());
  const equivalentHost = new ReplayTrace();
  await equivalentHost.host({ path: "a", kind: "readFile", metadata: "ignored" }, { data: Uint8Array.of(1, 2), type: "file", metadata: true });
  const canonicalHost = new ReplayTrace();
  await canonicalHost.host(...firstHost);
  assert.equal(equivalentHost.hostDigest(), canonicalHost.hostDigest());
  const changedHost = new ReplayTrace();
  await changedHost.host({ kind: "readFile", path: "b" }, firstHost[1]);
  assert.notEqual(changedHost.hostDigest(), canonicalHost.hostDigest());
  const nestedHost = new ReplayTrace();
  const nestedMetadata = new ReplayTrace();
  await nestedHost.host({ kind: "asyncStart", function: "WORK", arguments: [{ type: "int", value: 2 }] }, { type: "asyncTask", status: 1, value: { type: "int", value: 3 }, error: null, timedOut: false });
  await nestedMetadata.host({ kind: "asyncStart", function: "WORK", arguments: [{ type: "int", value: 2, metadata: true }] }, { type: "asyncTask", status: 1, value: { type: "int", value: 3, metadata: true }, error: null, timedOut: false });
  assert.equal(nestedMetadata.hostDigest(), nestedHost.hostDigest());
  assert.equal(new ReplayTrace().outputDigest(), createHash("sha256").digest("hex"));
  assert.equal(new ReplayTrace().hostDigest(), createHash("sha256").digest("hex"));
  const largeOutput = { op: "text", text: "x".repeat(2 * 1024 * 1024) };
  const outputTrace = new ReplayTrace();
  const outputStarted = performance.now();
  let outputYielded = false;
  const outputTimer = setTimeout(() => { outputYielded = true; }, 0);
  await outputTrace.output([largeOutput]);
  clearTimeout(outputTimer);
  assert.equal(outputTrace.outputDigest(), createHash("sha256").update(referenceEncode(largeOutput, { useBigInt64: true })).digest("hex"));
  assert.ok(outputYielded || performance.now() - outputStarted < 16, "long output digests must yield to the event loop");
  const streamedTrace = new ReplayTrace();
  const streamedBytes = new Uint8Array(16 * 1024 * 1024);
  const streamedRequest = { kind: "readFile", path: "large" };
  const expectedStreamed = createHash("sha256").update(referenceEncode(
    [1, streamedRequest, { type: "file", data: streamedBytes }], { useBigInt64: true })).digest("hex");
  let yielded = false;
  const timer = setTimeout(() => { yielded = true; }, 0);
  const startedStreaming = performance.now();
  const streaming = streamedTrace.host(streamedRequest, { type: "file", data: streamedBytes });
  streamedBytes[0] = 1;
  await streaming;
  clearTimeout(timer);
  assert.equal(streamedTrace.hostDigest(), expectedStreamed);
  assert.ok(yielded || performance.now() - startedStreaming < 16, "long host digests must yield to the event loop");
  const sparseValues = Array.from({ length: 100_000 }, (_, index) => [index, index + 1]);
  const sparseRequest = { kind: "writeSaveData", path: "save", binary: true, compressed: false, utf8: false,
    document: { code: 1, version: 1, description: "", characters: [], variables: [{ key: "A", value: { type: "sparseIntArray", value: { dimensions: [100_000], default: 0, defaultRanges: [], values: sparseValues } } }] } };
  const sparseBaseline = new ReplayTrace();
  await sparseBaseline.host(sparseRequest, { type: "integer", value: 1 });
  const sparseSnapshot = new ReplayTrace();
  const pendingSparse = sparseSnapshot.host(sparseRequest, { type: "integer", value: 1 });
  sparseValues[99_999][1] = -1;
  sparseValues.push([100_000, 1]);
  await pendingSparse;
  assert.equal(sparseSnapshot.hostDigest(), sparseBaseline.hostDigest());
  const preAbortedDigest = new AbortController();
  preAbortedDigest.abort(new Error("digest already cancelled"));
  await assert.rejects(new ReplayTrace().host({ kind: "writeSaveData", get document() { throw new Error("unexpected projection"); } }, { type: "integer", value: 1 }, preAbortedDigest.signal), /digest already cancelled/);
  const abortedDigest = new AbortController();
  const pendingDigest = new ReplayTrace().host(streamedRequest, { type: "file", data: streamedBytes }, abortedDigest.signal);
  abortedDigest.abort(new Error("digest cancelled"));
  await assert.rejects(pendingDigest, /digest cancelled/);
  const timedSnapshot = remaining => referenceEncode({ kind: "brera-runtime-snapshot", version: 1,
    runtime: Uint8Array.of(1, 2, 3), inputTimeoutRemaining: remaining, timePoint: 1n,
    async: { nextHandle: 1, tasks: [] } }, { useBigInt64: true });
  assert.equal(await runtimeReplayDigest(timedSnapshot(1200)), await runtimeReplayDigest(timedSnapshot(800)));
  assert.notEqual(await runtimeReplayDigest(timedSnapshot(1200)), await runtimeReplayDigest(timedSnapshot(null)));
  assert.equal(await runtimeReplayDigest(timedSnapshot(null)), await digest(timedSnapshot(null)));
  for (const remaining of [null, 1200]) {
    const earlier = { kind: "brera-runtime-snapshot", version: 1, runtime: Uint8Array.of(1, 2, 3),
      inputTimeoutRemaining: remaining, async: { nextHandle: 1, tasks: [] } };
    const oldDigest = await runtimeReplayDigest(referenceEncode(earlier, { useBigInt64: true }));
    assert.equal(await runtimeReplayDigest(timedSnapshot(remaining), false), oldDigest);
  }
  assert.notEqual(await runtimeReplayDigest(timedSnapshot(1200)), await runtimeReplayDigest(referenceEncode({
    kind: "brera-runtime-snapshot", version: 1, runtime: Uint8Array.of(9), inputTimeoutRemaining: 1200, timePoint: 1n,
    async: { nextHandle: 1, tasks: [] },
  }, { useBigInt64: true })));
  const consoleSnapshot = {
    version: 1,
    columns: 80,
    maxLog: 2000,
    nextButtonGroup: 1,
    nextId: 1,
    history: [],
    open: [],
    redraw: true,
    style: 0,
    noBreak: false,
    alignment: "LEFT",
    pendingChoices: [],
    activeChoiceGeneration: null,
    choicesClickable: false,
    temporaryLineId: null,
    island: null,
  };
  const virtualRecorder = new ReplayRecorder();
  const completedTask = { handle: 1, status: 2, value: { type: "int", value: 42 }, error: null };
  const virtualSnapshot = referenceEncode({
    kind: "brera-runtime-snapshot", version: 1, runtime: Uint8Array.of(1),
    inputTimeoutRemaining: null, timePoint: 1n, async: { nextHandle: 2, tasks: [completedTask] },
  }, { useBigInt64: true });
  virtualRecorder.start("virtual", virtualSnapshot, consoleSnapshot);
  virtualRecorder.input(1, "integer", { type: "value", value: "1" });
  await virtualRecorder.host({ kind: "asyncStart", function: "TASK", arguments: [] }, { type: "integer", value: 1 });
  await virtualRecorder.host({ kind: "asyncStatus", handle: 1 }, { type: "integer", value: 2 });
  await virtualRecorder.host({ kind: "sharedMemoryAllocate", size: 1, elementType: "i32" }, { type: "integer", value: 1 });
  await virtualRecorder.host({ kind: "sharedMemoryRead", handle: 1, index: 0, raw: false }, { type: "integer", value: 42 });
  virtualRecorder.checkpoint(2, "integer", consoleSnapshot, async () => virtualSnapshot, undefined, 2);
  const virtualDocument = await virtualRecorder.snapshot();
  assert.deepEqual(virtualDocument.steps[0].asyncState, { nextHandle: 2, tasks: [completedTask] });
  assert.equal(virtualDocument.steps[0].sharedMemoryNextHandle, 2);
  assert.deepEqual(await decodeReplay(await encodeReplay(virtualDocument)), virtualDocument);
  const missingAsync = structuredClone(virtualDocument);
  missingAsync.steps[0].asyncState = null;
  await assert.rejects(async () => decodeReplay(await encodeReplay(missingAsync)), /invalid|unsupported/);
  const invalidAsync = structuredClone(virtualDocument);
  invalidAsync.steps[0].asyncState.tasks[0].handle = 2;
  await assert.rejects(async () => decodeReplay(await encodeReplay(invalidAsync)), /invalid|unsupported/);
  const invalidCursor = structuredClone(virtualDocument);
  invalidCursor.steps[0].sharedMemoryNextHandle = 0;
  await assert.rejects(async () => decodeReplay(await encodeReplay(invalidCursor)), /invalid|unsupported/);
  const recorder = new ReplayRecorder();
  assert.throws(() => new ReplayRecorder(64, 1024, { inflatedBytes: 256 * 1024 * 1024 + 1, compressedBytes: 1024 }), /supported file limit/);
  const exportRetry = new ReplayRecorder();
  exportRetry.start("retry", Uint8Array.of(1), consoleSnapshot);
  await assert.rejects(() => exportRetry.prepareExport(undefined, { inflatedBytes: 1, compressedBytes: 1024 }), /inflated bytes/);
  assert.equal(exportRetry.recording, true);
  const cancelledExport = new AbortController();
  const cancelledExportResult = exportRetry.prepareExport(cancelledExport.signal);
  cancelledExport.abort(new Error("export cancelled"));
  await assert.rejects(cancelledExportResult, /export cancelled/);
  assert.equal(exportRetry.recording, true);
  const prepared = await exportRetry.prepareExport();
  assert.equal((await decodeReplay(prepared.data)).fingerprint, "retry");
  assert.equal(exportRetry.recording, true, "publication failure must leave the recording available");
  const retry = await exportRetry.prepareExport();
  retry.commit();
  assert.equal(exportRetry.recording, false);
  assert.throws(() => prepared.commit(), /changed during export/);
  const changedExport = new ReplayRecorder();
  changedExport.start("changed", Uint8Array.of(1), consoleSnapshot);
  const outdated = await changedExport.prepareExport();
  changedExport.input(1, "integer", { type: "value", value: "1" });
  assert.throws(() => outdated.commit(), /changed during export/);
  assert.equal(changedExport.recording, true);
  const incomplete = await changedExport.prepareExport();
  assert.match(incomplete.failure.message, /current input has not completed/);
  assert.equal((await decodeReplay(incomplete.data)).steps.length, 0);
  incomplete.commit();
  const blockedBoundary = new ReplayRecorder();
  blockedBoundary.start("blocked", Uint8Array.of(1), consoleSnapshot);
  blockedBoundary.input(1, "integer", { type: "value", value: "1" });
  let releaseBlockedBoundary;
  blockedBoundary.checkpoint(2, "integer", consoleSnapshot, () => new Promise(resolve => { releaseBlockedBoundary = resolve; }));
  const boundaryAbort = new AbortController();
  const blockedExport = blockedBoundary.prepareExport(boundaryAbort.signal);
  boundaryAbort.abort(new Error("boundary cancelled"));
  await assert.rejects(blockedExport, /boundary cancelled/);
  assert.equal(blockedBoundary.recording, true);
  releaseBlockedBoundary(Uint8Array.of(2));
  await blockedBoundary.settleBoundary();
  const completed = await blockedBoundary.prepareExport();
  assert.equal((await decodeReplay(completed.data)).steps.length, 1);
  completed.commit();
  const limited = new ReplayRecorder(64, 256 * 1024 * 1024, { inflatedBytes: 4096, compressedBytes: 4096 });
  limited.start("limited", Uint8Array.of(1), consoleSnapshot);
  await assert.rejects(() => limited.prepareExport(undefined, { inflatedBytes: 4097, compressedBytes: 4096 }), /recording limit/);
  for (let i = 0; i < 10 && !limited.terminalReached; i += 1) {
    limited.input(i + 1, "integer", { type: "value", value: "x".repeat(1024) });
    limited.checkpoint(i + 2, "integer", consoleSnapshot, async () => Uint8Array.of(2));
    await limited.settleBoundary();
  }
  assert.match(limited.failure.message, /size limit/);
  assert.ok(limited.stepCount > 0);
  const limitedPrefix = await limited.prepareExport();
  assert.match(limitedPrefix.failure.message, /size limit/);
  assert.equal((await decodeReplay(limitedPrefix.data)).steps.length, limited.stepCount);
  limitedPrefix.commit();
  const prefixRecorder = new ReplayRecorder();
  prefixRecorder.start("prefix", Uint8Array.of(1), consoleSnapshot);
  prefixRecorder.input(1, "integer", { type: "value", value: "1" });
  prefixRecorder.checkpoint(2, "integer", consoleSnapshot, async () => Uint8Array.of(2));
  await prefixRecorder.settleBoundary();
  prefixRecorder.input(2, "integer", { type: "value", value: "2" });
  prefixRecorder.checkpoint(3, "integer", consoleSnapshot, async () => { throw new Error("snapshot budget"); });
  await prefixRecorder.settleBoundary();
  assert.match(prefixRecorder.failure.message, /snapshot budget/);
  assert.equal(prefixRecorder.terminalReached, true);
  const prefix = await prefixRecorder.prepareExport();
  assert.match(prefix.failure.message, /snapshot budget/);
  assert.equal((await decodeReplay(prefix.data)).steps.length, 1);
  prefix.commit();
  const cancelled = createCancellableWaiter(5, "should not reject");
  cancelled.cancel();
  await assert.rejects(
    () => cancelled.promise,
    (error) => error instanceof ReplayCancellationError,
  );
  const stoppedAtExit = createCancellableWaiter(1_000, "timed out");
  stoppedAtExit.cancel(new Error("Replay stopped at game exit"));
  await assert.rejects(() => stoppedAtExit.promise, /Replay stopped at game exit/);
  const progressing = createCancellableWaiter(20, "timed out", undefined, 250);
  await new Promise((resolve) => setTimeout(resolve, 10));
  progressing.reset(100);
  await new Promise((resolve) => setTimeout(resolve, 35));
  progressing.resolve(1);
  assert.equal(await progressing.promise, 1);
  const boundedWait = createCancellableWaiter(20, "timed out", undefined, 60);
  const pulses = setInterval(() => boundedWait.reset(20), 5);
  try {
    await assert.rejects(boundedWait.promise, /timed out/);
  } finally {
    clearInterval(pulses);
  }
  {
    const originalSetTimeout = globalThis.setTimeout;
    const originalClearTimeout = globalThis.clearTimeout;
    const delays = [];
    try {
      globalThis.setTimeout = (_callback, delay) => { delays.push(delay); return 1; };
      globalThis.clearTimeout = () => {};
      const longWait = createCancellableWaiter(0x8000_0000, "timed out", undefined, 0x8000_1000);
      assert.equal(delays[0], 0x7fff_ffff);
      longWait.reset(0x8000_0000);
      assert.equal(delays[1], 0x7fff_ffff);
      longWait.resolve(1);
      assert.equal(await longWait.promise, 1);
    } finally {
      globalThis.setTimeout = originalSetTimeout;
      globalThis.clearTimeout = originalClearTimeout;
    }
  }
  let cancelReplayWait;
  const cancellationRollback = [];
  const cancelledReplay = runReplayTransaction(
    async () => "before",
    async () => {
      const waiter = createCancellableWaiter(1_000, "timed out");
      cancelReplayWait = () => waiter.cancel();
      await waiter.promise;
    },
    async (previous) => { cancellationRollback.push(previous); },
  );
  while (!cancelReplayWait) await new Promise((resolve) => setTimeout(resolve, 0));
  cancelReplayWait();
  await assert.rejects(
    () => cancelledReplay,
    (error) => error instanceof ReplayCancellationError,
  );
  assert.deepEqual(cancellationRollback, ["before"]);
  const resolved = createCancellableWaiter(1_000, "timed out");
  resolved.resolve(42);
  assert.equal(await resolved.promise, 42);
  const restored = [];
  await assert.rejects(
    () => runReplayTransaction(
      async () => ({ runtime: Uint8Array.of(1), console: "before" }),
      async () => { throw new Error("replay diverged"); },
      async (previous) => { restored.push(previous); },
    ),
    /replay diverged/,
  );
  assert.deepEqual(restored, [{ runtime: Uint8Array.of(1), console: "before" }]);
  const overlay = {
    files: new Map([["save.dat", { path: "save.dat", data: Uint8Array.of(1) }]]),
    deleted: new Set(["deleted.dat"]),
  };
  const overlaySnapshot = snapshotReplayMemoryOverlay(overlay);
  overlay.files.set("save.dat", { path: "save.dat", data: Uint8Array.of(2) });
  overlay.files.set("replay.dat", { path: "replay.dat", data: Uint8Array.of(3) });
  overlay.deleted.clear();
  restoreReplayMemoryOverlay(overlay, overlaySnapshot);
  assert.deepEqual([...overlay.files], [["save.dat", { path: "save.dat", data: Uint8Array.of(1) }]]);
  assert.deepEqual([...overlay.deleted], ["deleted.dat"]);
  overlay.files.get("save.dat").data[0] = 9;
  assert.deepEqual([...overlaySnapshot.files[0][1].data], [1]);
  await assert.rejects(
    () => runReplayTransaction(
      async () => "before",
      async () => { throw new Error("replay diverged"); },
      async () => { throw new Error("rollback failed"); },
    ),
    (error) => error instanceof AggregateError && error.errors.length === 2,
  );
  const fingerprint = await projectFingerprint({ sources: [{ path: "TEST.ERB", text: "@SYSTEM_TITLE" }] });
  assert.notEqual(fingerprint, await projectFingerprint({ sources: [] }));
  for (const rolling of [false, true]) {
    for (const timeout of [false, true]) {
      const rejected = new ReplayRecorder();
      rejected.start(fingerprint, Uint8Array.of(1), consoleSnapshot, rolling);
      for (const value of ["", "not an integer"]) {
        rejected.input(7, "integer", { type: "value", value, echo: true });
        const unexpected = () => { throw new Error("rejected input captured a replay boundary"); };
        rejected.checkpoint(7n, "integer", unexpected, unexpected, unexpected);
      }
      if (timeout) rejected.timeout(7, "integer");
      else rejected.input(7, "integer", { type: "value", value: "  +004  ", echo: true });
      rejected.checkpoint(8, "integer", consoleSnapshot, async () => Uint8Array.of(2));
      const recording = await rejected.stop();
      assert.equal(recording.steps.length, 1);
      assert.deepEqual(recording.steps[0].input, timeout
        ? { type: "timeout" }
        : { type: "value", value: "  +004  ", echo: true });
      assert.deepEqual(await decodeReplay(await encodeReplay(recording)), recording);
    }
  }
  const hostLineRecorder = new ReplayRecorder();
  hostLineRecorder.start(fingerprint, Uint8Array.of(1), consoleSnapshot);
  hostLineRecorder.input(7, "integer", { type: "value", value: "1" });
  hostLineRecorder.hostLine("--------");
  hostLineRecorder.hostLine("--------");
  hostLineRecorder.checkpoint(8, "integer", consoleSnapshot, async () => Uint8Array.of(2));
  const hostLineDocument = await hostLineRecorder.stop();
  assert.equal(hostLineDocument.steps[0].input.hostLine, "--------");
  assert.deepEqual(await decodeReplay(await encodeReplay(hostLineDocument)), hostLineDocument);

  const conflictingHostLineRecorder = new ReplayRecorder();
  conflictingHostLineRecorder.start(fingerprint, Uint8Array.of(1), consoleSnapshot);
  conflictingHostLineRecorder.input(7, "integer", { type: "value", value: "1" });
  conflictingHostLineRecorder.hostLine("--------");
  conflictingHostLineRecorder.hostLine("========");
  assert.equal(conflictingHostLineRecorder.terminalReached, true);
  await assert.rejects(
    () => conflictingHostLineRecorder.stop(),
    /replay host line changed during an input/,
  );
  const macroControlRecorder = new ReplayRecorder();
  macroControlRecorder.start(fingerprint, Uint8Array.of(1), consoleSnapshot);
  macroControlRecorder.input(7, "enterKey", {
    type: "value",
    value: "",
    echo: true,
    messageSkip: true,
  });
  let releasePriorMacroSnapshot;
  macroControlRecorder.checkpoint(
    8,
    "enterKey",
    consoleSnapshot,
    () => new Promise((resolve) => { releasePriorMacroSnapshot = resolve; }),
  );
  assert.equal(macroControlRecorder.control(
    8,
    "enterKey",
    { type: "macroSkipClear" },
    consoleSnapshot,
    Uint8Array.of(2),
    "same wait",
  ), true);
  releasePriorMacroSnapshot(Uint8Array.of(3));
  const macroControlDocument = await macroControlRecorder.stop();
  assert.equal(macroControlDocument.steps.length, 2);
  assert.deepEqual(macroControlDocument.steps[0].input, {
    type: "value",
    value: "",
    echo: true,
    messageSkip: true,
  });
  assert.deepEqual(macroControlDocument.steps[1], {
    generation: "8",
    kind: "enterKey",
    input: { type: "macroSkipClear" },
    nextGeneration: "8",
    nextKind: "enterKey",
    outputDigest: createHash("sha256").digest("hex"),
    consoleDigest: await digest(referenceEncode("same wait", { useBigInt64: true })),
    runtimeDigest: await runtimeReplayDigest(Uint8Array.of(2)),
    hostDigest: createHash("sha256").digest("hex"),
    hostResponses: [],
    asyncState: null,
    sharedMemoryNextHandle: null,
    outcome: { type: "needInput", generation: "8", kind: "enterKey" },
  });
  assert.deepEqual(await decodeReplay(await encodeReplay(macroControlDocument)), macroControlDocument);
  const invalidMacroControl = structuredClone(macroControlDocument);
  invalidMacroControl.steps[1].nextGeneration = "9";
  await assert.rejects(
    async () => decodeReplay(await encodeReplay(invalidMacroControl)),
    /invalid or unsupported Brera replay/,
  );
  const macroTerminalRace = new ReplayRecorder();
  macroTerminalRace.start(fingerprint, Uint8Array.of(1), consoleSnapshot);
  macroTerminalRace.input(7, "enterKey", {
    type: "value",
    value: "",
    echo: true,
    messageSkip: true,
  });
  let releaseRaceSnapshot;
  macroTerminalRace.checkpoint(
    8,
    "enterKey",
    consoleSnapshot,
    () => new Promise((resolve) => { releaseRaceSnapshot = resolve; }),
  );
  assert.equal(macroTerminalRace.control(
    8,
    "enterKey",
    { type: "macroSkipClear" },
    consoleSnapshot,
    Uint8Array.of(3),
  ), true);
  macroTerminalRace.input(8, "enterKey", { type: "value", value: "next" });
  macroTerminalRace.terminal(
    { type: "fault", fault: { code: "E_TEST", message: "fixture", span: { source: 0, line: 1, column: 1, length: 1 }, function: null, variable: null, indices: [], frames: [] } },
    consoleSnapshot,
    async () => Uint8Array.of(4),
  );
  releaseRaceSnapshot(Uint8Array.of(2));
  const macroTerminalRaceDocument = await macroTerminalRace.stop();
  assert.deepEqual(
    macroTerminalRaceDocument.steps.map(({ input }) => input.type),
    ["value", "macroSkipClear", "value"],
    "a queued macro control remains ordered before the terminal input even when sealing happens first",
  );
  assert.equal(macroTerminalRaceDocument.steps[1].generation, "8");
  assert.deepEqual(macroTerminalRaceDocument.steps[1].input, { type: "macroSkipClear" });
  assert.deepEqual(macroTerminalRaceDocument.steps[1].outcome, {
    type: "needInput",
    generation: "8",
    kind: "enterKey",
  });
  recorder.start(fingerprint, Uint8Array.of(1, 2, 3), consoleSnapshot);
  recorder.input(7, "integer", {
    type: "primitive",
    value: {
      eventType: 3,
      value: 13,
      x: 0,
      y: 0,
      mapColor: 0,
      buttonValue: 0n,
      buttonText: null,
    },
  });
  recorder.input(7, "integer", { type: "value", value: "42" });
  await recorder.host({ kind: "lineString", pattern: "-" }, { type: "text", value: "--------" });
  await recorder.host({ kind: "hoveredButton" }, { type: "text", value: "button" });
  await recorder.host({ kind: "memoryUsage" }, { type: "integer", value: 9_007_199_254_740_993n });
  await recorder.event({ type: "outputBatch", ops: [{ op: "text", text: "ok" }] });
  recorder.checkpoint(8, "enterKey", consoleSnapshot, async () => Uint8Array.of(4, 5));
  const document = await recorder.stop();
  assert.equal(document.steps.length, 1);
  assert.equal(document.steps[0].generation, "7");
  assert.equal(document.steps[0].nextGeneration, "8");
  assert.deepEqual(document.steps[0].outcome, { type: "needInput", generation: "8", kind: "enterKey" });
  assert.deepEqual(document.steps[0].hostResponses, [
    { kind: "lineString", response: { type: "text", value: "--------" } },
    { kind: "hoveredButton", response: { type: "text", value: "button" } },
    { kind: "memoryUsage", response: { type: "integer", value: 9_007_199_254_740_993n } },
  ]);
  assert.equal(isNondeterministicHost("lineString"), true);
  assert.equal(isNondeterministicHost("memoryUsage"), true);
  assert.match(document.steps[0].runtimeDigest, /^[0-9a-f]{64}$/);
  assert.equal(document.protocolVersion, protocolVersion);
  assert.deepEqual(await decodeReplay(await encodeReplay(document)), document);
  {
    const inflatedBytes = referenceEncode(document, { useBigInt64: true }).byteLength;
    const limits = { inflatedBytes, compressedBytes: inflatedBytes };
    assert.deepEqual(await decodeReplay(await encodeReplay(document, limits), limits), document);
    await assert.rejects(() => encodeReplay(document, { ...limits, inflatedBytes: inflatedBytes - 1 }), /inflated bytes/);
    await assert.rejects(() => encodeReplay(document, { ...limits, compressedBytes: 1 }), /compressed bytes/);
    const mutable = structuredClone(document);
    const pending = encodeReplay(mutable);
    mutable.fingerprint = "changed after export started";
    assert.equal((await decodeReplay(await pending)).fingerprint, document.fingerprint);
    const lossless = structuredClone(document);
    lossless.steps[0].input = {
      type: "value",
      value: `${"x".repeat(70_000)}\ud800`,
      hostLine: `${"y".repeat(70_000)}\udfff`,
    };
    assert.deepEqual(await decodeReplay(await encodeReplay(lossless)), lossless);
  }
  const identityStore = new ReplayIdentityStore();
  const identity = identityStore.set({ id: "committed" }, "current", 1);
  assert.equal(identityStore.current, identity);
  const replacement = identityStore.set({ id: "replacement" }, "next", 2);
  assert.equal(identityStore.current, replacement);
  identityStore.clear();
  assert.equal(identityStore.current, null);
  const futureProtocol = structuredClone(document);
  futureProtocol.protocolVersion = protocolVersion + 1;
  assert.deepEqual(await decodeReplay(await encodeReplay(futureProtocol)), futureProtocol);
  const futureFormat = structuredClone(document);
  futureFormat.version = REPLAY_VERSION + 1;
  await assert.rejects(async () => decodeReplay(await encodeReplay(futureFormat)), /unsupported/);
  const malformedProtocol = structuredClone(document);
  malformedProtocol.protocolVersion = 71.5;
  await assert.rejects(
    async () => decodeReplay(await encodeReplay(malformedProtocol)),
    /invalid replay protocol metadata/,
  );
  const acceptedInputs = [
    { type: "value", value: "42", hostLine: "-=-=-=-=-=" },
    { type: "hotkey", value: 13 },
    { type: "timeout", hostLine: "-=-=-=-=-=" },
    {
      type: "mouse",
      value: "1",
      mouse: { button: 0, modifiers: 0n, mapColor: 0n, selectedText: null },
    },
    {
      type: "primitive",
      value: {
        eventType: 3,
        value: 13,
        x: 0,
        y: 0,
        mapColor: 0,
        buttonValue: 0n,
        buttonText: null,
      },
    },
  ];
  for (const input of acceptedInputs) {
    const variant = structuredClone(document);
    variant.steps[0].input = input;
    assert.deepEqual((await decodeReplay(await encodeReplay(variant))).steps[0].input, input);
  }
  const acceptedMacroHostLine = structuredClone(document);
  acceptedMacroHostLine.steps[0].input = { type: "macroSkipClear", hostLine: "-" };
  acceptedMacroHostLine.steps[0].nextGeneration = acceptedMacroHostLine.steps[0].generation;
  acceptedMacroHostLine.steps[0].nextKind = acceptedMacroHostLine.steps[0].kind;
  acceptedMacroHostLine.steps[0].outcome = {
    type: "needInput",
    generation: acceptedMacroHostLine.steps[0].generation,
    kind: acceptedMacroHostLine.steps[0].kind,
  };
  assert.deepEqual(
    (await decodeReplay(await encodeReplay(acceptedMacroHostLine))).steps[0].input,
    { type: "macroSkipClear", hostLine: "-" },
  );
  const invalidHostLine = structuredClone(document);
  invalidHostLine.steps[0].input = {
    type: "value",
    value: "42",
    hostLine: "x".repeat(MAX_REPLAY_HOST_LINE_LENGTH + 1),
  };
  await assert.rejects(
    async () => decodeReplay(await encodeReplay(invalidHostLine)),
    /invalid or unsupported/,
  );

  let releaseRuntime;
  const runtimePending = new Promise((resolve) => { releaseRuntime = resolve; });
  const overlapping = new ReplayRecorder();
  overlapping.start("old", Uint8Array.of(1), consoleSnapshot);
  overlapping.input(1, "integer", { type: "value", value: "1" });
  overlapping.checkpoint(2, "integer", consoleSnapshot, () => runtimePending);
  let boundarySettled = false;
  const settling = overlapping.settleBoundary().then(() => { boundarySettled = true; });
  await Promise.resolve();
  assert.equal(boundarySettled, false);
  const stopping = overlapping.stop();
  overlapping.start("new", Uint8Array.of(2), consoleSnapshot);
  releaseRuntime(Uint8Array.of(3));
  await settling;
  assert.equal(boundarySettled, true);
  assert.equal((await stopping).fingerprint, "old");
  assert.equal(overlapping.recording, true);
  assert.equal((await overlapping.snapshot()).fingerprint, "new");

  const inactive = new ReplayRecorder();
  let inactiveConsoleCalls = 0;
  let inactiveRuntimeCalls = 0;
  inactive.checkpoint(
    1,
    "integer",
    () => {
      inactiveConsoleCalls += 1;
      return consoleSnapshot;
    },
    async () => {
      inactiveRuntimeCalls += 1;
      return Uint8Array.of(1);
    },
    () => "unused",
  );
  assert.equal(inactiveConsoleCalls, 0);
  assert.equal(inactiveRuntimeCalls, 0);

  const oneRecorder = new ReplayRecorder();
  let oneConsoleCalls = 0;
  let oneLogCalls = 0;
  let oneRuntimeCalls = 0;
  oneRecorder.start("one", Uint8Array.of(1), consoleSnapshot);
  oneRecorder.input(1, "integer", { type: "value", value: "1" });
  oneRecorder.checkpoint(
    2,
    "integer",
    () => {
      oneConsoleCalls += 1;
      return consoleSnapshot;
    },
    async () => {
      oneRuntimeCalls += 1;
      return Uint8Array.of(2);
    },
    () => {
      oneLogCalls += 1;
      return "log";
    },
  );
  assert.deepEqual([oneConsoleCalls, oneLogCalls, oneRuntimeCalls], [1, 1, 1]);
  await oneRecorder.stop();

  const sharedLeft = new ReplayRecorder();
  const sharedRight = new ReplayRecorder();
  let sharedConsoleCalls = 0;
  let sharedLogCalls = 0;
  let sharedRuntimeCalls = 0;
  let sharedConsoleSnapshot;
  let sharedLogText;
  let sharedRuntime;
  const sharedBoundary = createReplayBoundary(
    () => {
      return sharedConsoleSnapshot ??= (sharedConsoleCalls += 1, consoleSnapshot);
    },
    () => {
      return sharedLogText ??= (sharedLogCalls += 1, "log");
    },
    () => {
      return sharedRuntime ??= (sharedRuntimeCalls += 1, Promise.resolve(Uint8Array.of(3)));
    },
  );
  for (const recorderToStart of [sharedLeft, sharedRight]) {
    recorderToStart.start("shared", Uint8Array.of(1), consoleSnapshot);
    recorderToStart.input(1, "integer", { type: "value", value: "1" });
  }
  await sharedLeft.event({ type: "outputBatch", ops: [{ op: "text", text: "left" }] });
  const originalDigest = crypto.subtle.digest;
  let digestCalls = 0;
  let documents;
  try {
    crypto.subtle.digest = function (...args) {
      digestCalls++;
      return originalDigest.apply(this, args);
    };
    sharedLeft.checkpoint(2, "integer", sharedBoundary.console, sharedBoundary.runtime, sharedBoundary.consoleState, 1, sharedBoundary.digests);
    sharedRight.checkpoint(2, "integer", sharedBoundary.console, sharedBoundary.runtime, sharedBoundary.consoleState, 1, sharedBoundary.digests);
    assert.deepEqual([sharedConsoleCalls, sharedLogCalls, sharedRuntimeCalls], [1, 1, 1]);
    documents = await Promise.all([sharedLeft.stop(), sharedRight.stop()]);
  } finally {
    crypto.subtle.digest = originalDigest;
  }
  assert.equal(digestCalls, 2, "the shared boundary hashes its console and runtime once");
  assert.equal(documents[0].steps[0].consoleDigest, documents[1].steps[0].consoleDigest);
  assert.equal(documents[0].steps[0].runtimeDigest, documents[1].steps[0].runtimeDigest);
  assert.notEqual(documents[0].steps[0].outputDigest, documents[1].steps[0].outputDigest);

  digestCalls = 0;
  try {
    crypto.subtle.digest = function (...args) {
      digestCalls++;
      return originalDigest.apply(this, args);
    };
    for (let index = 0; index < 2; index++) {
      const recorders = [new ReplayRecorder(), new ReplayRecorder()];
      const boundary = createReplayBoundary(() => consoleSnapshot, () => "log", async () => Uint8Array.of(3));
      for (const recorder of recorders) {
        recorder.start("terminal", Uint8Array.of(1), consoleSnapshot);
        recorder.input(1, "integer", { type: "value", value: "1" });
        recorder.terminal({ type: "halt", result: 0n }, boundary.console, boundary.runtime, boundary.consoleState, 1, boundary.digests);
      }
      const [left, right] = await Promise.all(recorders.map(recorder => recorder.stop()));
      assert.equal(left.steps[0].runtimeDigest, right.steps[0].runtimeDigest);
      assert.equal(left.steps[0].consoleDigest, right.steps[0].consoleDigest);
    }
  } finally {
    crypto.subtle.digest = originalDigest;
  }
  assert.equal(digestCalls, 4, "separate terminal boundaries each hash their console and runtime");

  const cancelLeft = new ReplayRecorder();
  const keepRight = new ReplayRecorder();
  let releaseShared;
  let sharedSignal;
  const cancellableBoundary = createReplayBoundary(
    () => consoleSnapshot,
    () => "log",
    signal => {
      sharedSignal = signal;
      return new Promise(resolve => { releaseShared = resolve; });
    },
  );
  for (const recorderToStart of [cancelLeft, keepRight]) {
    recorderToStart.start("shared-cancel", Uint8Array.of(1), consoleSnapshot);
    recorderToStart.input(1, "integer", { type: "value", value: "1" });
    recorderToStart.checkpoint(2, "integer", cancellableBoundary.console, cancellableBoundary.runtime, cancellableBoundary.consoleState);
  }
  assert.equal(cancelLeft.cancelPendingBoundary(), true);
  await cancelLeft.settleBoundary();
  assert.equal(sharedSignal.aborted, false, "one recording cannot abort another's shared snapshot");
  releaseShared(Uint8Array.of(3));
  assert.equal((await keepRight.stop()).steps.length, 1);
  const cancelledPrefix = await cancelLeft.prepareExport();
  assert.match(cancelledPrefix.failure.message, /input boundary/);
  assert.equal((await decodeReplay(cancelledPrefix.data)).steps.length, 0);
  cancelledPrefix.commit();

  const cancelBoth = [new ReplayRecorder(), new ReplayRecorder()];
  let cancelledSignal;
  const cancelledBoundary = createReplayBoundary(
    () => consoleSnapshot,
    () => "log",
    signal => {
      cancelledSignal = signal;
      return new Promise(() => {});
    },
  );
  for (const recorderToStart of cancelBoth) {
    recorderToStart.start("both-cancel", Uint8Array.of(1), consoleSnapshot);
    recorderToStart.input(1, "integer", { type: "value", value: "1" });
    recorderToStart.checkpoint(2, "integer", cancelledBoundary.console, cancelledBoundary.runtime, cancelledBoundary.consoleState, 1, cancelledBoundary.digests);
  }
  assert.equal(cancelBoth[0].cancelPendingBoundary(), true);
  assert.equal(cancelBoth[1].cancelPendingBoundary(), true);
  await Promise.all(cancelBoth.map(recording => recording.settleBoundary()));
  assert.equal(cancelledSignal.aborted, true, "the shared snapshot is canceled after its last consumer");

  let releaseBoundary;
  const firstBoundary = new Promise((resolve) => { releaseBoundary = resolve; });
  const eager = new ReplayRecorder();
  const captures = [];
  eager.start("eager", Uint8Array.of(1), consoleSnapshot);
  eager.input(1, "integer", { type: "value", value: "1" });
  eager.checkpoint(2, "integer", consoleSnapshot, () => {
    captures.push(1);
    return firstBoundary;
  });
  eager.input(2, "integer", { type: "value", value: "2" });
  eager.checkpoint(3, "integer", consoleSnapshot, async () => {
    captures.push(2);
    return Uint8Array.of(3);
  });
  assert.deepEqual(captures, [1, 2]);
  releaseBoundary(Uint8Array.of(2));
  assert.equal((await eager.stop()).steps.length, 2);

  const failed = new ReplayRecorder();
  failed.start("failed", Uint8Array.of(1), consoleSnapshot);
  failed.input(1, "integer", { type: "value", value: "1" });
  failed.checkpoint(2, "integer", consoleSnapshot, async () => {
    throw new Error("runtime has active async tasks");
  });
  await assert.rejects(() => failed.stop(), /active async tasks/);
  assert.equal(failed.recording, false);
  failed.start("recovered", Uint8Array.of(2), consoleSnapshot);
  assert.equal((await failed.stop()).fingerprint, "recovered");

  const terminal = new ReplayRecorder();
  terminal.start(fingerprint, Uint8Array.of(1), consoleSnapshot);
  terminal.input(1, "integer", { type: "value", value: "9" });
  terminal.rule(92);
  terminal.rule(43);
  terminal.terminal(
    { type: "fault", fault: { code: "E_TEST", message: "fixture", span: { source: 0, line: 1, column: 1, length: 1 }, function: null, variable: null, indices: [], frames: [] } },
    consoleSnapshot,
    async () => Uint8Array.of(2),
  );
  const terminalDocument = await terminal.stop();
  assert.deepEqual(terminalDocument.steps[0].ruleLengths, [92, 43]);
  assert.deepEqual(terminalDocument.steps[0].outcome, { type: "fault", code: "E_TEST" });
  assert.deepEqual(await decodeReplay(await encodeReplay(terminalDocument)), terminalDocument);

  const rolling = new ReplayRecorder();
  rolling.start(fingerprint, Uint8Array.of(0), consoleSnapshot, true);
  for (let index = 0; index < 66; index += 1) {
    rolling.input(index, "integer", { type: "value", value: String(index) });
    rolling.checkpoint(index + 1, "integer", consoleSnapshot, async () => Uint8Array.of(index));
  }
  const recent = await rolling.snapshot();
  assert.equal(recent.steps.length, 64);
  assert.equal(recent.steps[0].generation, "2");
  rolling.cancel();

  const retainedHistory = new ReplayRecorder(1, 10 * 1024 * 1024);
  retainedHistory.start(fingerprint, Uint8Array.of(0), consoleSnapshot, true);
  const retainedSnapshots = [];
  for (let index = 0; index < 3; index += 1) {
    const pending = { text: "choice", input: 1n };
    const history = [
      { id: 1, text: index < 2 ? "old" : "changed", segments: [{ text: index < 2 ? "old" : "changed", extra: undefined }], alignment: "LEFT", noBreak: false, single: false, transient: false },
      { id: 2, text: "choice", segments: [pending], alignment: "LEFT", noBreak: false, single: false, transient: false },
    ];
    const captured = { ...consoleSnapshot, history, pendingChoices: [pending] };
    retainedSnapshots.push(structuredClone(captured));
    retainedHistory.input(index, "integer", { type: "value", value: String(index) });
    retainedHistory.checkpoint(index + 1, "integer", captured, async () => Uint8Array.of(index + 1));
    const current = await retainedHistory.snapshot();
    if (index > 0) {
      assert.deepEqual(current.console, retainedSnapshots[index - 1]);
      assert.equal(current.console.pendingChoices[0], current.console.history[1].segments[0]);
      assert.equal(Object.hasOwn(current.console.history[0].segments[0], "extra"), true);
    }
  }
  retainedHistory.cancel();

  const resourceRolling = new ReplayRecorder();
  const resourceOverlay = { files: new Map(), deleted: new Set() };
  let currentFingerprint = fingerprint;
  resourceRolling.start(fingerprint, Uint8Array.of(0), consoleSnapshot, true, [], 1, resourceOverlay,
    async () => ({ fingerprint: currentFingerprint, overlay: resourceOverlay }));
  for (const index of [1, 2, 3]) {
    if (index === 2) currentFingerprint = "b".repeat(64);
    resourceRolling.input(index, "integer", { type: "value", value: String(index) });
    resourceRolling.checkpoint(index + 1, "integer", consoleSnapshot, async () => Uint8Array.of(index));
    const current = await resourceRolling.snapshot();
    assert.equal(current.fingerprint, currentFingerprint);
    assert.equal(current.steps.length, index === 2 ? 0 : 1);
    if (index === 2) {
      assert.deepEqual(current.runtime, Uint8Array.of(2));
      assert.equal(resourceRolling.byteLength, referenceEncode(current, { useBigInt64: true }).byteLength);
    }
  }
  resourceRolling.cancel();

  for (const timed of [false, true]) {
    const checking = new ReplayRecorder();
    let checkerSignal;
    checking.start(fingerprint, Uint8Array.of(0), consoleSnapshot, true, [], 1, resourceOverlay, signal => {
      checkerSignal = signal;
      return new Promise(() => {});
    });
    checking.input(1, "integer", { type: "value", value: "1" });
    checking.checkpoint(2, "integer", consoleSnapshot, async () => Uint8Array.of(1));
    assert.equal(checking.checkingResources, true);
    const boundary = checking.settleBoundary();
    if (timed) checking.timeout(2, "integer");
    else checking.input(2, "integer", { type: "value", value: "2" });
    assert.equal(checking.recording, false);
    assert.equal(checkerSignal.aborted, true);
    await boundary;
  }

  for (const maxSteps of [15, 18]) {
    const accounting = new ReplayRecorder(maxSteps, 10 * 1024 * 1024);
    accounting.start(fingerprint, Uint8Array.of(0), consoleSnapshot, true);
    const boundaries = [];
    for (let index = 0; index < 22; index += 1) {
      const runtime = new Uint8Array([1, 255, 256, 65_535, 65_536][index % 5]);
      const console = { ...consoleSnapshot, font: "x".repeat(index + 1) };
      accounting.input(index, "integer", { type: "value", value: String(index) });
      accounting.checkpoint(index + 1, "integer", console, async () => runtime, undefined, 126 + index);
      boundaries.push(runtime.byteLength + referenceEncode(console, { useBigInt64: true }).byteLength + 8);
      const current = await accounting.snapshot();
      assert.equal(current.sharedMemoryNextHandle, index < maxSteps ? 1 : 126 + index - maxSteps);
      const expected = referenceEncode(current, { useBigInt64: true }).byteLength +
        boundaries.slice(-current.steps.length).reduce((sum, bytes) => sum + bytes, 0);
      assert.equal(accounting.byteLength, expected, `rolling byte accounting at ${maxSteps}/${index}`);
    }
    accounting.cancel();
  }

  const promptRolling = new ReplayRecorder(1, 10 * 1024 * 1024);
  const prompts = [{ value: "first", position: [10, 5, 200] }, { value: "second", position: null }, { value: "third", position: [0, 0, 100] }];
  promptRolling.start(fingerprint, Uint8Array.of(0), consoleSnapshot, true, [], 1, undefined, undefined, prompts[0]);
  for (let index = 0; index < 2; index += 1) {
    promptRolling.input(index, "integer", { type: "value", value: "1" });
    promptRolling.checkpoint(index + 1, "integer", consoleSnapshot, async () => Uint8Array.of(index + 1), undefined, 1, {}, prompts[index + 1]);
  }
  const promptSnapshot = await promptRolling.snapshot();
  assert.deepEqual(promptSnapshot.prompt, prompts[1]);
  assert.deepEqual(await decodeReplay(await encodeReplay(promptSnapshot)), promptSnapshot);
  assert.equal(promptRolling.byteLength, referenceEncode(promptSnapshot, { useBigInt64: true }).byteLength + 1 + referenceEncode(consoleSnapshot, { useBigInt64: true }).byteLength + 8 + referenceEncode(prompts[2], { useBigInt64: true }).byteLength);
  promptRolling.cancel();

  const byteBounded = new ReplayRecorder(64, 4);
  byteBounded.start(fingerprint, Uint8Array.of(1, 2, 3), consoleSnapshot, true);
  const byteBoundedBaseline = byteBounded.byteLength;
  byteBounded.input(7, "integer", { type: "value", value: "1" });
  byteBounded.checkpoint(8, "integer", consoleSnapshot, async () => Uint8Array.of(4, 5, 6));
  const firstBounded = await byteBounded.snapshot();
  assert.equal(firstBounded.steps.length, 0);
  assert.deepEqual([...firstBounded.runtime], [4, 5, 6]);
  assert.equal(byteBounded.byteLength, byteBoundedBaseline);
  byteBounded.input(8, "integer", { type: "value", value: "2" });
  byteBounded.checkpoint(9, "integer", consoleSnapshot, async () => Uint8Array.of(7, 8, 9));
  const secondBounded = await byteBounded.snapshot();
  assert.equal(secondBounded.steps.length, 0);
  assert.deepEqual([...secondBounded.runtime], [7, 8, 9]);
  assert.equal(byteBounded.byteLength, byteBoundedBaseline);

  const pendingBounded = new ReplayRecorder(64, 2_048);
  pendingBounded.start(fingerprint, Uint8Array.of(1), consoleSnapshot, true);
  const baselineBytes = pendingBounded.byteLength;
  pendingBounded.input(1, "integer", { type: "value", value: "1" });
  assert.ok(pendingBounded.byteLength > baselineBytes);
  const originalClone = globalThis.structuredClone;
  globalThis.structuredClone = (value) => {
    if (value?.response?.value?.length > 2_048) {
      throw new Error("oversized host response was cloned");
    }
    return originalClone(value);
  };
  try {
    await pendingBounded.host({ kind: "lineString", pattern: "x" }, { type: "text", value: "x".repeat(4_000) });
  } finally {
    globalThis.structuredClone = originalClone;
  }
  assert.ok(pendingBounded.byteLength <= 2_048);
  assert.equal(pendingBounded.terminalReached, false);
  pendingBounded.checkpoint(2, "integer", consoleSnapshot, async () => Uint8Array.of(2));
  const rebased = await pendingBounded.snapshot();
  assert.equal(rebased.steps.length, 0);
  assert.deepEqual([...rebased.runtime], [2]);
  pendingBounded.input(2, "integer", { type: "value", value: "2" });
  const responseData = Uint8Array.of(1, 2);
  const request = { kind: "readFile", path: "small" };
  const pendingResponse = pendingBounded.host(request, { type: "file", data: responseData });
  responseData[0] = 9;
  await pendingResponse;
  pendingBounded.checkpoint(3, "integer", consoleSnapshot, async () => Uint8Array.of(3));
  const resumed = await pendingBounded.snapshot();
  assert.equal(resumed.steps.length, 1);
  assert.equal(resumed.steps[0].hostDigest, createHash("sha256").update(referenceEncode(
    [1, request, { type: "file", data: Uint8Array.of(1, 2) }], { useBigInt64: true })).digest("hex"));
  pendingBounded.input(3, "integer", { type: "value", value: "x".repeat(4_000) });
  pendingBounded.checkpoint(3, "integer", () => { throw new Error("rejected input captured console"); }, async () => { throw new Error("rejected input captured runtime"); });
  assert.deepEqual(await pendingBounded.snapshot(), resumed);
  pendingBounded.input(3, "integer", { type: "value", value: "3" });
  await pendingBounded.event({ type: "outputBatch", ops: [{ op: "text", text: "x".repeat(4_000) }] });
  assert.ok(pendingBounded.byteLength <= 2_048);
  pendingBounded.checkpoint(4, "integer", consoleSnapshot, async () => Uint8Array.of(4));
  const outputRebased = await pendingBounded.snapshot();
  assert.equal(outputRebased.steps.length, 2);
  assert.deepEqual([...outputRebased.runtime], [2]);

  const manualPending = new ReplayRecorder(64, 4_096);
  manualPending.start(fingerprint, Uint8Array.of(1), consoleSnapshot);
  manualPending.input(1, "integer", { type: "value", value: "1" });
  await manualPending.event({ type: "outputBatch", ops: [{ op: "text", text: "a".repeat(300) }] });
  let finishManualBoundary;
  manualPending.checkpoint(2, "integer", consoleSnapshot, () => new Promise(resolve => { finishManualBoundary = resolve; }));
  manualPending.input(2, "integer", { type: "value", value: "2" });
  const manualBytes = manualPending.byteLength;
  await manualPending.event({ type: "outputBatch", ops: [{ op: "text", text: "b".repeat(200) }] });
  assert.equal(manualPending.byteLength, manualBytes, "streamed output must not accumulate");
  await manualPending.event({ type: "outputBatch", ops: [{ op: "text", text: "c".repeat(4_000) }] });
  await manualPending.host({ kind: "lineString", pattern: "x" }, { type: "text", value: "x".repeat(4_000) });
  assert.match(manualPending.failure.message, /pending memory limit/);
  assert.equal(manualPending.terminalReached, true);
  finishManualBoundary(Uint8Array.of(2));
  const manualPrefix = await manualPending.prepareExport();
  assert.match(manualPrefix.failure.message, /pending memory limit/);
  const manualDocument = await decodeReplay(manualPrefix.data);
  assert.equal(manualDocument.steps.length, 1, "an earlier in-flight boundary must be preserved");
  assert.equal(manualDocument.steps[0].outputDigest, createHash("sha256").update(referenceEncode(
    { op: "text", text: "a".repeat(300) }, { useBigInt64: true })).digest("hex"));
  manualPrefix.commit();

  const manualAccumulated = new ReplayRecorder(64, 16_384);
  manualAccumulated.start(fingerprint, Uint8Array.of(1), consoleSnapshot);
  manualAccumulated.input(1, "integer", { type: "value", value: "1" });
  const pendingOutput = { type: "outputBatch", ops: [{ op: "text", text: "x".repeat(1_024) }] };
  const accumulatedBytes = manualAccumulated.byteLength;
  for (let batches = 0; batches < 100; batches += 1) {
    await manualAccumulated.event(pendingOutput);
  }
  assert.equal(manualAccumulated.byteLength, accumulatedBytes);
  assert.equal(manualAccumulated.failure, null);
  const largeHost = { type: "file", data: new Uint8Array(1024 * 1024) };
  const largeRequest = { kind: "readFile", path: "large" };
  await manualAccumulated.host(largeRequest, largeHost);
  assert.equal(manualAccumulated.byteLength, accumulatedBytes, "deterministic responses must not be retained");
  manualAccumulated.checkpoint(2, "integer", consoleSnapshot, async () => Uint8Array.of(2));
  const accumulated = await manualAccumulated.snapshot();
  const expectedOutput = createHash("sha256");
  for (let i = 0; i < 100; i += 1) expectedOutput.update(referenceEncode(pendingOutput.ops[0], { useBigInt64: true }));
  assert.equal(accumulated.steps[0].outputDigest, expectedOutput.digest("hex"));
  assert.equal(accumulated.steps[0].hostDigest, createHash("sha256").update(referenceEncode([1, largeRequest, largeHost], { useBigInt64: true })).digest("hex"));
  manualAccumulated.input(2, "integer", { type: "value", value: "2" });
  manualAccumulated.checkpoint(3, "integer", consoleSnapshot, async () => Uint8Array.of(3));
  const nextStep = await manualAccumulated.snapshot();
  assert.equal(nextStep.steps[1].outputDigest, createHash("sha256").digest("hex"));
  assert.equal(nextStep.steps[1].hostDigest, createHash("sha256").digest("hex"));
  manualAccumulated.cancel();

  const manualHost = new ReplayRecorder(64, 2_048);
  manualHost.start(fingerprint, Uint8Array.of(1), consoleSnapshot);
  manualHost.input(1, "integer", { type: "value", value: "1" });
  globalThis.structuredClone = (value) => {
    if (value?.response?.value?.length > 2_048) {
      throw new Error("oversized manual host response was cloned");
    }
    return originalClone(value);
  };
  try {
    await manualHost.host({ kind: "lineString", pattern: "x" }, { type: "text", value: "x".repeat(4_000) });
  } finally {
    globalThis.structuredClone = originalClone;
  }
  assert.match(manualHost.failure.message, /pending memory limit/);
  const hostPrefix = await manualHost.prepareExport();
  assert.equal((await decodeReplay(hostPrefix.data)).steps.length, 0);
  hostPrefix.commit();

  const inFlightBounded = new ReplayRecorder(64, 3_000);
  inFlightBounded.start(fingerprint, Uint8Array.of(1), consoleSnapshot, true);
  inFlightBounded.input(1, "integer", { type: "value", value: "1" });
  await inFlightBounded.host({ kind: "lineString", pattern: "first" }, { type: "text", value: "x".repeat(600) });
  let finishBoundary;
  const deferredBoundary = new Promise((resolve) => { finishBoundary = resolve; });
  inFlightBounded.checkpoint(2, "integer", consoleSnapshot, () => deferredBoundary);
  inFlightBounded.input(2, "integer", { type: "value", value: "2" });
  const secondData = "y".repeat(600);
  globalThis.structuredClone = (value) => {
    if (value?.response?.value === secondData) throw new Error("in-flight bytes were ignored");
    return originalClone(value);
  };
  try {
    await inFlightBounded.host({ kind: "lineString", pattern: "second" }, { type: "text", value: secondData });
  } finally {
    globalThis.structuredClone = originalClone;
  }
  assert.ok(inFlightBounded.byteLength <= 3_000);
  inFlightBounded.checkpoint(3, "integer", consoleSnapshot, async () => Uint8Array.of(3));
  finishBoundary(Uint8Array.of(2));
  const inFlightRebased = await inFlightBounded.snapshot();
  assert.equal(inFlightRebased.steps.length, 0);
  assert.deepEqual([...inFlightRebased.runtime], [3]);

  const retainedBounded = new ReplayRecorder(64, 3 * 1024 * 1024);
  const retainedRuntime = new Uint8Array(1024 * 1024);
  retainedBounded.start(fingerprint, retainedRuntime, consoleSnapshot, true);
  for (let index = 0; index < 16; index += 1) {
    retainedBounded.input(index, "integer", { type: "value", value: String(index) });
    retainedBounded.checkpoint(index + 1, "integer", consoleSnapshot, async () => retainedRuntime.slice());
  }
  const retainedRecent = await retainedBounded.snapshot();
  assert.ok(retainedRecent.steps.length < 16, "rolling replay must account for retained boundary snapshots");
  assert.ok(retainedBounded.byteLength <= 3 * 1024 * 1024, "rolling replay byteLength must include boundaries");
  retainedBounded.cancel();

  const fullSizeProbe = new ReplayRecorder();
  fullSizeProbe.start(fingerprint, Uint8Array.of(1), consoleSnapshot, true);
  fullSizeProbe.input(1, "integer", { type: "value", value: "1" });
  await fullSizeProbe.host(
    { kind: "hoveredButton" },
    { type: "text", value: "x".repeat(2_048) },
  );
  fullSizeProbe.checkpoint(2, "integer", consoleSnapshot, async () => Uint8Array.of(2));
  await fullSizeProbe.snapshot();
  const fullDocumentBytes = fullSizeProbe.byteLength;

  const fullSizeBounded = new ReplayRecorder(64, fullDocumentBytes - 1);
  fullSizeBounded.start(fingerprint, Uint8Array.of(1), consoleSnapshot, true);
  fullSizeBounded.input(1, "integer", { type: "value", value: "1" });
  await fullSizeBounded.host(
    { kind: "hoveredButton" },
    { type: "text", value: "x".repeat(2_048) },
  );
  fullSizeBounded.checkpoint(2, "integer", consoleSnapshot, async () => Uint8Array.of(2));
  const fullSizeRecent = await fullSizeBounded.snapshot();
  assert.equal(fullSizeRecent.steps.length, 0);
  assert.ok(fullSizeBounded.byteLength < fullDocumentBytes);

  const largeConsole = {
    ...consoleSnapshot,
    history: [{
      id: 1,
      text: "x".repeat(2_048),
      segments: [{ text: "x".repeat(2_048) }],
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
    }],
  };
  const consoleSizeProbe = new ReplayRecorder();
  consoleSizeProbe.start(fingerprint, Uint8Array.of(1), largeConsole, true);
  const consoleSizeBounded = new ReplayRecorder(64, consoleSizeProbe.byteLength - 1);
  consoleSizeBounded.start(fingerprint, Uint8Array.of(1), largeConsole, true);
  consoleSizeBounded.input(1, "integer", { type: "value", value: "1" });
  consoleSizeBounded.checkpoint(2, "integer", consoleSnapshot, async () => Uint8Array.of(2));
  const consoleSizeRecent = await consoleSizeBounded.snapshot();
  assert.equal(consoleSizeRecent.steps.length, 0);
  assert.deepEqual(consoleSizeRecent.console, consoleSnapshot);

  const malformedStep = structuredClone(document);
  malformedStep.steps[0] = null;
  await assert.rejects(async () => decodeReplay(await encodeReplay(malformedStep)), /invalid or unsupported/);
  const malformedInput = structuredClone(document);
  const countdownInput = structuredClone(document);
  countdownInput.steps[0].input = { type: "value", value: "4", echo: true, countdown: "Remaining 1.2" };
  assert.deepEqual(await decodeReplay(await encodeReplay(countdownInput)), countdownInput);
  countdownInput.steps[0].input.clearDraft = false;
  assert.deepEqual(await decodeReplay(await encodeReplay(countdownInput)), countdownInput);
  countdownInput.steps[0].input.clearDraft = "false";
  await assert.rejects(async () => decodeReplay(await encodeReplay(countdownInput)), /invalid or unsupported/);
  delete countdownInput.steps[0].input.clearDraft;
  for (const countdown of [123, "Remaining NaN", "Remaining -1.0", "Remaining 1.2\nextra", "Remaining 12345678.9"]) {
    countdownInput.steps[0].input.countdown = countdown;
    await assert.rejects(async () => decodeReplay(await encodeReplay(countdownInput)), /invalid or unsupported/);
  }
  malformedInput.steps[0].input = { type: "mouse", value: "1", mouse: {} };
  await assert.rejects(async () => decodeReplay(await encodeReplay(malformedInput)), /invalid or unsupported/);
  const malformedHost = structuredClone(document);
  malformedHost.steps[0].hostResponses[0].response = { type: "integer", value: 1 };
  await assert.rejects(async () => decodeReplay(await encodeReplay(malformedHost)), /invalid or unsupported/);
  const malformedMemoryUsage = structuredClone(document);
  malformedMemoryUsage.steps[0].hostResponses[2].response.value = -1n;
  await assert.rejects(async () => decodeReplay(await encodeReplay(malformedMemoryUsage)), /invalid or unsupported/);
  const compressed = await encodeReplay({
    ...document,
    padding: "x".repeat(4096),
  });
  await assert.rejects(
    () => decodeReplay(compressed, { compressedBytes: compressed.byteLength - 1, inflatedBytes: 8192 }),
    /compressed bytes/,
  );
  await assert.rejects(
    () => decodeReplay(compressed, { compressedBytes: compressed.byteLength, inflatedBytes: 1024 }),
    /inflated bytes/,
  );
  assert.deepEqual(
    await decodeReplay(compressed, { compressedBytes: compressed.byteLength, inflatedBytes: 8192 }),
    { ...document, padding: "x".repeat(4096) },
  );
  assert.deepEqual(await decodeReplayFile(new Blob([compressed])), { ...document, padding: "x".repeat(4096) });
  let oversizedRead = false;
  await assert.rejects(() => decodeReplayFile({
    size: 256 * 1024 * 1024 + 1,
    async arrayBuffer() { oversizedRead = true; return new ArrayBuffer(0); },
  }), /compressed bytes/);
  assert.equal(oversizedRead, false);
  let resolveRead;
  const readCancelled = new AbortController();
  const pendingRead = decodeReplayFile({
    size: 4,
    arrayBuffer() { return new Promise((resolve) => { resolveRead = resolve; }); },
  }, readCancelled.signal);
  readCancelled.abort(new Error("replay import cancelled"));
  await assert.rejects(pendingRead, /replay import cancelled/);
  resolveRead(new ArrayBuffer(4));
  await assert.rejects(() => decodeReplay(compressed, undefined, readCancelled.signal), /replay import cancelled/);
  await assert.rejects(() => decodeReplay(Uint8Array.of(1, 2, 3)), /invalid|gzip|format|header/i);
  console.log("replay codec ok");
} finally {
  await rm(directory, { recursive: true, force: true });
}
