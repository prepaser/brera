import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";

const outfile = "build/runtime/selection-pause-lifecycle-test.mjs";
await build({
  stdin: {
    contents: [
      'export { RuntimeSession, pauseRuntimeForSelection, restoreRuntime, runtimeState, snapshotRuntime } from "./web/runtime/controller.ts";',
      'export { executeSourceOperation } from "./web/runtime/editor-source-operation.ts";',
      'export { coordinateSessionOperation } from "./web/runtime/session-operations.ts";',
      'export { decodePacket, encodePacket, PROTOCOL_VERSION } from "./web/runtime/protocol.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
    sourcefile: "selection-pause-lifecycle-entry.ts",
  },
  outfile,
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node20",
  define: { __BRERA_CORE_HASH__: '"selection-pause-lifecycle-test"' },
});

let api;

class FakeWorker {
  onmessage = null;
  onerror = null;
  onmessageerror = null;

  constructor() {
    queueMicrotask(() => this.onmessage?.({
      data: { type: "workerReady", protocol: api.PROTOCOL_VERSION },
    }));
  }

  postMessage(message) {
    if (!(message?.packet instanceof ArrayBuffer)) return;
    const request = api.decodePacket(new Uint8Array(message.packet)).request;
    let response;
    switch (request.type) {
      case "loadStreamed":
        response = {
          type: "loaded",
          artifact: null,
          cacheHit: false,
          consoleDisplay: {
            windowX: 760, windowY: 480, fontSize: 18, lineHeight: 19,
            sizableWindow: true, buttonWrap: false, legacyLinefeed: false,
            maxLog: 5000, useMouse: true, useKeyMacro: true, fontName: "",
            drawLineString: "", foregroundColor: 0xffffff, backgroundColor: 0,
          },
          diagnostics: [],
          stats: {
            sourceCount: 0, sourceBytes: 0n, functionCount: 0,
            callableFunctions: 0, skippedFunctions: 0, instructionCount: 0,
          },
          skippedFunctions: [],
          sourceOrder: [],
        };
        break;
      case "run":
        response = {
          type: "event",
          event: {
            type: "hostRequest",
            id: 1,
            request: globalThis.__selectionPauseHostKind === "writeFile"
              ? { kind: "writeFile", path: "held.dat", data: Uint8Array.of(1) }
              : globalThis.__selectionPauseHostKind?.startsWith("graphics:")
              ? { kind: "graphics", command: globalThis.__selectionPauseHostKind.slice(9), arguments: [] }
              : globalThis.__selectionPauseHostKind === "displayLine"
              ? { kind: "displayLine", index: 0n }
              : globalThis.__selectionPauseHostKind === "spriteState"
              ? { kind: "spriteState", name: "sprite", property: "width" }
              : globalThis.__selectionPauseHostKind === "spriteCreated"
              ? { kind: "spriteCreated", name: "sprite", retainedSprites: [] }
              : globalThis.__selectionPauseHostKind === "htmlLayout"
              ? { kind: "htmlLayout", html: "<img src='sprite'>", operation: "length", argument: 1n, focusColor: 0xffff00 }
              : { kind: "readFile", path: globalThis.__selectionPauseHostKind === "readWriteRead" ? "one.dat" : "held.dat" },
          },
        };
        break;
      case "snapshot":
        response = { type: "bytes", data: Uint8Array.of(1, 2, 3) };
        break;
      case "restore":
        response = { type: "restored", event: { type: "halt", result: 0n } };
        break;
      case "hostResponse":
        if (globalThis.__selectionPauseHostKind === "readWriteRead") {
          const next = globalThis.__selectionPauseHostResponses++;
          response = next === 0
            ? { type: "event", event: { type: "hostRequest", id: 2, request: { kind: "writeFile", path: "held.dat", data: Uint8Array.of(1) } } }
            : { type: "event", event: { type: "hostRequest", id: 3, request: { kind: "readFile", path: "two.dat" } } };
        } else response = { type: "event", event: { type: "halt", result: 0n } };
        break;
      case "stop":
        response = { type: "stopped" };
        break;
      default:
        response = { type: "empty" };
        break;
    }
    const encoded = api.encodePacket(response);
    const packet = encoded.buffer.slice(encoded.byteOffset, encoded.byteOffset + encoded.byteLength);
    if (request.type === "run" && globalThis.__holdSelectionRun) {
      globalThis.__releaseSelectionRun = () => {
        globalThis.__releaseSelectionRun = null;
        this.onmessage?.({ data: { id: message.id, packet } });
      };
      globalThis.__selectionRunStarted?.();
      return;
    }
    queueMicrotask(() => this.onmessage?.({ data: { id: message.id, packet } }));
  }

  terminate() {}
}

globalThis.Worker = FakeWorker;
globalThis.__BRERA_WORKER_SOURCE__ = "selection-pause-lifecycle-test";
api = await import(`${pathToFileURL(`${process.cwd()}/${outfile}`).href}?test=${Date.now()}`);

async function within(promise, message) {
  let timer;
  try {
    return await Promise.race([
      promise,
      new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(message)), 5_000); }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

function heldRequest(signal, value, onHold, cooperative = true) {
  return new Promise((resolve, reject) => {
    const release = () => resolve(value);
    onHold(release, signal);
    if (cooperative) signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
  });
}

async function run(mode, cooperative = true, hostKind = "readFile") {
  globalThis.__selectionPauseHostKind = hostKind;
  globalThis.__selectionPauseHostResponses = 0;
  let hostStarted;
  let writeStarted;
  let secondReadStarted;
  let finishHost;
  const started = new Promise((resolve) => { hostStarted = resolve; });
  const write = new Promise((resolve) => { writeStarted = resolve; });
  const secondRead = new Promise((resolve) => { secondReadStarted = resolve; });
  const runtime = new api.RuntimeSession({
    host: {
      readFile(path, signal) {
        if (path === "two.dat") secondReadStarted();
        else hostStarted();
        return heldRequest(signal, null, release => { finishHost = release; }, cooperative);
      },
      writeFile(_path, _data, signal) {
        hostStarted();
        writeStarted();
        return new Promise((resolve) => {
          finishHost = () => resolve();
          signal?.addEventListener("abort", finishHost, { once: true });
        });
      },
      graphics(_command, _args, signal) {
        hostStarted();
        return heldRequest(signal, 0, release => { finishHost = release; });
      },
      spriteCreated(_name, signal) {
        hostStarted();
        return heldRequest(signal, true, release => { finishHost = release; });
      },
      htmlLayout(_html, _operation, _argument, signal) {
        hostStarted();
        return heldRequest(signal, { integer: 1, strings: [] }, release => { finishHost = release; });
      },
    },
  });
  try {
    await runtime.load({ profile: "emuEe", sources: [] });
    await runtime.start();
    await started;
    assert.equal(api.runtimeState(runtime), "waitingHost");
    const pause = api.pauseRuntimeForSelection(runtime);
    assert.equal(await pause.readyOrHost, "waitingHost");
    const replacementRevision = pause.replacementRevision();
    let ready = false;
    let replacementReady = false;
    void pause.ready.then(() => { ready = true; });
    void pause.readyForReplacement.then(() => { replacementReady = true; });
    await new Promise((resolve) => setTimeout(resolve, 0));
    const replaceableHost = ["readFile", "readWriteRead", "spriteCreated", "htmlLayout", "graphics:createFromFile", "graphics:load"].includes(hostKind);
    assert.equal(replacementReady, replaceableHost, "persistent mutations must keep replacement paused");
    assert.equal(ready, false, "strict pauses must remain pending during host work");
    assert.equal(pause.canReplace(), replaceableHost);
    if (hostKind === "writeFile" || hostKind === "graphics:save") {
      finishHost();
      await new Promise((resolve) => setImmediate(resolve));
      await pause.resume();
      assert.equal(ready, true);
      return { ready, state: api.runtimeState(runtime) };
    }
    if (hostKind === "readWriteRead") {
      const releaseFirstRead = finishHost;
      releaseFirstRead();
      await write;
      await new Promise((resolve) => setImmediate(resolve));
      assert.ok(pause.replacementRevision() > replacementRevision);
      let freshReplacementReady = false;
      void pause.readyForReplacement.then(() => { freshReplacementReady = true; });
      await new Promise((resolve) => setImmediate(resolve));
      assert.equal(freshReplacementReady, false);
      assert.equal(pause.canReplace(), false);
      const releaseWrite = finishHost;
      releaseWrite();
      await secondRead;
      await new Promise((resolve) => setImmediate(resolve));
      assert.equal(freshReplacementReady, true);
      assert.ok(pause.replacementRevision() > replacementRevision);
      assert.equal(pause.canReplace(), true);
      await pause.resume();
      assert.equal(ready, true);
      assert.equal(api.runtimeState(runtime), "waitingHost");
      return { ready, state: api.runtimeState(runtime) };
    }
    const snapshot = mode === "restore" ? await api.snapshotRuntime(runtime) : null;
    const operation = snapshot ? api.restoreRuntime(runtime, snapshot) : runtime.stop();
    await operation;
    await new Promise((resolve) => setTimeout(resolve, 0));
    if (!cooperative) {
      assert.equal(ready, true, "cancelled read-only host waits must not block selection");
      finishHost();
      await new Promise((resolve) => setImmediate(resolve));
    }
    return { ready, state: api.runtimeState(runtime) };
  } finally {
    finishHost?.();
    globalThis.__selectionPauseHostKind = undefined;
    await runtime.dispose();
  }
}

assert.deepEqual(await run("stop"), { ready: true, state: "idle" });
assert.deepEqual(await run("restore"), { ready: true, state: "halted" });
assert.deepEqual(await run("stop", false), { ready: true, state: "idle" });
assert.deepEqual(await run("restore", false), { ready: true, state: "halted" });
assert.deepEqual(await run("stop", true, "writeFile"), { ready: true, state: "halted" });
assert.deepEqual(await run("stop", true, "readWriteRead"), { ready: true, state: "waitingHost" });
for (const command of ["createFromFile", "load"]) {
  assert.deepEqual(await run("stop", true, `graphics:${command}`), { ready: true, state: "idle" });
  assert.deepEqual(await run("restore", true, `graphics:${command}`), { ready: true, state: "halted" });
}
for (const kind of ["spriteCreated", "htmlLayout"]) {
  assert.deepEqual(await run("stop", true, kind), { ready: true, state: "idle" });
  assert.deepEqual(await run("restore", true, kind), { ready: true, state: "halted" });
}
assert.deepEqual(await run("stop", true, "graphics:save"), { ready: true, state: "halted" });

async function queuesStartAfterReadySelectionPause() {
  let hostStarted = false;
  let finishHost;
  const runtime = new api.RuntimeSession({
    host: {
      readFile() {
        hostStarted = true;
        return new Promise((resolve) => { finishHost = () => resolve(null); });
      },
    },
  });
  try {
    await runtime.load({ profile: "emuEe", sources: [] });
    assert.equal(api.runtimeState(runtime), "ready");
    const pause = api.pauseRuntimeForSelection(runtime);
    assert.equal(await pause.readyOrHost, "ready");
    await runtime.start();
    assert.equal(api.runtimeState(runtime), "ready");
    await pause.resume();
    for (let attempt = 0; attempt < 100 && !hostStarted; attempt++) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assert.equal(hostStarted, true, "start requested during selection pause was not resumed");
    assert.equal(api.runtimeState(runtime), "waitingHost");
  } finally {
    finishHost?.();
    await runtime.dispose();
  }
}

await queuesStartAfterReadySelectionPause();

async function hostRequestArrivesDuringPause() {
  let finishHost;
  const runtime = new api.RuntimeSession({
    host: { readFile: () => new Promise(resolve => { finishHost = () => resolve(null); }) },
  });
  try {
    await runtime.load({ profile: "emuEe", sources: [] });
    globalThis.__holdSelectionRun = true;
    const started = new Promise(resolve => { globalThis.__selectionRunStarted = resolve; });
    const running = runtime.start();
    await within(started, "worker run did not start");
    const pause = api.pauseRuntimeForSelection(runtime);
    globalThis.__releaseSelectionRun();
    assert.equal(await pause.readyOrHost, "waitingHost");
    await pause.resume();
    finishHost();
    await running;
  } finally {
    finishHost?.();
    globalThis.__holdSelectionRun = false;
    globalThis.__releaseSelectionRun?.();
    globalThis.__releaseSelectionRun = null;
    globalThis.__selectionRunStarted = null;
    await runtime.dispose();
  }
}

await hostRequestArrivesDuringPause();

async function cancelPendingPause(hostKind) {
  globalThis.__selectionPauseHostKind = hostKind;
  let finishHost;
  let signal;
  const holdHost = (hostSignal, value) => {
    return heldRequest(hostSignal, value, (release, capturedSignal) => {
      finishHost = release;
      signal = capturedSignal;
    }, false);
  };
  const runtime = new api.RuntimeSession({
    host: {
      readFile(_path, hostSignal) {
        return holdHost(hostSignal, null);
      },
      graphics(_command, _args, hostSignal) {
        return holdHost(hostSignal, 0);
      },
      displayLine(_index, hostSignal) {
        return holdHost(hostSignal, "line");
      },
      spriteState(_name, _property, hostSignal) {
        return holdHost(hostSignal, 1);
      },
      spriteCreated(_name, hostSignal) {
        return holdHost(hostSignal, true);
      },
      htmlLayout(_html, _operation, _argument, hostSignal) {
        return holdHost(hostSignal, { integer: 1, strings: [] });
      },
    },
  });
  try {
    await runtime.load({ profile: "emuEe", sources: [] });
    await runtime.start();
    assert.equal(api.runtimeState(runtime), "waitingHost");
    const pause = api.pauseRuntimeForSelection(runtime);
    let ready = false;
    let replacementReady = false;
    void pause.ready.then(() => { ready = true; });
    void pause.readyForReplacement.then(() => { replacementReady = true; });
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(replacementReady, true, "project replacement must not wait for a host read");
    assert.equal(ready, false, "strict pauses must still wait for a host read");
    const timeout = setTimeout(() => finishHost(), 1000);
    try {
      await pause.resume();
      assert.equal(api.runtimeState(runtime), "waitingHost", "cancelling selection must not wait for the host");
      assert.equal(signal.aborted, false, "existing game reads must remain active");
      assert.equal(ready, true);
    } finally {
      clearTimeout(timeout);
    }
    finishHost();
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(api.runtimeState(runtime), "halted", "the original host continuation must resume");
  } finally {
    finishHost?.();
    await runtime.dispose();
    globalThis.__selectionPauseHostKind = undefined;
  }
}

for (const kind of ["readFile", "displayLine", "spriteState", "spriteCreated", "htmlLayout", "graphics:createFromFile", "graphics:load"]) await cancelPendingPause(kind);

async function sourceAdmission() {
  let finishHost;
  const runtime = new api.RuntimeSession({
    host: { readFile: () => new Promise((resolve) => { finishHost = () => resolve(null); }) },
  });
  const bundle = { profile: "emuEe", sources: [{ path: "MAIN.ERB", text: "old", layer: 0 }] };
  const edit = (owner, signal) => api.coordinateSessionOperation(owner, () => api.executeSourceOperation({
    runtime: owner, bundle, workspace: null, rawSources: bundle.sources, rawMode: false, rawOnly: false,
    sourceIndex: 0, memorySourceIndex: 0, editedText: "new", temporaryEdits: new Map(),
    target: undefined, debugMode: undefined, signal, isOwner: () => true, isCurrent: () => true,
  }));
  try {
    await runtime.load({ profile: "emuEe", sources: [] });
    await runtime.start();
    assert.equal(api.runtimeState(runtime), "waitingHost");
    await assert.rejects(within(edit(runtime, new AbortController().signal), "source edit blocked by host"), /host request is pending/);
    await within(api.coordinateSessionOperation(runtime, async () => {}), "session queue did not resume");
    assert.equal(api.runtimeState(runtime), "waitingHost");
    finishHost();
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(api.runtimeState(runtime), "halted");
  } finally {
    finishHost?.();
    await runtime.dispose();
  }

  globalThis.__holdSelectionRun = true;
  const pending = new api.RuntimeSession({ host: { readFile: async () => null } });
  try {
    await pending.load({ profile: "emuEe", sources: [] });
    const started = new Promise(resolve => { globalThis.__selectionRunStarted = resolve; });
    const running = pending.start();
    await within(started, "worker run did not start");
    const controller = new AbortController();
    const operation = edit(pending, controller.signal);
    await new Promise((resolve) => setImmediate(resolve));
    controller.abort();
    await assert.rejects(within(operation, "source cancellation did not finish"), { name: "AbortError" });
    await within(api.coordinateSessionOperation(pending, async () => {}), "session queue did not resume");
    globalThis.__releaseSelectionRun();
    await running;
  } finally {
    globalThis.__holdSelectionRun = false;
    globalThis.__releaseSelectionRun?.();
    globalThis.__releaseSelectionRun = null;
    globalThis.__selectionRunStarted = null;
    await pending.dispose();
  }
}

await sourceAdmission();
console.log("selection pause lifecycle ok");
